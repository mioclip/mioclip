//! Global low-level mouse hook and the gesture recognition it feeds.
//!
//! Ported from selection-hook's `MouseKeyboardHookThreadProc` and
//! `MouseHookCallback` (`src/windows/selection_hook.cc`), MIT, (c) 2025 0xfullex.
//! See the NOTICE file at the repository root.

pub mod gesture;

#[cfg(any(windows, target_os = "macos"))]
mod input_activity {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    static INPUT_ACTIVITY_SEQ: AtomicU64 = AtomicU64::new(0);
    static LEFT_UP_INPUT_SEQ: AtomicU64 = AtomicU64::new(0);
    static AUTO_COPY_WAITING: AtomicBool = AtomicBool::new(false);

    pub(crate) struct AutoCopyWaitGuard;

    impl Drop for AutoCopyWaitGuard {
        fn drop(&mut self) {
            AUTO_COPY_WAITING.store(false, Ordering::Release);
        }
    }

    pub(crate) fn enter_auto_copy_wait() -> AutoCopyWaitGuard {
        AUTO_COPY_WAITING.store(true, Ordering::Release);
        AutoCopyWaitGuard
    }

    pub(crate) fn is_auto_copy_waiting() -> bool {
        AUTO_COPY_WAITING.load(Ordering::Acquire)
    }

    pub(crate) fn input_activity_seq() -> u64 {
        INPUT_ACTIVITY_SEQ.load(Ordering::Acquire)
    }

    pub(crate) fn left_up_input_seq() -> u64 {
        LEFT_UP_INPUT_SEQ.load(Ordering::Acquire)
    }

    pub(crate) fn record_input_activity() {
        INPUT_ACTIVITY_SEQ.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn record_left_up_input_seq() {
        LEFT_UP_INPUT_SEQ.store(
            INPUT_ACTIVITY_SEQ.load(Ordering::Acquire),
            Ordering::Release,
        );
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) use input_activity::{
    enter_auto_copy_wait, input_activity_seq, is_auto_copy_waiting, left_up_input_seq,
    record_input_activity, record_left_up_input_seq,
};

#[cfg(windows)]
mod windows_impl {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
    use std::thread::JoinHandle;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CURSORINFO, CallNextHookEx, GA_ROOT, GetAncestor, GetCursorInfo, GetForegroundWindow,
        GetMessageW, GetWindowRect, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
        MSLLHOOKSTRUCT, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
        WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEHWHEEL,
        WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_USER, WM_XBUTTONDOWN,
        WindowFromPoint,
    };

    use super::gesture::{MouseEventKind, RawMouseEvent};
    use crate::types::{Point, Rect};

    /// Queue depth, matching the original's mouse queue.
    ///
    /// The channel is bounded and events are dropped once it fills, on purpose: a
    /// backed-up consumer must never stall the hook callback, because Windows
    /// silently unhooks anything that overruns `LowLevelHooksTimeout` (300 ms).
    pub const QUEUE_SIZE: usize = 512;

    /// The hook callback is a bare `extern "system" fn` with nowhere to keep state,
    /// so the sender lives here. Set once per process — mioclip runs a single hook
    /// for its whole lifetime, and `OnceLock` makes that structural rather than a
    /// convention someone has to remember.
    static SENDER: OnceLock<SyncSender<RawMouseEvent>> = OnceLock::new();

    /// Tracks left-button hold state inside the hook so idle WM_MOUSEMOVE events
    /// never allocate or run Win32 queries/channel sends.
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
    /// Whether the floating action bar (or its result/menu overlay) is currently visible.
    /// Keyboard hook callbacks skip immediately when false to keep idle typing zero-cost.
    static BAR_ACTIVE: AtomicBool = AtomicBool::new(false);

    pub fn callback_hits() -> usize {
        CALLBACK_HITS.load(Ordering::Relaxed)
    }

    /// Times the callback has run. Diagnostic only, but it is the one number that
    /// separates "the hook never fires" from "it fires and we drop the events".
    static CALLBACK_HITS: AtomicUsize = AtomicUsize::new(0);

    pub struct MouseHook {
        thread_id: u32,
        handle: Option<JoinHandle<()>>,
    }

    impl MouseHook {
        /// Install the hook on a dedicated thread and return the event stream.
        ///
        /// Fails if called twice: the callback can only route to one receiver.
        pub fn start() -> anyhow::Result<(Self, Receiver<RawMouseEvent>)> {
            let (tx, rx) = sync_channel(QUEUE_SIZE);
            SENDER
                .set(tx)
                .map_err(|_| anyhow::anyhow!("mouse hook already installed in this process"))?;

            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let handle = std::thread::Builder::new()
                .name("mioclip-mouse-hook".into())
                .stack_size(256 * 1024)
                .spawn(move || hook_thread(ready_tx))?;

            // The thread id is only knowable from inside the thread, and shutdown
            // needs it, so wait for the thread to report itself installed.
            let thread_id = ready_rx
                .recv()
                .map_err(|_| anyhow::anyhow!("mouse hook thread died during startup"))??;

            Ok((
                Self {
                    thread_id,
                    handle: Some(handle),
                },
                rx,
            ))
        }

        /// Wake the capture consumer thread immediately (e.g. for hotkey or settings updates).
        pub fn wake() {
            if let Some(tx) = SENDER.get() {
                let _ = tx.try_send(RawMouseEvent::wake());
            }
        }

        /// Update whether the floating action bar overlay is currently active on screen.
        pub fn set_bar_active(active: bool) {
            BAR_ACTIVE.store(active, Ordering::Release);
        }
    }

    /// Returns whether pressing the given Windows virtual key should dismiss the
    /// floating action bar. Pure modifiers, lock keys, PrintScreen, and media keys
    /// are ignored so modifier chords (e.g. Alt+Click) keep working.
    pub fn is_dismiss_key(vk: u32) -> bool {
        !matches!(
            vk,
            // Shift / Ctrl / Alt (generic, left, right)
            0x10..=0x12
                | 0xA0..=0xA5
                // Left / Right Win keys
                | 0x5B
                | 0x5C
                // Caps Lock, Num Lock, Scroll Lock
                | 0x14
                | 0x90
                | 0x91
                // Print Screen
                | 0x2C
                // Volume Mute/Down/Up and Media Next/Prev/Stop/Play-Pause
                | 0xAD..=0xB3
        )
    }

    impl Drop for MouseHook {
        fn drop(&mut self) {
            // The hook thread is parked in GetMessage; posting to it is the only
            // way to wake it, and unhooking must happen on the thread that hooked.
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_USER, WPARAM(0), LPARAM(0)) };
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn hook_thread(ready: std::sync::mpsc::Sender<anyhow::Result<u32>>) {
        let hook = match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0) } {
            Ok(h) => h,
            Err(e) => {
                let _ = ready.send(Err(anyhow::anyhow!("SetWindowsHookEx(WH_MOUSE_LL): {e}")));
                return;
            }
        };

        let kbd_hook: Option<HHOOK> =
            match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), None, 0) } {
                Ok(h) => Some(h),
                Err(e) => {
                    tracing::warn!("SetWindowsHookEx(WH_KEYBOARD_LL) failed: {e}");
                    None
                }
            };

        if ready.send(Ok(unsafe { GetCurrentThreadId() })).is_err() {
            if let Some(kh) = kbd_hook {
                let _ = unsafe { UnhookWindowsHookEx(kh) };
            }
            let _ = unsafe { UnhookWindowsHookEx(hook) };
            return;
        }

        // A low-level hook only delivers events while its owning thread pumps
        // messages, so this loop is load-bearing, not boilerplate.
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            if msg.message == WM_USER {
                break;
            }
        }

        if let Some(kh) = kbd_hook {
            let _ = unsafe { UnhookWindowsHookEx(kh) };
        }
        let _ = unsafe { UnhookWindowsHookEx(hook) };
    }

    unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let bar_active = BAR_ACTIVE.load(Ordering::Relaxed);
            if code == HC_ACTION as i32
                && lparam.0 != 0
                && (bar_active || super::is_auto_copy_waiting())
                && matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN)
            {
                // SAFETY: for HC_ACTION the hook contract guarantees lparam points at a
                // KBDLLHOOKSTRUCT that stays valid for the duration of this call.
                let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
                // Ignore synthetic/injected events (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED)
                // so MioClip's own SendInput Ctrl+C/V/X never dismisses the bar.
                let is_injected = (info.flags.0 & (LLKHF_INJECTED.0 | 0x02)) != 0;
                if !is_injected && is_dismiss_key(info.vkCode) {
                    super::record_input_activity();
                    if bar_active && let Some(tx) = SENDER.get() {
                        let _ = tx.try_send(RawMouseEvent::key_down(info.time));
                    }
                }
            }
        }));

        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if code == HC_ACTION as i32 {
                CALLBACK_HITS.fetch_add(1, Ordering::Relaxed);
            }

            if code == HC_ACTION as i32
                && lparam.0 != 0
                && let Some(tx) = SENDER.get()
            {
                // SAFETY: for HC_ACTION the hook contract guarantees lparam points at an
                // MSLLHOOKSTRUCT that stays valid for the duration of this call.
                let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };

                if let Some(ev) = snapshot(wparam.0 as u32, info) {
                    // Non-blocking by design; see QUEUE_SIZE.
                    let _ = tx.try_send(ev);
                }
            }
        }));

        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// Capture everything the gesture layer will need, right now.
    ///
    /// Nothing here may be deferred to the consumer: by the time the queue drains,
    /// the modifier keys, the cursor shape and the window rect have all moved on.
    fn snapshot(message: u32, info: &MSLLHOOKSTRUCT) -> Option<RawMouseEvent> {
        let mut saw_ibeam = false;
        let mut wheel_dy: i32 = 0;
        let mut wheel_dx: i32 = 0;
        let kind = match message {
            WM_LBUTTONDOWN => {
                super::record_input_activity();
                DOWN_X.store(info.pt.x, Ordering::Relaxed);
                DOWN_Y.store(info.pt.y, Ordering::Relaxed);
                LAST_MOVE_X.store(info.pt.x, Ordering::Relaxed);
                LAST_MOVE_Y.store(info.pt.y, Ordering::Relaxed);
                LAST_MOVE_MS.store(info.time, Ordering::Relaxed);
                DRAG_EXCEEDED.store(false, Ordering::Relaxed);
                DRAG_SAW_IBEAM.store(false, Ordering::Relaxed);
                LAST_CURSOR_SAMPLE_MS.store(info.time, Ordering::Relaxed);
                LEFT_DOWN.store(true, Ordering::Relaxed);
                MouseEventKind::LeftDown
            }
            WM_LBUTTONUP => {
                super::record_left_up_input_seq();
                LEFT_DOWN.store(false, Ordering::Relaxed);
                DRAG_EXCEEDED.store(false, Ordering::Relaxed);
                saw_ibeam = DRAG_SAW_IBEAM.swap(false, Ordering::Relaxed);
                MouseEventKind::LeftUp
            }
            WM_MOUSEMOVE => {
                if !LEFT_DOWN.load(Ordering::Relaxed) {
                    return None;
                }
                if !DRAG_SAW_IBEAM.load(Ordering::Relaxed) {
                    let last_sample = LAST_CURSOR_SAMPLE_MS.load(Ordering::Relaxed);
                    if info.time.wrapping_sub(last_sample) >= 20 {
                        LAST_CURSOR_SAMPLE_MS.store(info.time, Ordering::Relaxed);
                        if crate::win::is_cursor_ibeam(current_cursor()) {
                            DRAG_SAW_IBEAM.store(true, Ordering::Relaxed);
                        }
                    }
                }
                if DRAG_EXCEEDED.load(Ordering::Relaxed) {
                    let last_ms = LAST_MOVE_MS.load(Ordering::Relaxed);
                    if info.time.wrapping_sub(last_ms) < DRAG_ACTIVITY_THROTTLE_MS {
                        return None;
                    }
                    let dx = i64::from(info.pt.x) - i64::from(LAST_MOVE_X.load(Ordering::Relaxed));
                    let dy = i64::from(info.pt.y) - i64::from(LAST_MOVE_Y.load(Ordering::Relaxed));
                    if dx * dx + dy * dy < 64 {
                        return None;
                    }
                    LAST_MOVE_X.store(info.pt.x, Ordering::Relaxed);
                    LAST_MOVE_Y.store(info.pt.y, Ordering::Relaxed);
                    LAST_MOVE_MS.store(info.time, Ordering::Relaxed);
                    MouseEventKind::Move
                } else {
                    let dx = i64::from(info.pt.x) - i64::from(DOWN_X.load(Ordering::Relaxed));
                    let dy = i64::from(info.pt.y) - i64::from(DOWN_Y.load(Ordering::Relaxed));
                    // Only forward Move once drag exceeds the 8px hold cancellation threshold.
                    if dx * dx + dy * dy < 64 {
                        return None;
                    }
                    DRAG_EXCEEDED.store(true, Ordering::Relaxed);
                    LAST_MOVE_X.store(info.pt.x, Ordering::Relaxed);
                    LAST_MOVE_Y.store(info.pt.y, Ordering::Relaxed);
                    LAST_MOVE_MS.store(info.time, Ordering::Relaxed);
                    MouseEventKind::Move
                }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let signed = ((info.mouseData >> 16) as i16) as i32;
                let delta = if signed == 0 { 120 } else { signed };
                if message == WM_MOUSEHWHEEL {
                    wheel_dx = delta;
                } else {
                    wheel_dy = delta;
                }
                super::record_input_activity();
                MouseEventKind::Wheel
            }
            WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
                super::record_input_activity();
                LEFT_DOWN.store(false, Ordering::Relaxed);
                DRAG_EXCEEDED.store(false, Ordering::Relaxed);
                DRAG_SAW_IBEAM.store(false, Ordering::Relaxed);
                MouseEventKind::OtherDown
            }
            _ => return None,
        };

        // Mouse-move fires constantly and none of the queries below mean anything
        // for it; restricting them to the left button keeps the hot path cheap.
        let is_left_button = matches!(kind, MouseEventKind::LeftDown | MouseEventKind::LeftUp);

        let (cursor, hwnd, root_hwnd, window_rect, foreground_hwnd, foreground_rect) =
            if is_left_button {
                let cursor = current_cursor();
                if kind == MouseEventKind::LeftDown && crate::win::is_cursor_ibeam(cursor) {
                    DRAG_SAW_IBEAM.store(true, Ordering::Relaxed);
                }

                let fg = unsafe { GetForegroundWindow() };
                let mut fg_rect = RECT::default();
                let (foreground_hwnd, foreground_rect) =
                    if !fg.is_invalid() && unsafe { GetWindowRect(fg, &mut fg_rect) }.is_ok() {
                        (
                            fg.0 as isize,
                            Rect {
                                left: fg_rect.left,
                                top: fg_rect.top,
                                right: fg_rect.right,
                                bottom: fg_rect.bottom,
                            },
                        )
                    } else {
                        (0, Rect::default())
                    };

                // WindowFromPoint sees floating tool windows that GetForegroundWindow
                // misses, so it goes first.
                let mut hwnd = unsafe { WindowFromPoint(info.pt) };
                if hwnd.is_invalid() {
                    hwnd = fg;
                }

                let mut rect = RECT::default();
                let window_rect =
                    if !hwnd.is_invalid() && unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
                        Rect {
                            left: rect.left,
                            top: rect.top,
                            right: rect.right,
                            bottom: rect.bottom,
                        }
                    } else {
                        // A window we cannot measure is one we cannot vouch for; report
                        // no window so the same-window guard rejects the gesture.
                        hwnd = HWND::default();
                        Rect::default()
                    };

                let root_hwnd = if !hwnd.is_invalid() && !hwnd.0.is_null() {
                    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
                    if root.is_invalid() || root.0.is_null() {
                        hwnd.0 as isize
                    } else {
                        root.0 as isize
                    }
                } else {
                    0
                };

                (
                    cursor,
                    hwnd.0 as isize,
                    root_hwnd,
                    window_rect,
                    foreground_hwnd,
                    foreground_rect,
                )
            } else if matches!(kind, MouseEventKind::Wheel | MouseEventKind::OtherDown)
                && BAR_ACTIVE.load(Ordering::Relaxed)
            {
                // Resolve the window under the cursor while the overlay/card is active so
                // wheel scrolling and right-clicks inside the bubble are not dismissed.
                let mut hwnd = unsafe { WindowFromPoint(info.pt) };
                let root_hwnd = if !hwnd.is_invalid() && !hwnd.0.is_null() {
                    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
                    if root.is_invalid() || root.0.is_null() {
                        hwnd.0 as isize
                    } else {
                        root.0 as isize
                    }
                } else {
                    hwnd = HWND::default();
                    0
                };
                (
                    0,
                    hwnd.0 as isize,
                    root_hwnd,
                    Rect::default(),
                    0,
                    Rect::default(),
                )
            } else {
                (0, 0, 0, Rect::default(), 0, Rect::default())
            };

        Some(RawMouseEvent {
            kind,
            point: Point::new(info.pt.x, info.pt.y),
            // From the hook struct, not GetTickCount() at drain time. Both count ms
            // since boot, but only this one reflects when the event really happened.
            time_ms: info.time,
            shift: is_left_button && key_down(VK_SHIFT.0),
            ctrl: is_left_button && key_down(VK_CONTROL.0),
            alt: is_left_button && key_down(VK_MENU.0),
            hwnd,
            root_hwnd,
            window_rect,
            foreground_hwnd,
            foreground_rect,
            cursor,
            saw_ibeam,
            clipboard_sequence: if kind == MouseEventKind::LeftUp {
                unsafe { GetClipboardSequenceNumber() }
            } else {
                0
            },
            wheel_dy,
            wheel_dx,
            wheel_continuous: false,
        })
    }

    fn current_cursor() -> isize {
        let mut ci = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        unsafe { GetCursorInfo(&mut ci) }
            .map(|()| ci.hCursor.0 as isize)
            .unwrap_or(0)
    }

    fn key_down(vk: u16) -> bool {
        (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
    }

    #[cfg(test)]
    mod tests {
        use super::is_dismiss_key;

        #[test]
        fn pure_modifiers_locks_snapshot_and_media_keys_do_not_dismiss() {
            for vk in [
                0x10, 0x11, 0x12, // VK_SHIFT, VK_CONTROL, VK_MENU
                0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, // L/R modifiers
                0x5B, 0x5C, // L/R Win
                0x14, 0x90, 0x91, // Caps/Num/Scroll Lock
                0x2C, // Print Screen
                0xAD, 0xAE, 0xAF, 0xB0, 0xB1, 0xB2, 0xB3, // Volume & Media
            ] {
                assert!(!is_dismiss_key(vk), "vk 0x{vk:02X} should not dismiss");
            }
        }

        #[test]
        fn typing_and_editing_keys_dismiss() {
            for vk in [
                0x41, // 'A'
                0x30, // '0'
                0x20, // Space
                0x08, // Backspace
                0x2E, // Delete
                0x0D, // Enter
                0x1B, // Escape
                0x09, // Tab
                0x25, 0x26, 0x27, 0x28, // Arrows
                0x24, 0x23, 0x21, 0x22, // Home, End, PgUp, PgDn
                0xE5, // VK_PROCESSKEY (IME)
            ] {
                assert!(is_dismiss_key(vk), "vk 0x{vk:02X} should dismiss");
            }
        }
    }
}

#[cfg(windows)]
pub use windows_impl::{MouseHook, QUEUE_SIZE, callback_hits, is_dismiss_key};

#[cfg(target_os = "macos")]
pub use crate::macos::hook::{MouseHook, QUEUE_SIZE, callback_hits};

#[cfg(target_os = "linux")]
pub use crate::linux::hook::{MouseHook, QUEUE_SIZE, callback_hits};

#[cfg(all(test, any(windows, target_os = "macos")))]
mod input_activity_tests {
    use super::*;

    #[test]
    fn auto_copy_wait_guard_and_input_seq_track_newer_input() {
        assert!(!is_auto_copy_waiting());
        {
            let _guard = enter_auto_copy_wait();
            assert!(is_auto_copy_waiting());
        }
        assert!(!is_auto_copy_waiting());

        record_left_up_input_seq();
        let baseline = left_up_input_seq();
        assert_eq!(input_activity_seq(), baseline);
        record_input_activity();
        assert_ne!(input_activity_seq(), baseline);
    }
}
