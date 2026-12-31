//! Global macOS `CGEventTap` listener feeding MioClip's platform-independent gesture state machine.

use std::ffi::c_void;
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::JoinHandle;

use crate::hook::gesture::{MouseEventKind, RawMouseEvent};
use crate::macos::ffi::{
    CFMachPortCreateRunLoopSource, CFMachPortRef, CFRelease, CFRetain, CFRunLoopAddSource,
    CFRunLoopGetCurrent, CFRunLoopRef, CFRunLoopRun, CFRunLoopStop, CFRunLoopWakeUp, CFTypeRef,
    CGEventFlags, CGEventGetFlags, CGEventGetIntegerValueField, CGEventGetLocation, CGEventMask,
    CGEventRef, CGEventTapCreate, CGEventTapEnable, CGEventTapProxy, CGEventType, CfGuard,
    K_CG_EVENT_FLAG_MASK_ALTERNATE, K_CG_EVENT_FLAG_MASK_CONTROL, K_CG_EVENT_FLAG_MASK_SHIFT,
    K_CG_EVENT_KEY_DOWN, K_CG_EVENT_LEFT_MOUSE_DOWN, K_CG_EVENT_LEFT_MOUSE_DRAGGED,
    K_CG_EVENT_LEFT_MOUSE_UP, K_CG_EVENT_OTHER_MOUSE_DOWN, K_CG_EVENT_RIGHT_MOUSE_DOWN,
    K_CG_EVENT_SCROLL_WHEEL, K_CG_EVENT_SOURCE_USER_DATA, K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT,
    K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT, K_CG_EVENT_TAP_OPTION_LISTEN_ONLY,
    K_CG_HEAD_INSERT_EVENT_TAP, K_CG_KEYBOARD_EVENT_KEYCODE, K_CG_SCROLL_WHEEL_EVENT_DELTA_AXIS1,
    K_CG_SCROLL_WHEEL_EVENT_DELTA_AXIS2, K_CG_SCROLL_WHEEL_EVENT_IS_CONTINUOUS,
    K_CG_SCROLL_WHEEL_EVENT_MOMENTUM_PHASE, K_CG_SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS1,
    K_CG_SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS2, K_CG_SESSION_EVENT_TAP, MIOCLIP_SYNTHETIC_EVENT_TAG,
    kCFRunLoopCommonModes,
};
use crate::types::{Point, Rect};

pub const QUEUE_SIZE: usize = 512;

static SENDER: Mutex<Option<SyncSender<RawMouseEvent>>> = Mutex::new(None);
static TAP_PTR: AtomicUsize = AtomicUsize::new(0);
const DRAG_ACTIVITY_THROTTLE_MS: u32 = 500;
static LEFT_DOWN: AtomicBool = AtomicBool::new(false);
static DOWN_X: AtomicI32 = AtomicI32::new(0);
static DOWN_Y: AtomicI32 = AtomicI32::new(0);
static LAST_MOVE_X: AtomicI32 = AtomicI32::new(0);
static LAST_MOVE_Y: AtomicI32 = AtomicI32::new(0);
static LAST_MOVE_MS: AtomicU32 = AtomicU32::new(0);
static DRAG_EXCEEDED: AtomicBool = AtomicBool::new(false);
static DRAG_SAW_IBEAM: AtomicBool = AtomicBool::new(false);
static LAST_CURSOR_SAMPLE_MS: AtomicU32 = AtomicU32::new(0);
static DOWN_CLIPBOARD_SEQ: AtomicU32 = AtomicU32::new(0);
static BAR_ACTIVE: AtomicBool = AtomicBool::new(false);
static CALLBACK_HITS: AtomicUsize = AtomicUsize::new(0);

pub fn callback_hits() -> usize {
    CALLBACK_HITS.load(Ordering::Relaxed)
}

pub struct MouseHook {
    run_loop: Mutex<usize>,
    handle: Option<JoinHandle<()>>,
}

impl MouseHook {
    pub fn start() -> anyhow::Result<(Self, Receiver<RawMouseEvent>)> {
        let (tx, rx) = sync_channel(QUEUE_SIZE);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let tx_for_thread = tx.clone();
        let handle = std::thread::Builder::new()
            .name("mioclip-mouse-hook".into())
            .stack_size(512 * 1024)
            .spawn(move || hook_thread(tx_for_thread, ready_tx))?;

        let run_loop_addr = match ready_rx.recv() {
            Ok(Ok(addr)) => addr,
            Ok(Err(e)) => {
                let _ = handle.join();
                return Err(e);
            }
            Err(_) => {
                let _ = handle.join();
                return Err(anyhow::anyhow!("mouse hook thread died during startup"));
            }
        };

        Ok((
            Self {
                run_loop: Mutex::new(run_loop_addr),
                handle: Some(handle),
            },
            rx,
        ))
    }

    pub fn wake() {
        if let Ok(guard) = SENDER.lock()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.try_send(RawMouseEvent::wake());
        }
    }

    pub fn set_bar_active(active: bool) {
        BAR_ACTIVE.store(active, Ordering::Release);
    }
}

impl Drop for MouseHook {
    fn drop(&mut self) {
        if let Ok(mut guard) = SENDER.lock() {
            *guard = None;
        }
        let addr = self
            .run_loop
            .lock()
            .map(|mut g| std::mem::replace(&mut *g, 0))
            .unwrap_or(0);
        if addr != 0 {
            let rl = addr as CFRunLoopRef;
            unsafe {
                CFRunLoopStop(rl);
                CFRunLoopWakeUp(rl);
            }
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        if addr != 0 {
            unsafe {
                CFRelease(addr as CFTypeRef);
            }
        }
    }
}

fn hook_thread(
    tx: SyncSender<RawMouseEvent>,
    ready: std::sync::mpsc::Sender<anyhow::Result<usize>>,
) {
    let mask: CGEventMask = (1u64 << K_CG_EVENT_LEFT_MOUSE_DOWN)
        | (1u64 << K_CG_EVENT_LEFT_MOUSE_UP)
        | (1u64 << K_CG_EVENT_LEFT_MOUSE_DRAGGED)
        | (1u64 << K_CG_EVENT_RIGHT_MOUSE_DOWN)
        | (1u64 << K_CG_EVENT_OTHER_MOUSE_DOWN)
        | (1u64 << K_CG_EVENT_SCROLL_WHEEL)
        | (1u64 << K_CG_EVENT_KEY_DOWN);

    let tap = unsafe {
        CGEventTapCreate(
            K_CG_SESSION_EVENT_TAP,
            K_CG_HEAD_INSERT_EVENT_TAP,
            K_CG_EVENT_TAP_OPTION_LISTEN_ONLY,
            mask,
            Some(event_tap_callback),
            ptr::null_mut(),
        )
    };
    let Some(_tap_guard) = CfGuard::new(tap) else {
        tracing::error!("CGEventTapCreate returned null (Accessibility permission required)");
        let _ = ready.send(Err(anyhow::anyhow!(
            "CGEventTapCreate returned null (Accessibility permission required)"
        )));
        return;
    };

    let source = unsafe { CFMachPortCreateRunLoopSource(ptr::null(), tap, 0) };
    let Some(_source_guard) = CfGuard::new(source) else {
        tracing::error!("CFMachPortCreateRunLoopSource returned null");
        let _ = ready.send(Err(anyhow::anyhow!(
            "CFMachPortCreateRunLoopSource returned null"
        )));
        return;
    };

    if let Ok(mut guard) = SENDER.lock() {
        *guard = Some(tx);
    }
    TAP_PTR.store(tap as usize, Ordering::Release);

    let rl = unsafe { CFRunLoopGetCurrent() };
    unsafe {
        if !rl.is_null() {
            CFRetain(rl as CFTypeRef);
        }
        CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, true);
    }

    if ready.send(Ok(rl as usize)).is_err() {
        TAP_PTR.store(0, Ordering::Release);
        if let Ok(mut guard) = SENDER.lock() {
            *guard = None;
        }
        if !rl.is_null() {
            unsafe {
                CFRelease(rl as CFTypeRef);
            }
        }
        return;
    }

    unsafe {
        CFRunLoopRun();
    }
    TAP_PTR.store(0, Ordering::Release);
    if let Ok(mut guard) = SENDER.lock() {
        *guard = None;
    }
}

fn is_dismiss_keycode(keycode: i64) -> bool {
    // Pure macOS modifier & media/lock keys should not dismiss the floating bar.
    !matches!(
        keycode,
        54 | 55 | 56 | 57 | 58 | 59 | 60 | 61 | 62 | 63 // Cmd, Shift, Caps, Option, Ctrl, Fn
            | 72 | 73 | 74 // Volume Up/Down/Mute
    )
}

unsafe extern "C" fn event_tap_callback(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: CGEventRef,
    _user_info: *mut c_void,
) -> CGEventRef {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if event_type == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT
            || event_type == K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT
        {
            tracing::warn!(
                event_type,
                "macOS CGEventTap disabled by system; re-enabling"
            );
            let tap = TAP_PTR.load(Ordering::Acquire) as CFMachPortRef;
            if !tap.is_null() {
                unsafe {
                    CGEventTapEnable(tap, true);
                }
            }
            return event;
        }

        CALLBACK_HITS.fetch_add(1, Ordering::Relaxed);

        if let Some(ev) = snapshot(event_type, event)
            && let Ok(guard) = SENDER.lock()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.try_send(ev);
        }

        event
    }))
    .unwrap_or(event)
}

fn snapshot(event_type: CGEventType, event: CGEventRef) -> Option<RawMouseEvent> {
    if event.is_null() {
        return None;
    }
    let now_ms = crate::win::tick_count();

    if event_type == K_CG_EVENT_KEY_DOWN {
        let bar_active = BAR_ACTIVE.load(Ordering::Relaxed);
        if !bar_active && !crate::hook::is_auto_copy_waiting() {
            return None;
        }
        // Ignore MioClip's own synthetic keystrokes (e.g. Cmd+C fallback delivered
        // asynchronously after `BAR_ACTIVE` flips to `true`).
        let user_data = unsafe { CGEventGetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA) };
        if user_data == MIOCLIP_SYNTHETIC_EVENT_TAG {
            return None;
        }
        let keycode = unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) };
        if !is_dismiss_keycode(keycode) {
            return None;
        }
        crate::hook::record_input_activity();
        return bar_active.then(|| RawMouseEvent::key_down(now_ms));
    }

    let loc = unsafe { CGEventGetLocation(event) };
    let point = Point::new(loc.x.round() as i32, loc.y.round() as i32);
    let flags: CGEventFlags = unsafe { CGEventGetFlags(event) };
    let mut saw_ibeam = false;
    let mut wheel_dy: i32 = 0;
    let mut wheel_dx: i32 = 0;
    let mut wheel_continuous = false;

    let kind = match event_type {
        K_CG_EVENT_LEFT_MOUSE_DOWN => {
            crate::hook::record_input_activity();
            DOWN_X.store(point.x, Ordering::Relaxed);
            DOWN_Y.store(point.y, Ordering::Relaxed);
            LAST_MOVE_X.store(point.x, Ordering::Relaxed);
            LAST_MOVE_Y.store(point.y, Ordering::Relaxed);
            LAST_MOVE_MS.store(now_ms, Ordering::Relaxed);
            DRAG_EXCEEDED.store(false, Ordering::Relaxed);
            DRAG_SAW_IBEAM.store(false, Ordering::Relaxed);
            LAST_CURSOR_SAMPLE_MS.store(now_ms, Ordering::Relaxed);
            // Sample pasteboard changeCount at mouse-down because macOS LISTEN_ONLY event
            // taps deliver asynchronously: by the time LeftUp's snapshot runs, native apps
            // with copy_on_select (e.g. Herdr) may already have written the clipboard.
            DOWN_CLIPBOARD_SEQ.store(crate::capture::clipboard::change_count(), Ordering::Relaxed);
            LEFT_DOWN.store(true, Ordering::Relaxed);
            MouseEventKind::LeftDown
        }
        K_CG_EVENT_LEFT_MOUSE_UP => {
            crate::hook::record_left_up_input_seq();
            LEFT_DOWN.store(false, Ordering::Relaxed);
            DRAG_EXCEEDED.store(false, Ordering::Relaxed);
            saw_ibeam = DRAG_SAW_IBEAM.swap(false, Ordering::Relaxed);
            MouseEventKind::LeftUp
        }
        K_CG_EVENT_LEFT_MOUSE_DRAGGED => {
            if !LEFT_DOWN.load(Ordering::Relaxed) {
                return None;
            }
            if !DRAG_SAW_IBEAM.load(Ordering::Relaxed) {
                let last = LAST_CURSOR_SAMPLE_MS.load(Ordering::Relaxed);
                // 50ms cadence matches 0xfullex/selection-hook to cap WindowServer round trips.
                if now_ms.wrapping_sub(last) >= 50 {
                    LAST_CURSOR_SAMPLE_MS.store(now_ms, Ordering::Relaxed);
                    if crate::win::sample_cursor_is_ibeam() {
                        DRAG_SAW_IBEAM.store(true, Ordering::Relaxed);
                    }
                }
            }
            if DRAG_EXCEEDED.load(Ordering::Relaxed) {
                let last_ms = LAST_MOVE_MS.load(Ordering::Relaxed);
                if now_ms.wrapping_sub(last_ms) < DRAG_ACTIVITY_THROTTLE_MS {
                    return None;
                }
                let dx = i64::from(point.x) - i64::from(LAST_MOVE_X.load(Ordering::Relaxed));
                let dy = i64::from(point.y) - i64::from(LAST_MOVE_Y.load(Ordering::Relaxed));
                if dx * dx + dy * dy < 64 {
                    return None;
                }
                LAST_MOVE_X.store(point.x, Ordering::Relaxed);
                LAST_MOVE_Y.store(point.y, Ordering::Relaxed);
                LAST_MOVE_MS.store(now_ms, Ordering::Relaxed);
            } else {
                let dx = i64::from(point.x) - i64::from(DOWN_X.load(Ordering::Relaxed));
                let dy = i64::from(point.y) - i64::from(DOWN_Y.load(Ordering::Relaxed));
                if dx * dx + dy * dy < 64 {
                    return None;
                }
                DRAG_EXCEEDED.store(true, Ordering::Relaxed);
                LAST_MOVE_X.store(point.x, Ordering::Relaxed);
                LAST_MOVE_Y.store(point.y, Ordering::Relaxed);
                LAST_MOVE_MS.store(now_ms, Ordering::Relaxed);
            }
            MouseEventKind::Move
        }
        K_CG_EVENT_SCROLL_WHEEL => {
            let momentum = unsafe {
                CGEventGetIntegerValueField(event, K_CG_SCROLL_WHEEL_EVENT_MOMENTUM_PHASE)
            };
            if momentum != 0 {
                return None;
            }
            let is_continuous = unsafe {
                CGEventGetIntegerValueField(event, K_CG_SCROLL_WHEEL_EVENT_IS_CONTINUOUS)
            } != 0;
            let d1 =
                unsafe { CGEventGetIntegerValueField(event, K_CG_SCROLL_WHEEL_EVENT_DELTA_AXIS1) };
            let d2 =
                unsafe { CGEventGetIntegerValueField(event, K_CG_SCROLL_WHEEL_EVENT_DELTA_AXIS2) };
            let p1 = unsafe {
                CGEventGetIntegerValueField(event, K_CG_SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS1)
            };
            let p2 = unsafe {
                CGEventGetIntegerValueField(event, K_CG_SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS2)
            };
            if d1 == 0 && d2 == 0 && p1 == 0 && p2 == 0 {
                return None;
            }
            if is_continuous && (p1 != 0 || p2 != 0) {
                wheel_dy = p1.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                wheel_dx = p2.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                wheel_continuous = true;
            } else if d1 != 0 || d2 != 0 {
                wheel_dy = d1
                    .saturating_mul(120)
                    .clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                wheel_dx = d2
                    .saturating_mul(120)
                    .clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                wheel_continuous = false;
            } else {
                return None;
            }
            crate::hook::record_input_activity();
            MouseEventKind::Wheel
        }
        K_CG_EVENT_RIGHT_MOUSE_DOWN | K_CG_EVENT_OTHER_MOUSE_DOWN => {
            crate::hook::record_input_activity();
            LEFT_DOWN.store(false, Ordering::Relaxed);
            DRAG_EXCEEDED.store(false, Ordering::Relaxed);
            DRAG_SAW_IBEAM.store(false, Ordering::Relaxed);
            MouseEventKind::OtherDown
        }
        _ => return None,
    };

    let is_left_button = matches!(kind, MouseEventKind::LeftDown | MouseEventKind::LeftUp);
    let (cursor, hwnd, root_hwnd, window_rect, foreground_hwnd, foreground_rect) = if is_left_button
    {
        let ibeam = crate::win::sample_cursor_is_ibeam();
        let cursor = if ibeam { 1 } else { 0 };
        if kind == MouseEventKind::LeftDown && ibeam {
            DRAG_SAW_IBEAM.store(true, Ordering::Relaxed);
        }
        let fg_pid = crate::win::foreground_window_in_hook().map_or(0, |w| w.0 as i32);
        let (hit_hwnd, is_overlay, hit_rect, fg_rect) =
            crate::win::hit_test_and_fg_rects(point, fg_pid);
        let resolved_hwnd = if hit_hwnd != 0 {
            hit_hwnd
        } else {
            fg_pid as isize
        };
        let win_rect = if is_overlay {
            Rect::default()
        } else if hit_hwnd != 0 {
            hit_rect
        } else {
            fg_rect
        };
        (
            cursor,
            resolved_hwnd,
            resolved_hwnd,
            win_rect,
            fg_pid as isize,
            fg_rect,
        )
    } else if matches!(kind, MouseEventKind::Wheel | MouseEventKind::OtherDown)
        && BAR_ACTIVE.load(Ordering::Relaxed)
    {
        let (hit_hwnd, _, _, _) = crate::win::hit_test_and_fg_rects(point, 0);
        (0, hit_hwnd, hit_hwnd, Rect::default(), 0, Rect::default())
    } else {
        (0, 0, 0, Rect::default(), 0, Rect::default())
    };

    let up_clipboard_seq = if kind == MouseEventKind::LeftUp {
        let down_seq = DOWN_CLIPBOARD_SEQ.swap(0, Ordering::Relaxed);
        if down_seq != 0 {
            down_seq
        } else {
            crate::capture::clipboard::change_count()
        }
    } else {
        0
    };

    Some(RawMouseEvent {
        kind,
        point,
        time_ms: now_ms,
        shift: is_left_button && (flags & K_CG_EVENT_FLAG_MASK_SHIFT) != 0,
        ctrl: is_left_button && (flags & K_CG_EVENT_FLAG_MASK_CONTROL) != 0,
        alt: is_left_button && (flags & K_CG_EVENT_FLAG_MASK_ALTERNATE) != 0,
        hwnd,
        root_hwnd,
        window_rect,
        foreground_hwnd,
        foreground_rect,
        cursor,
        saw_ibeam,
        clipboard_sequence: up_clipboard_seq,
        wheel_dy,
        wheel_dx,
        wheel_continuous,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macos::ffi::{CGEventCreateKeyboardEvent, CGEventSetIntegerValueField};

    #[test]
    fn synthetic_event_tag_round_trips_on_keyboard_event() {
        let ev = unsafe { CGEventCreateKeyboardEvent(ptr::null(), 0x08, true) };
        let Some(guard) = CfGuard::new(ev) else {
            panic!("CGEventCreateKeyboardEvent returned null");
        };
        unsafe {
            CGEventSetIntegerValueField(
                guard.as_ptr().cast_mut(),
                K_CG_EVENT_SOURCE_USER_DATA,
                MIOCLIP_SYNTHETIC_EVENT_TAG,
            );
            let read_back =
                CGEventGetIntegerValueField(guard.as_ptr().cast_mut(), K_CG_EVENT_SOURCE_USER_DATA);
            assert_eq!(read_back, MIOCLIP_SYNTHETIC_EVENT_TAG);
        }
    }
}
