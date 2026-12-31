//! Global X11 XRecord listener feeding MioClip's gesture detector, with graceful Wayland/headless fallback.

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::record::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ButtonPressEvent, ButtonReleaseEvent,
    ConnectionExt as _, KEY_PRESS_EVENT, KeyButMask, KeyPressEvent, MOTION_NOTIFY_EVENT,
    MotionNotifyEvent,
};
use x11rb::rust_connection::RustConnection;
use x11rb::x11_utils::TryParse;

use crate::hook::gesture::{MouseEventKind, RawMouseEvent};
use crate::types::{Point, Rect};

pub const QUEUE_SIZE: usize = 512;

static SENDER: Mutex<Option<SyncSender<RawMouseEvent>>> = Mutex::new(None);
const DRAG_ACTIVITY_THROTTLE_MS: u32 = 500;
static LEFT_DOWN: AtomicBool = AtomicBool::new(false);
static DOWN_X: AtomicI32 = AtomicI32::new(0);
static DOWN_Y: AtomicI32 = AtomicI32::new(0);
static LAST_MOVE_X: AtomicI32 = AtomicI32::new(0);
static LAST_MOVE_Y: AtomicI32 = AtomicI32::new(0);
static LAST_MOVE_MS: AtomicU32 = AtomicU32::new(0);
static DOWN_PRIMARY_SEQ: AtomicU32 = AtomicU32::new(0);
static UP_PRIMARY_SEQ: AtomicU32 = AtomicU32::new(0);
static DOWN_ATSPI_SEQ: AtomicU64 = AtomicU64::new(0);
static UP_ATSPI_SEQ: AtomicU64 = AtomicU64::new(0);
static DOWN_ATSPI_SIGNAL_SEQ: AtomicU64 = AtomicU64::new(0);
static DOWN_CLIPBOARD_SEQ: AtomicU32 = AtomicU32::new(0);
static DRAG_EXCEEDED: AtomicBool = AtomicBool::new(false);
static DRAG_SAW_IBEAM: AtomicBool = AtomicBool::new(false);
static LAST_CURSOR_SAMPLE_MS: AtomicU32 = AtomicU32::new(0);
static BAR_ACTIVE: AtomicBool = AtomicBool::new(false);
static CALLBACK_HITS: AtomicUsize = AtomicUsize::new(0);

pub fn callback_hits() -> usize {
    CALLBACK_HITS.load(Ordering::Relaxed)
}

pub(crate) fn gesture_primary_seq_pair() -> (u32, u32) {
    (
        DOWN_PRIMARY_SEQ.load(Ordering::Acquire),
        UP_PRIMARY_SEQ.load(Ordering::Acquire),
    )
}

pub(crate) fn gesture_atspi_seq_pair() -> (u64, u64) {
    (
        DOWN_ATSPI_SEQ.load(Ordering::Acquire),
        UP_ATSPI_SEQ.load(Ordering::Acquire),
    )
}

pub(crate) fn gesture_atspi_signal_seq() -> u64 {
    DOWN_ATSPI_SIGNAL_SEQ.load(Ordering::Acquire)
}

/// Returns whether pressing the given X11 keysym should dismiss the floating action bar.
/// Pure modifiers, lock keys, PrintScreen, and volume/media keys are ignored.
pub(crate) fn is_dismiss_keysym(keysym: u32) -> bool {
    !matches!(
        keysym,
        // Shift, Ctrl, CapsLock, ShiftLock, Meta, Alt, Super, Hyper
        0xFFE1..=0xFFEE
            // Num Lock, Scroll Lock
            | 0xFF7F
            | 0xFF14
            // Print Screen
            | 0xFF61
            // XF86 Audio Volume Mute / Lower / Raise / Media Play / Stop / Prev / Next
            | 0x1008_FF11..=0x1008_FF17
    )
}

struct KeymapCache {
    min_keycode: u8,
    keysyms_per_keycode: usize,
    keysyms: Vec<u32>,
}

impl KeymapCache {
    fn load(conn: &RustConnection) -> Option<Self> {
        let min_kc = conn.setup().min_keycode;
        let max_kc = conn.setup().max_keycode;
        let count = max_kc.checked_sub(min_kc)?.checked_add(1)?;
        let reply = conn
            .get_keyboard_mapping(min_kc, count)
            .ok()?
            .reply()
            .ok()?;
        let per = reply.keysyms_per_keycode as usize;
        if per == 0 {
            return None;
        }
        Some(Self {
            min_keycode: min_kc,
            keysyms_per_keycode: per,
            keysyms: reply.keysyms,
        })
    }

    fn lookup(&self, keycode: u8) -> u32 {
        if keycode < self.min_keycode {
            return 0;
        }
        let idx = usize::from(keycode - self.min_keycode) * self.keysyms_per_keycode;
        self.keysyms.get(idx).copied().unwrap_or(0)
    }
}

struct StopContext {
    ctx: record::Context,
    ctrl_conn: Mutex<RustConnection>,
}

struct WaylandWatcher {
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    handle: Option<JoinHandle<()>>,
}

impl WaylandWatcher {
    fn start() -> Option<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let stop_t = Arc::clone(&stop);
        let child_t = Arc::clone(&child_slot);
        let handle = std::thread::Builder::new()
            .name("mioclip-wl-primary".into())
            .stack_size(256 * 1024)
            .spawn(move || wayland_primary_watcher(stop_t, child_t))
            .ok()?;
        Some(Self {
            stop,
            child: child_slot,
            handle: Some(handle),
        })
    }
}

impl Drop for WaylandWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        crate::linux::atspi::set_wayland_notifier(None);
        if let Ok(mut guard) = self.child.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub struct MouseHook {
    stop: Option<StopContext>,
    handle: Option<JoinHandle<()>>,
    wl_watcher: Option<WaylandWatcher>,
}

impl MouseHook {
    pub fn start() -> anyhow::Result<(Self, Receiver<RawMouseEvent>)> {
        let (tx, rx) = sync_channel(QUEUE_SIZE);
        if let Ok(mut guard) = SENDER.lock() {
            *guard = Some(tx);
        }

        // Start clipboard/PRIMARY XFixes watcher and AT-SPI2 monitor eagerly.
        crate::capture::clipboard::ensure_selection_watcher();
        crate::linux::atspi::ensure_started();

        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("mioclip-mouse-hook".into())
            .stack_size(512 * 1024)
            .spawn(move || hook_thread(ready_tx))?;

        match ready_rx.recv() {
            Ok(Some(stop)) => Ok((
                Self {
                    stop: Some(stop),
                    handle: Some(handle),
                    wl_watcher: None,
                },
                rx,
            )),
            Ok(None) => {
                let _ = handle.join();
                let wl_watcher = if crate::linux::is_wayland_session() {
                    tracing::info!(
                        "X11 XRecord unavailable on Wayland; enabling debounced PRIMARY watcher (Path C)"
                    );
                    WaylandWatcher::start()
                } else {
                    tracing::info!(
                        "X11 XRecord unavailable (headless); running in hotkey-only mode"
                    );
                    None
                };
                Ok((
                    Self {
                        stop: None,
                        handle: None,
                        wl_watcher,
                    },
                    rx,
                ))
            }
            Err(_) => {
                let _ = handle.join();
                tracing::warn!("mouse hook thread exited early; running in hotkey-only mode");
                Ok((
                    Self {
                        stop: None,
                        handle: None,
                        wl_watcher: None,
                    },
                    rx,
                ))
            }
        }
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
        drop(self.wl_watcher.take());
        if let Ok(mut guard) = SENDER.lock() {
            *guard = None;
        }
        if let Some(stop) = self.stop.take()
            && let Ok(conn) = stop.ctrl_conn.lock()
        {
            let _ = conn.record_disable_context(stop.ctx);
            let _ = conn.record_free_context(stop.ctx);
            let _ = conn.flush();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

enum WaylandSignal {
    PrimaryChanged,
    AtspiChanged { seq: u64, anchor: Option<Point> },
}

fn wayland_primary_watcher(stop: Arc<AtomicBool>, child_slot: Arc<Mutex<Option<Child>>>) {
    let (sig_tx, sig_rx) = sync_channel::<WaylandSignal>(64);

    let (atspi_tx, atspi_rx) = sync_channel::<(u64, Option<Point>)>(32);
    crate::linux::atspi::set_wayland_notifier(Some(atspi_tx));
    let atspi_sig_tx = sig_tx.clone();
    let atspi_fwd_handle = std::thread::Builder::new()
        .name("mioclip-wl-atspi-rx".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            while let Ok((seq, anchor)) = atspi_rx.recv() {
                let _ = atspi_sig_tx.try_send(WaylandSignal::AtspiChanged { seq, anchor });
            }
        });

    let wl_reader_handle = match Command::new("wl-paste")
        .args(["--primary", "--watch", "echo", "changed"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            let stdout = child.stdout.take();
            if let Ok(mut guard) = child_slot.lock() {
                *guard = Some(child);
            }
            if let Some(stdout) = stdout {
                let stop_reader = Arc::clone(&stop);
                let wl_sig_tx = sig_tx.clone();
                std::thread::Builder::new()
                    .name("mioclip-wl-primary-rx".into())
                    .stack_size(128 * 1024)
                    .spawn(move || {
                        let reader = BufReader::new(stdout);
                        for line in reader.lines() {
                            if stop_reader.load(Ordering::Acquire) || line.is_err() {
                                break;
                            }
                            if wl_sig_tx.try_send(WaylandSignal::PrimaryChanged).is_err() {
                                break;
                            }
                        }
                    })
                    .ok()
            } else {
                None
            }
        }
        Err(_) => {
            tracing::debug!("wl-paste unavailable for Wayland PRIMARY watcher; using AT-SPI2 only");
            None
        }
    };
    drop(sig_tx);

    let debounce = Duration::from_millis(280);
    let mut pending = false;
    let mut pending_atspi_seq: Option<u64> = None;
    let mut pending_anchor: Option<Point> = None;

    while !stop.load(Ordering::Acquire) {
        let wait_res = if pending {
            sig_rx.recv_timeout(debounce)
        } else {
            sig_rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match wait_res {
            Ok(WaylandSignal::PrimaryChanged) => {
                crate::capture::clipboard::bump_primary_seq();
                pending = true;
            }
            Ok(WaylandSignal::AtspiChanged { seq, anchor }) => {
                pending_atspi_seq = Some(seq);
                if anchor.is_some() {
                    pending_anchor = anchor;
                }
                pending = true;
            }
            Err(RecvTimeoutError::Timeout) if pending => {
                pending = false;
                let seq = crate::capture::clipboard::primary_change_count();
                DOWN_PRIMARY_SEQ.store(seq.wrapping_sub(1), Ordering::Release);
                UP_PRIMARY_SEQ.store(seq, Ordering::Release);
                if let Some(aseq) = pending_atspi_seq.take() {
                    DOWN_ATSPI_SEQ.store(aseq.saturating_sub(1), Ordering::Release);
                    UP_ATSPI_SEQ.store(aseq, Ordering::Release);
                    DOWN_ATSPI_SIGNAL_SEQ.store(
                        crate::linux::atspi::signal_sequence().saturating_sub(1),
                        Ordering::Release,
                    );
                } else {
                    let cur_aseq = crate::linux::atspi::sequence();
                    DOWN_ATSPI_SEQ.store(cur_aseq, Ordering::Release);
                    UP_ATSPI_SEQ.store(cur_aseq, Ordering::Release);
                    DOWN_ATSPI_SIGNAL_SEQ
                        .store(crate::linux::atspi::signal_sequence(), Ordering::Release);
                }
                let pt = pending_anchor.take().unwrap_or_else(crate::win::cursor_pos);
                let end = Point::new(pt.x + 12, pt.y);
                let t0 = crate::win::tick_count();
                let t1 = t0.wrapping_add(10);
                let t2 = t0.wrapping_add(20);
                let base = RawMouseEvent {
                    kind: MouseEventKind::LeftDown,
                    point: pt,
                    time_ms: t0,
                    shift: false,
                    ctrl: false,
                    alt: false,
                    hwnd: 0,
                    root_hwnd: 0,
                    window_rect: Rect::default(),
                    foreground_hwnd: 0,
                    foreground_rect: Rect::default(),
                    cursor: 1,
                    saw_ibeam: true,
                    clipboard_sequence: 0,
                    wheel_dy: 0,
                    wheel_dx: 0,
                    wheel_continuous: false,
                };
                let mv = RawMouseEvent {
                    kind: MouseEventKind::Move,
                    point: end,
                    time_ms: t1,
                    cursor: 0,
                    saw_ibeam: false,
                    ..base
                };
                let up = RawMouseEvent {
                    kind: MouseEventKind::LeftUp,
                    point: end,
                    time_ms: t2,
                    clipboard_sequence: crate::capture::clipboard::change_count(),
                    ..base
                };
                if let Ok(guard) = SENDER.lock()
                    && let Some(tx) = guard.as_ref()
                {
                    let _ = tx.try_send(base);
                    let _ = tx.try_send(mv);
                    let _ = tx.try_send(up);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    crate::linux::atspi::set_wayland_notifier(None);
    if let Ok(mut guard) = child_slot.lock()
        && let Some(mut c) = guard.take()
    {
        let _ = c.kill();
        let _ = c.wait();
    }
    if let Some(h) = wl_reader_handle {
        let _ = h.join();
    }
    if let Ok(h) = atspi_fwd_handle {
        let _ = h.join();
    }
}

fn hook_thread(ready: std::sync::mpsc::Sender<Option<StopContext>>) {
    if crate::linux::is_wayland_session() && std::env::var_os("DISPLAY").is_none() {
        let _ = ready.send(None);
        return;
    }

    let Ok((ctrl_conn, _)) = RustConnection::connect(None) else {
        let _ = ready.send(None);
        return;
    };
    let Ok((data_conn, _)) = RustConnection::connect(None) else {
        let _ = ready.send(None);
        return;
    };

    if ctrl_conn
        .record_query_version(1, 13)
        .ok()
        .and_then(|c| c.reply().ok())
        .is_none()
    {
        let _ = ready.send(None);
        return;
    }

    let Ok(ctx) = ctrl_conn.generate_id() else {
        let _ = ready.send(None);
        return;
    };
    let range = record::Range {
        device_events: record::Range8 {
            first: KEY_PRESS_EVENT,
            last: MOTION_NOTIFY_EVENT,
        },
        ..record::Range::default()
    };
    let client_spec: record::ClientSpec = record::CS::ALL_CLIENTS.into();
    if ctrl_conn
        .record_create_context(ctx, 0, &[client_spec], &[range])
        .is_err()
        || ctrl_conn.flush().is_err()
    {
        let _ = ready.send(None);
        return;
    }

    let keymap = KeymapCache::load(&ctrl_conn);
    let mut stop = Some(StopContext {
        ctx,
        ctrl_conn: Mutex::new(ctrl_conn),
    });

    // Enable XRecord context first and wait for StartOfData (category == 4) before
    // returning from MouseHook::start() so an immediate Drop cannot disable an inactive context.
    let Ok(iter) = data_conn.record_enable_context(ctx) else {
        let _ = ready.send(None);
        return;
    };

    for reply_res in iter {
        let Ok(reply) = reply_res else {
            break;
        };
        if (reply.category == 4 || reply.category == 0)
            && let Some(s) = stop.take()
            && ready.send(Some(s)).is_err()
        {
            return;
        }
        // category == 0 is FromServer (X11 device events).
        if reply.category != 0 {
            continue;
        }
        for chunk in reply.data.as_chunks::<32>().0 {
            CALLBACK_HITS.fetch_add(1, Ordering::Relaxed);
            if let Some(ev) = parse_xrecord_event(chunk, keymap.as_ref())
                && let Ok(guard) = SENDER.lock()
                && let Some(tx) = guard.as_ref()
            {
                let _ = tx.try_send(ev);
            }
        }
    }
    if stop.is_some() {
        let _ = ready.send(None);
    }
}

fn parse_xrecord_event(chunk: &[u8], keymap: Option<&KeymapCache>) -> Option<RawMouseEvent> {
    let event_type = chunk[0] & 0x7F;
    let now_ms = crate::win::tick_count();

    match event_type {
        KEY_PRESS_EVENT => {
            if !BAR_ACTIVE.load(Ordering::Relaxed) || crate::win::is_synthetic_input() {
                return None;
            }
            let (kp, _) = KeyPressEvent::try_parse(chunk).ok()?;
            if let Some(km) = keymap {
                let ks = km.lookup(kp.detail);
                if ks != 0 && !is_dismiss_keysym(ks) {
                    return None;
                }
            }
            Some(RawMouseEvent::key_down(now_ms))
        }
        BUTTON_PRESS_EVENT => {
            let (bp, _) = ButtonPressEvent::try_parse(chunk).ok()?;
            let point = Point::new(i32::from(bp.root_x), i32::from(bp.root_y));
            let kind = match bp.detail {
                1 => {
                    DOWN_X.store(point.x, Ordering::Relaxed);
                    DOWN_Y.store(point.y, Ordering::Relaxed);
                    LAST_MOVE_X.store(point.x, Ordering::Relaxed);
                    LAST_MOVE_Y.store(point.y, Ordering::Relaxed);
                    LAST_MOVE_MS.store(now_ms, Ordering::Relaxed);
                    DOWN_PRIMARY_SEQ.store(
                        crate::capture::clipboard::primary_change_count(),
                        Ordering::Release,
                    );
                    DOWN_ATSPI_SEQ.store(crate::linux::atspi::sequence(), Ordering::Release);
                    DOWN_ATSPI_SIGNAL_SEQ
                        .store(crate::linux::atspi::signal_sequence(), Ordering::Release);
                    DOWN_CLIPBOARD_SEQ
                        .store(crate::capture::clipboard::change_count(), Ordering::Release);
                    DRAG_EXCEEDED.store(false, Ordering::Relaxed);
                    DRAG_SAW_IBEAM.store(false, Ordering::Relaxed);
                    LAST_CURSOR_SAMPLE_MS.store(now_ms, Ordering::Relaxed);
                    LEFT_DOWN.store(true, Ordering::Relaxed);
                    MouseEventKind::LeftDown
                }
                4..=7 => MouseEventKind::Wheel,
                _ => {
                    LEFT_DOWN.store(false, Ordering::Relaxed);
                    DRAG_EXCEEDED.store(false, Ordering::Relaxed);
                    DRAG_SAW_IBEAM.store(false, Ordering::Relaxed);
                    MouseEventKind::OtherDown
                }
            };
            Some(build_mouse_event(kind, point, bp.state, now_ms, false))
        }
        BUTTON_RELEASE_EVENT => {
            let (br, _) = ButtonReleaseEvent::try_parse(chunk).ok()?;
            if br.detail != 1 {
                return None;
            }
            let point = Point::new(i32::from(br.root_x), i32::from(br.root_y));
            LEFT_DOWN.store(false, Ordering::Relaxed);
            DRAG_EXCEEDED.store(false, Ordering::Relaxed);
            let saw_ibeam = DRAG_SAW_IBEAM.swap(false, Ordering::Relaxed);
            UP_PRIMARY_SEQ.store(
                crate::capture::clipboard::primary_change_count(),
                Ordering::Release,
            );
            UP_ATSPI_SEQ.store(crate::linux::atspi::sequence(), Ordering::Release);
            Some(build_mouse_event(
                MouseEventKind::LeftUp,
                point,
                br.state,
                now_ms,
                saw_ibeam,
            ))
        }
        MOTION_NOTIFY_EVENT => {
            if !LEFT_DOWN.load(Ordering::Relaxed) {
                return None;
            }
            let (mn, _) = MotionNotifyEvent::try_parse(chunk).ok()?;
            let point = Point::new(i32::from(mn.root_x), i32::from(mn.root_y));
            if !DRAG_SAW_IBEAM.load(Ordering::Relaxed) {
                let last = LAST_CURSOR_SAMPLE_MS.load(Ordering::Relaxed);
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
                let dx = i64::from(point.x - LAST_MOVE_X.load(Ordering::Relaxed));
                let dy = i64::from(point.y - LAST_MOVE_Y.load(Ordering::Relaxed));
                if dx * dx + dy * dy < 64 {
                    return None;
                }
                LAST_MOVE_X.store(point.x, Ordering::Relaxed);
                LAST_MOVE_Y.store(point.y, Ordering::Relaxed);
                LAST_MOVE_MS.store(now_ms, Ordering::Relaxed);
            } else {
                let dx = i64::from(point.x - DOWN_X.load(Ordering::Relaxed));
                let dy = i64::from(point.y - DOWN_Y.load(Ordering::Relaxed));
                if dx * dx + dy * dy < 64 {
                    return None;
                }
                DRAG_EXCEEDED.store(true, Ordering::Relaxed);
                LAST_MOVE_X.store(point.x, Ordering::Relaxed);
                LAST_MOVE_Y.store(point.y, Ordering::Relaxed);
                LAST_MOVE_MS.store(now_ms, Ordering::Relaxed);
            }
            Some(RawMouseEvent {
                kind: MouseEventKind::Move,
                point,
                time_ms: now_ms,
                shift: false,
                ctrl: false,
                alt: false,
                hwnd: 0,
                root_hwnd: 0,
                window_rect: Rect::default(),
                foreground_hwnd: 0,
                foreground_rect: Rect::default(),
                cursor: 0,
                saw_ibeam: false,
                clipboard_sequence: 0,
                wheel_dy: 0,
                wheel_dx: 0,
                wheel_continuous: false,
            })
        }
        _ => None,
    }
}

fn build_mouse_event(
    kind: MouseEventKind,
    point: Point,
    state: KeyButMask,
    now_ms: u32,
    saw_ibeam: bool,
) -> RawMouseEvent {
    let is_left = matches!(kind, MouseEventKind::LeftDown | MouseEventKind::LeftUp);
    let (cursor, hwnd, root_hwnd, window_rect, foreground_hwnd, foreground_rect) = if is_left {
        let ibeam = crate::win::sample_cursor_is_ibeam();
        if kind == MouseEventKind::LeftDown && ibeam {
            DRAG_SAW_IBEAM.store(true, Ordering::Relaxed);
        }
        let cursor = if ibeam { 1 } else { 0 };
        let fg = crate::win::foreground_window().map_or(0, |w| w.0);
        let fg_rect = crate::win::window_rect(crate::win::to_hwnd(fg));
        let (hit_hwnd, is_overlay) = crate::win::hit_test_window(point);
        let resolved_hwnd = if hit_hwnd != 0 { hit_hwnd } else { fg };
        let win_rect = if is_overlay {
            Rect::default()
        } else if resolved_hwnd == fg {
            fg_rect
        } else {
            crate::win::window_rect(crate::win::to_hwnd(resolved_hwnd))
        };
        (cursor, resolved_hwnd, resolved_hwnd, win_rect, fg, fg_rect)
    } else if matches!(kind, MouseEventKind::Wheel | MouseEventKind::OtherDown)
        && BAR_ACTIVE.load(Ordering::Relaxed)
    {
        let (hit_hwnd, _) = crate::win::hit_test_window(point);
        (0, hit_hwnd, hit_hwnd, Rect::default(), 0, Rect::default())
    } else {
        (0, 0, 0, Rect::default(), 0, Rect::default())
    };

    RawMouseEvent {
        kind,
        point,
        time_ms: now_ms,
        shift: is_left && state.contains(KeyButMask::SHIFT),
        ctrl: is_left && state.contains(KeyButMask::CONTROL),
        alt: is_left && state.contains(KeyButMask::MOD1),
        hwnd,
        root_hwnd,
        window_rect,
        foreground_hwnd,
        foreground_rect,
        cursor,
        saw_ibeam,
        clipboard_sequence: if kind == MouseEventKind::LeftUp {
            DOWN_CLIPBOARD_SEQ.load(Ordering::Acquire)
        } else {
            0
        },
        wheel_dy: if kind == MouseEventKind::Wheel {
            120
        } else {
            0
        },
        wheel_dx: 0,
        wheel_continuous: false,
    }
}

#[cfg(test)]
mod tests {
    use super::is_dismiss_keysym;

    #[test]
    fn pure_modifiers_locks_print_and_media_keysyms_do_not_dismiss() {
        for ks in [
            0xFFE1,
            0xFFE2,
            0xFFE3,
            0xFFE4,
            0xFFE5,
            0xFFE9,
            0xFFEA,
            0xFFEB, // Shift/Ctrl/Caps/Alt/Super
            0xFF7F,
            0xFF14, // NumLock / ScrollLock
            0xFF61, // PrintScreen
            0x1008_FF11,
            0x1008_FF12,
            0x1008_FF13, // Volume Down/Mute/Up
        ] {
            assert!(!is_dismiss_keysym(ks), "keysym 0x{ks:X} should not dismiss");
        }
    }

    #[test]
    fn typing_and_navigation_keysyms_dismiss() {
        for ks in [
            0x0061, // 'a'
            0x0020, // Space
            0xFF08, // BackSpace
            0xFF0D, // Return
            0xFF1B, // Escape
            0xFF51, 0xFF52, 0xFF53, 0xFF54, // Arrow keys
        ] {
            assert!(is_dismiss_keysym(ks), "keysym 0x{ks:X} should dismiss");
        }
    }
}
