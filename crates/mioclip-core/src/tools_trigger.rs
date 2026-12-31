//! Game-safe extra mouse trigger monitor for the Tools Bar (middle-button hold).
//!
//! - Windows: uses Raw Input (`WM_INPUT` + `RIDEV_INPUTSINK`) on a hidden `HWND_MESSAGE`
//!   thread so it never blocks high-polling-rate gaming mice or modifies input streams,
//!   guarded by 4-layer gaming/fullscreen suppression (hidden cursor, clipped cursor,
//!   `SHQueryUserNotificationState`, and borderless fullscreen detection).
//! - macOS: passive `CGEventTap` (`ListenOnly`) watching middle-button (`button == 2`)
//!   hold events with `AXFullScreen` suppression.

use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Instant;

pub const MIDDLE_HOLD_MS: u32 = 300;
/// Logical drift tolerance (DIP / macOS pt) while holding the middle button.
/// Scaled by monitor DPI on Windows so 100% / 150% / 200% screens and macOS Retina
/// share the same physical tremor tolerance.
pub const MIDDLE_HOLD_MAX_DRIFT_DIP: i32 = 10;
/// Legacy alias kept for compatibility.
pub const MIDDLE_HOLD_MAX_DRIFT_PX: i32 = MIDDLE_HOLD_MAX_DRIFT_DIP;

static MIDDLE_HOLD_DRIFT_DIP: AtomicI32 = AtomicI32::new(MIDDLE_HOLD_MAX_DRIFT_DIP);

/// Updates the logical drift radius (DIP / pt) used by subsequent middle-button holds.
pub fn set_middle_hold_drift_dip(dip: i32) {
    MIDDLE_HOLD_DRIFT_DIP.store(dip.clamp(1, 64), Ordering::Release);
}

/// Returns the active logical drift radius (DIP / pt).
pub fn middle_hold_drift_dip() -> i32 {
    MIDDLE_HOLD_DRIFT_DIP.load(Ordering::Acquire).clamp(1, 64)
}
/// Cumulative discrete wheel notches tolerated while holding the middle button
/// before treating the input as deliberate scrolling (helps free-spin / magnetic
/// wheels like Logitech MX Anywhere 3 / Master 3).
pub const MIDDLE_HOLD_MAX_WHEEL_NOTCHES: i64 = 3;
/// Standard Windows `WHEEL_DELTA` units per discrete scroll notch.
pub const MIDDLE_HOLD_WHEEL_DELTA_PER_NOTCH: i64 = 120;
/// Cumulative raw wheel delta units tolerated while holding the middle button
/// (supports high-resolution / magnetic smooth-scroll wheels emitting sub-120 deltas).
pub const MIDDLE_HOLD_MAX_WHEEL_RAW_DELTA: i64 =
    MIDDLE_HOLD_MAX_WHEEL_NOTCHES * MIDDLE_HOLD_WHEEL_DELTA_PER_NOTCH;
/// Total absolute raw wheel travel tolerated across alternating back-and-forth jitter
/// (8 notches = 960) even when signed net displacement stays near zero.
pub const MIDDLE_HOLD_MAX_WHEEL_RAW_TRAVEL: i64 = 8 * MIDDLE_HOLD_WHEEL_DELTA_PER_NOTCH;
/// Cumulative macOS continuous scroll points tolerated while holding the middle button.
pub const MIDDLE_HOLD_MAX_WHEEL_POINTS: i64 = 60;
/// Total absolute macOS continuous scroll travel tolerated across alternating jitter.
pub const MIDDLE_HOLD_MAX_WHEEL_POINTS_TRAVEL: i64 = 180;
/// Grace window (ms) after opening the Tools Bar via middle-button hold during which
/// incidental scroll wheel rebound on finger lift requires crossing a distance threshold
/// before dismissing the bar.
pub const MIDDLE_HOLD_DISMISS_WHEEL_GRACE_MS: u32 = 800;
/// Signed per-axis discrete notches required to dismiss the Tools Bar during the
/// post-show wheel protection window (2 notches = 240 raw `WHEEL_DELTA` units).
pub const MIDDLE_HOLD_DISMISS_WHEEL_NOTCHES: i64 = 2;
pub const MIDDLE_HOLD_DISMISS_WHEEL_RAW_DELTA: i64 =
    MIDDLE_HOLD_DISMISS_WHEEL_NOTCHES * MIDDLE_HOLD_WHEEL_DELTA_PER_NOTCH;
/// Total absolute raw wheel travel backstop during the post-show protection window (6 notches).
pub const MIDDLE_HOLD_DISMISS_WHEEL_RAW_TRAVEL: i64 = 6 * MIDDLE_HOLD_WHEEL_DELTA_PER_NOTCH;
/// Signed per-axis macOS continuous scroll points required to dismiss during protection.
pub const MIDDLE_HOLD_DISMISS_WHEEL_POINTS: i64 = 40;
/// Total absolute macOS continuous scroll travel backstop during protection.
pub const MIDDLE_HOLD_DISMISS_WHEEL_POINTS_TRAVEL: i64 = 120;

/// Converts a logical DIP drift radius into physical pixels for a given monitor scale.
#[allow(dead_code)]
pub(crate) fn scaled_drift_radius_px(base_dip: i32, scale: f64) -> i32 {
    let clamped = if scale.is_finite() && scale > 0.5 {
        scale.clamp(0.5, 4.0)
    } else {
        1.0
    };
    ((base_dip.max(1) as f64) * clamped).round().max(1.0) as i32
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct MiddleHoldTracker {
    active: bool,
    start_x: i32,
    start_y: i32,
    max_drift_px: i32,
    wheel_raw_net_y: i64,
    wheel_raw_net_x: i64,
    wheel_raw_travel: i64,
    wheel_pts_net_y: i64,
    wheel_pts_net_x: i64,
    wheel_pts_travel: i64,
}

impl Default for MiddleHoldTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl MiddleHoldTracker {
    pub(crate) const fn new() -> Self {
        Self {
            active: false,
            start_x: 0,
            start_y: 0,
            max_drift_px: MIDDLE_HOLD_MAX_DRIFT_DIP,
            wheel_raw_net_y: 0,
            wheel_raw_net_x: 0,
            wheel_raw_travel: 0,
            wheel_pts_net_y: 0,
            wheel_pts_net_x: 0,
            wheel_pts_travel: 0,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    #[allow(dead_code)]
    fn within_radius(&self, x: i32, y: i32) -> bool {
        let dx = (x as i64) - (self.start_x as i64);
        let dy = (y as i64) - (self.start_y as i64);
        let r = self.max_drift_px.max(1) as i64;
        dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy)) <= r.saturating_mul(r)
    }

    #[allow(dead_code)]
    pub(crate) fn on_down_at(&mut self, x: i32, y: i32, max_drift_px: i32, _now: Instant) {
        self.active = true;
        self.start_x = x;
        self.start_y = y;
        self.max_drift_px = max_drift_px.max(1);
        self.wheel_raw_net_y = 0;
        self.wheel_raw_net_x = 0;
        self.wheel_raw_travel = 0;
        self.wheel_pts_net_y = 0;
        self.wheel_pts_net_x = 0;
        self.wheel_pts_travel = 0;
    }

    #[allow(dead_code)]
    pub(crate) fn on_down(&mut self, x: i32, y: i32) {
        self.on_down_at(x, y, MIDDLE_HOLD_MAX_DRIFT_DIP, Instant::now());
    }

    /// Returns `true` when pointer drift exceeded the circular radius and hold was cancelled.
    #[allow(dead_code)]
    pub(crate) fn on_move(&mut self, x: i32, y: i32) -> bool {
        if !self.active {
            return false;
        }
        if !self.within_radius(x, y) {
            self.on_cancel();
            true
        } else {
            false
        }
    }

    /// Tracks signed per-axis raw wheel displacement plus a wider absolute travel backstop
    /// so magnetic/free-spin wheel jitter (e.g. `+15, -15`) cancels out instead of aborting
    /// middle-button hold, while deliberate unidirectional scrolling or violent back-and-forth
    /// spinning cancels promptly.
    #[allow(dead_code)]
    pub(crate) fn on_wheel_raw_delta_xy(&mut self, dy: i64, dx: i64) -> bool {
        if !self.active || (dy == 0 && dx == 0) {
            return false;
        }
        self.wheel_raw_net_y = self.wheel_raw_net_y.saturating_add(dy);
        self.wheel_raw_net_x = self.wheel_raw_net_x.saturating_add(dx);
        self.wheel_raw_travel = self
            .wheel_raw_travel
            .saturating_add(dy.saturating_abs())
            .saturating_add(dx.saturating_abs());
        if self.wheel_raw_net_y.saturating_abs() > MIDDLE_HOLD_MAX_WHEEL_RAW_DELTA
            || self.wheel_raw_net_x.saturating_abs() > MIDDLE_HOLD_MAX_WHEEL_RAW_DELTA
            || self.wheel_raw_travel > MIDDLE_HOLD_MAX_WHEEL_RAW_TRAVEL
        {
            self.on_cancel();
            true
        } else {
            false
        }
    }

    #[allow(dead_code)]
    pub(crate) fn on_wheel_raw_delta(&mut self, dy: i64) -> bool {
        self.on_wheel_raw_delta_xy(dy, 0)
    }

    #[allow(dead_code)]
    pub(crate) fn on_wheel_discrete_xy(&mut self, dy_notches: i64, dx_notches: i64) -> bool {
        self.on_wheel_raw_delta_xy(
            dy_notches.saturating_mul(MIDDLE_HOLD_WHEEL_DELTA_PER_NOTCH),
            dx_notches.saturating_mul(MIDDLE_HOLD_WHEEL_DELTA_PER_NOTCH),
        )
    }

    #[allow(dead_code)]
    pub(crate) fn on_wheel_discrete(&mut self, dy_notches: i64) -> bool {
        self.on_wheel_discrete_xy(dy_notches, 0)
    }

    /// Tracks signed per-axis macOS continuous scroll points plus a wider absolute travel
    /// backstop so alternating micro-jitter cancels out while real scrolling cancels promptly.
    #[allow(dead_code)]
    pub(crate) fn on_wheel_continuous_xy(&mut self, dy_pts: i64, dx_pts: i64) -> bool {
        if !self.active || (dy_pts == 0 && dx_pts == 0) {
            return false;
        }
        self.wheel_pts_net_y = self.wheel_pts_net_y.saturating_add(dy_pts);
        self.wheel_pts_net_x = self.wheel_pts_net_x.saturating_add(dx_pts);
        self.wheel_pts_travel = self
            .wheel_pts_travel
            .saturating_add(dy_pts.saturating_abs())
            .saturating_add(dx_pts.saturating_abs());
        if self.wheel_pts_net_y.saturating_abs() > MIDDLE_HOLD_MAX_WHEEL_POINTS
            || self.wheel_pts_net_x.saturating_abs() > MIDDLE_HOLD_MAX_WHEEL_POINTS
            || self.wheel_pts_travel > MIDDLE_HOLD_MAX_WHEEL_POINTS_TRAVEL
        {
            self.on_cancel();
            true
        } else {
            false
        }
    }

    #[allow(dead_code)]
    pub(crate) fn on_wheel_continuous(&mut self, dy_pts: i64) -> bool {
        self.on_wheel_continuous_xy(dy_pts, 0)
    }

    #[allow(dead_code)]
    pub(crate) fn on_cancel(&mut self) {
        self.active = false;
        self.wheel_raw_net_y = 0;
        self.wheel_raw_net_x = 0;
        self.wheel_raw_travel = 0;
        self.wheel_pts_net_y = 0;
        self.wheel_pts_net_x = 0;
        self.wheel_pts_travel = 0;
    }

    /// Returns `true` if hold remained active and within circular drift tolerance, then resets state.
    #[allow(dead_code)]
    pub(crate) fn on_timer(&mut self, cur_x: i32, cur_y: i32) -> bool {
        if !self.active {
            return false;
        }
        let ok = self.within_radius(cur_x, cur_y);
        self.on_cancel();
        ok
    }
}

#[cfg(windows)]
mod platform {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::{OnceLock, mpsc};
    use std::thread::JoinHandle;
    use std::time::Instant;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::Input::{
        GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
        RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEMOUSE, RegisterRawInputDevices,
    };
    use windows::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, CreateWindowExW, DefWindowProcW, DestroyWindow,
        DispatchMessageW, GWL_STYLE, GWLP_USERDATA, GetClassNameW, GetClipCursor, GetCursorInfo,
        GetCursorPos, GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowLongPtrW,
        GetWindowLongW, GetWindowRect, HWND_MESSAGE, KillTimer, MSG, PostMessageW,
        RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_5_DOWN, RI_MOUSE_HWHEEL, RI_MOUSE_LEFT_BUTTON_DOWN,
        RI_MOUSE_MIDDLE_BUTTON_DOWN, RI_MOUSE_MIDDLE_BUTTON_UP, RI_MOUSE_RIGHT_BUTTON_DOWN,
        RI_MOUSE_WHEEL, RegisterClassW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, SetTimer, SetWindowLongPtrW, TranslateMessage, WINDOW_EX_STYLE,
        WINDOW_STYLE, WM_CLOSE, WM_DESTROY, WM_INPUT, WM_TIMER, WNDCLASSW, WS_CAPTION,
    };
    use windows::core::w;

    use super::{MIDDLE_HOLD_MS, MiddleHoldTracker, middle_hold_drift_dip, scaled_drift_radius_px};

    const HOLD_TIMER_ID: usize = 0x4D49_4F54;
    const CLIP_MARGIN_PX: i32 = 16;

    struct CallbackBox(Box<dyn Fn() + Send + 'static>);

    thread_local! {
        static TRACKER: RefCell<MiddleHoldTracker> = RefCell::new(MiddleHoldTracker::default());
    }

    fn monitor_scale_at(pt: POINT) -> f64 {
        unsafe {
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            if !mon.is_invalid() {
                let mut dpi_x = 0_u32;
                let mut dpi_y = 0_u32;
                if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
                    && dpi_x > 0
                {
                    return dpi_x.max(96) as f64 / 96.0;
                }
            }
        }
        1.0
    }

    /// 4-layer gaming and fullscreen suppression check:
    /// 1. Hidden cursor (`GetCursorInfo`)
    /// 2. Cursor confined inside a sub-rect of the virtual screen (`GetClipCursor`)
    /// 3. Direct3D fullscreen or presentation mode (`SHQueryUserNotificationState`)
    /// 4. Borderless fullscreen foreground window covering its monitor
    pub fn is_gaming_or_fullscreen() -> bool {
        // Layer 1: hidden cursor (FPS / 3D games)
        let mut ci = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut ci) }.is_ok() && (ci.flags.0 & CURSOR_SHOWING.0) == 0 {
            return true;
        }

        // Layer 2: clipped cursor (MOBA / RTS / windowed-locked games)
        let mut clip = RECT::default();
        if unsafe { GetClipCursor(&mut clip) }.is_ok() {
            let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
            let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
            let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
            let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
            if vw > 0 && vh > 0 && clip.right > clip.left && clip.bottom > clip.top {
                let inset_left = clip.left - vx;
                let inset_top = clip.top - vy;
                let inset_right = (vx + vw) - clip.right;
                let inset_bottom = (vy + vh) - clip.bottom;
                if inset_left > CLIP_MARGIN_PX
                    || inset_top > CLIP_MARGIN_PX
                    || inset_right > CLIP_MARGIN_PX
                    || inset_bottom > CLIP_MARGIN_PX
                {
                    return true;
                }
            }
        }

        // Layer 3: system notification state (exclusive D3D fullscreen / presentation)
        let notif_state = unsafe { SHQueryUserNotificationState() }.ok();
        if matches!(
            notif_state,
            Some(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
        ) {
            return true;
        }

        // Layer 4: borderless fullscreen foreground window covering its monitor
        let fg = unsafe { GetForegroundWindow() };
        if !fg.is_invalid() && !crate::win::is_current_process_window(fg) {
            let mut cls_buf = [0u16; 64];
            let cls_len = unsafe { GetClassNameW(fg, &mut cls_buf) };
            if cls_len > 0 {
                let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
                if matches!(
                    cls.as_str(),
                    "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                ) {
                    return false;
                }
            }
            let mut win_rect = RECT::default();
            if unsafe { GetWindowRect(fg, &mut win_rect) }.is_ok() {
                let hmon = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
                let mut mi = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
                    let m = mi.rcMonitor;
                    let covers_monitor = win_rect.left <= m.left
                        && win_rect.top <= m.top
                        && win_rect.right >= m.right
                        && win_rect.bottom >= m.bottom;
                    if covers_monitor {
                        let style = unsafe { GetWindowLongW(fg, GWL_STYLE) } as u32;
                        let borderless = (style & WS_CAPTION.0) == 0;
                        if borderless || notif_state == Some(QUNS_BUSY) {
                            return true;
                        }
                    }
                }
            }
        }

        false
    }

    fn cancel_hold(hwnd: HWND) {
        TRACKER.with(|t| t.borrow_mut().on_cancel());
        unsafe {
            let _ = KillTimer(Some(hwnd), HOLD_TIMER_ID);
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_INPUT => {
                let mut size = size_of::<RAWINPUT>() as u32;
                let mut raw_buf = std::mem::MaybeUninit::<RAWINPUT>::zeroed();
                let got = unsafe {
                    GetRawInputData(
                        HRAWINPUT(lparam.0 as *mut c_void),
                        RID_INPUT,
                        Some(raw_buf.as_mut_ptr().cast()),
                        &mut size,
                        size_of::<RAWINPUTHEADER>() as u32,
                    )
                };
                if got != u32::MAX && got as usize >= size_of::<RAWINPUTHEADER>() {
                    let raw = unsafe { raw_buf.assume_init_ref() };
                    if raw.header.dwType == RIM_TYPEMOUSE.0 {
                        let mouse = unsafe { &raw.data.mouse };
                        let flags = unsafe { mouse.Anonymous.Anonymous.usButtonFlags } as u32;
                        let middle_down = (flags & RI_MOUSE_MIDDLE_BUTTON_DOWN) != 0;
                        let hard_cancel_flags = RI_MOUSE_MIDDLE_BUTTON_UP
                            | RI_MOUSE_LEFT_BUTTON_DOWN
                            | RI_MOUSE_RIGHT_BUTTON_DOWN
                            | RI_MOUSE_BUTTON_4_DOWN
                            | RI_MOUSE_BUTTON_5_DOWN;
                        let wheel_flags = RI_MOUSE_WHEEL | RI_MOUSE_HWHEEL;
                        let has_hard_cancel = (flags & hard_cancel_flags) != 0;
                        let has_wheel = (flags & wheel_flags) != 0;
                        let active = TRACKER.with(|t| t.borrow().is_active());

                        if !active && !middle_down {
                            return LRESULT(0);
                        }
                        if has_hard_cancel {
                            cancel_hold(hwnd);
                            return LRESULT(0);
                        }
                        if has_wheel {
                            if active {
                                let raw_delta = (unsafe { mouse.Anonymous.Anonymous.usButtonData }
                                    as i16) as i64;
                                let signed_delta = if raw_delta == 0 {
                                    super::MIDDLE_HOLD_WHEEL_DELTA_PER_NOTCH
                                } else {
                                    raw_delta
                                };
                                let (dy, dx) = if (flags & RI_MOUSE_HWHEEL) != 0 {
                                    (0, signed_delta)
                                } else {
                                    (signed_delta, 0)
                                };
                                let cancelled =
                                    TRACKER.with(|t| t.borrow_mut().on_wheel_raw_delta_xy(dy, dx));
                                if cancelled {
                                    unsafe {
                                        let _ = KillTimer(Some(hwnd), HOLD_TIMER_ID);
                                    }
                                }
                                return LRESULT(0);
                            }
                            if !middle_down {
                                return LRESULT(0);
                            }
                        }
                        if middle_down {
                            if !is_gaming_or_fullscreen() {
                                let mut pt = POINT::default();
                                let _ = unsafe { GetCursorPos(&mut pt) };
                                let radius = scaled_drift_radius_px(
                                    middle_hold_drift_dip(),
                                    monitor_scale_at(pt),
                                );
                                TRACKER.with(|t| {
                                    t.borrow_mut()
                                        .on_down_at(pt.x, pt.y, radius, Instant::now())
                                });
                                unsafe {
                                    let _ =
                                        SetTimer(Some(hwnd), HOLD_TIMER_ID, MIDDLE_HOLD_MS, None);
                                }
                            }
                            return LRESULT(0);
                        }
                        if active && (mouse.lLastX != 0 || mouse.lLastY != 0) {
                            let mut pt = POINT::default();
                            let _ = unsafe { GetCursorPos(&mut pt) };
                            let cancelled = TRACKER.with(|t| t.borrow_mut().on_move(pt.x, pt.y));
                            if cancelled {
                                unsafe {
                                    let _ = KillTimer(Some(hwnd), HOLD_TIMER_ID);
                                }
                            }
                        }
                    }
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == HOLD_TIMER_ID {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), HOLD_TIMER_ID);
                    }
                    let mut pt = POINT::default();
                    let _ = unsafe { GetCursorPos(&mut pt) };
                    let fire = TRACKER.with(|t| t.borrow_mut().on_timer(pt.x, pt.y));
                    if fire && !is_gaming_or_fullscreen() {
                        let raw_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
                        if raw_ptr != 0 {
                            let cb = unsafe { &*(raw_ptr as *const CallbackBox) };
                            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                (cb.0)();
                            }));
                        }
                    }
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                cancel_hold(hwnd);
                let rid = RAWINPUTDEVICE {
                    usUsagePage: 0x01,
                    usUsage: 0x02,
                    dwFlags: RIDEV_REMOVE,
                    hwndTarget: HWND::default(),
                };
                unsafe {
                    let _ = RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32);
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    pub struct ToolsTriggerMonitor {
        hwnd: usize,
        handle: Option<JoinHandle<()>>,
    }

    impl ToolsTriggerMonitor {
        pub fn start<F: Fn() + Send + 'static>(on_trigger: F) -> anyhow::Result<Self> {
            let (ready_tx, ready_rx) = mpsc::channel::<anyhow::Result<usize>>();
            let cb_box = Box::new(CallbackBox(Box::new(on_trigger)));
            let handle = std::thread::Builder::new()
                .name("mioclip-tools-trig".into())
                .spawn(move || {
                    static CLASS_INIT: OnceLock<Result<(), String>> = OnceLock::new();
                    let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
                    let class_name = w!("MioClipToolsTrigger");
                    let reg = CLASS_INIT.get_or_init(|| {
                        let wc = WNDCLASSW {
                            lpfnWndProc: Some(wnd_proc),
                            hInstance: hinstance.into(),
                            lpszClassName: class_name,
                            ..Default::default()
                        };
                        let atom = unsafe { RegisterClassW(&wc) };
                        if atom == 0 {
                            let err = std::io::Error::last_os_error();
                            if err.raw_os_error() != Some(1410) {
                                return Err(format!("RegisterClassW failed: {err}"));
                            }
                        }
                        Ok(())
                    });
                    if let Err(e) = reg {
                        let _ = ready_tx.send(Err(anyhow::anyhow!(e.clone())));
                        return;
                    }
                    let hwnd = match unsafe {
                        CreateWindowExW(
                            WINDOW_EX_STYLE::default(),
                            class_name,
                            w!("MioClipToolsTrigger"),
                            WINDOW_STYLE::default(),
                            0,
                            0,
                            0,
                            0,
                            Some(HWND_MESSAGE),
                            None,
                            Some(hinstance.into()),
                            None,
                        )
                    } {
                        Ok(h) if !h.is_invalid() => h,
                        Ok(_) => {
                            let _ = ready_tx.send(Err(anyhow::anyhow!(
                                "CreateWindowExW returned invalid handle"
                            )));
                            return;
                        }
                        Err(e) => {
                            let _ = ready_tx.send(Err(anyhow::anyhow!("CreateWindowExW: {e}")));
                            return;
                        }
                    };

                    let raw_cb = Box::into_raw(cb_box);
                    unsafe {
                        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_cb as isize);
                    }
                    let rid = RAWINPUTDEVICE {
                        usUsagePage: 0x01,
                        usUsage: 0x02,
                        dwFlags: RIDEV_INPUTSINK,
                        hwndTarget: hwnd,
                    };
                    if let Err(e) = unsafe {
                        RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32)
                    } {
                        unsafe {
                            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                            drop(Box::from_raw(raw_cb));
                            let _ = DestroyWindow(hwnd);
                        }
                        let _ = ready_tx
                            .send(Err(anyhow::anyhow!("RegisterRawInputDevices failed: {e}")));
                        return;
                    }

                    if ready_tx.send(Ok(hwnd.0 as usize)).is_err() {
                        let rem = RAWINPUTDEVICE {
                            usUsagePage: 0x01,
                            usUsage: 0x02,
                            dwFlags: RIDEV_REMOVE,
                            hwndTarget: HWND::default(),
                        };
                        unsafe {
                            let _ =
                                RegisterRawInputDevices(&[rem], size_of::<RAWINPUTDEVICE>() as u32);
                            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                            drop(Box::from_raw(raw_cb));
                            let _ = DestroyWindow(hwnd);
                        }
                        return;
                    }

                    let mut msg = MSG::default();
                    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                        let _ = unsafe { TranslateMessage(&msg) };
                        unsafe { DispatchMessageW(&msg) };
                    }
                    TRACKER.with(|t| t.borrow_mut().on_cancel());
                    unsafe {
                        drop(Box::from_raw(raw_cb));
                    }
                })?;

            match ready_rx.recv() {
                Ok(Ok(hwnd)) => Ok(Self {
                    hwnd,
                    handle: Some(handle),
                }),
                Ok(Err(e)) => {
                    let _ = handle.join();
                    Err(e)
                }
                Err(_) => {
                    let _ = handle.join();
                    Err(anyhow::anyhow!(
                        "tools trigger monitor thread exited before startup"
                    ))
                }
            }
        }
    }

    impl Drop for ToolsTriggerMonitor {
        fn drop(&mut self) {
            if self.hwnd != 0 {
                let _ = unsafe {
                    PostMessageW(
                        Some(HWND(self.hwnd as *mut _)),
                        WM_CLOSE,
                        WPARAM(0),
                        LPARAM(0),
                    )
                };
            }
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use crate::macos::ffi::{
        AXUIElementCreateApplication, CFMachPortCreateRunLoopSource, CFMachPortRef, CFRelease,
        CFRetain, CFRunLoopAddSource, CFRunLoopGetCurrent, CFRunLoopRef, CFRunLoopRun,
        CFRunLoopStop, CFRunLoopWakeUp, CFTypeRef, CGEventGetIntegerValueField, CGEventGetLocation,
        CGEventMask, CGEventRef, CGEventTapCreate, CGEventTapEnable, CGEventTapProxy, CGEventType,
        CfGuard, K_CG_EVENT_KEY_DOWN, K_CG_EVENT_LEFT_MOUSE_DOWN, K_CG_EVENT_OTHER_MOUSE_DOWN,
        K_CG_EVENT_OTHER_MOUSE_DRAGGED, K_CG_EVENT_OTHER_MOUSE_UP, K_CG_EVENT_RIGHT_MOUSE_DOWN,
        K_CG_EVENT_SCROLL_WHEEL, K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT,
        K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT, K_CG_EVENT_TAP_OPTION_LISTEN_ONLY,
        K_CG_HEAD_INSERT_EVENT_TAP, K_CG_MOUSE_EVENT_BUTTON_NUMBER,
        K_CG_SCROLL_WHEEL_EVENT_DELTA_AXIS1, K_CG_SCROLL_WHEEL_EVENT_DELTA_AXIS2,
        K_CG_SCROLL_WHEEL_EVENT_IS_CONTINUOUS, K_CG_SCROLL_WHEEL_EVENT_MOMENTUM_PHASE,
        K_CG_SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS1, K_CG_SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS2,
        K_CG_SESSION_EVENT_TAP, ax_copy_attr, ax_copy_bool, kCFRunLoopCommonModes,
    };

    use super::{MIDDLE_HOLD_MS, MiddleHoldTracker, middle_hold_drift_dip};

    static TAP_PTR: AtomicUsize = AtomicUsize::new(0);
    static HOLD_GEN: AtomicU64 = AtomicU64::new(0);
    static TRACKER: Mutex<MiddleHoldTracker> = Mutex::new(MiddleHoldTracker::new());
    type TriggerCb = Arc<Mutex<Box<dyn Fn() + Send + 'static>>>;
    type StopFlag = Arc<(Mutex<bool>, Condvar)>;
    static CALLBACK: Mutex<Option<TriggerCb>> = Mutex::new(None);
    static STOP_FLAG: Mutex<Option<StopFlag>> = Mutex::new(None);

    pub fn is_gaming_or_fullscreen() -> bool {
        let Some(fg) = crate::win::foreground_window() else {
            return false;
        };
        if crate::win::is_current_process_window(fg) {
            return false;
        }
        #[allow(clippy::unnecessary_cast)]
        let pid = fg.0 as i32;
        if pid <= 0 {
            return false;
        }
        let app = unsafe { AXUIElementCreateApplication(pid) };
        let Some(app_guard) = CfGuard::new(app as CFTypeRef) else {
            return false;
        };
        let Some(win_guard) = ax_copy_attr(app_guard.as_ptr().cast_mut(), "AXFocusedWindow") else {
            return false;
        };
        ax_copy_bool(win_guard.as_ptr().cast_mut(), "AXFullScreen").unwrap_or(false)
    }

    fn cancel_hold() {
        HOLD_GEN.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut t) = TRACKER.lock() {
            t.on_cancel();
        }
    }

    unsafe extern "C" fn tap_callback(
        _proxy: CGEventTapProxy,
        event_type: CGEventType,
        event: CGEventRef,
        _user_info: *mut c_void,
    ) -> CGEventRef {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if event_type == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT
                || event_type == K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT
            {
                let tap = TAP_PTR.load(Ordering::Acquire) as CFMachPortRef;
                if !tap.is_null() {
                    unsafe {
                        CGEventTapEnable(tap, true);
                    }
                }
                return;
            }
            if event.is_null() {
                return;
            }
            match event_type {
                K_CG_EVENT_OTHER_MOUSE_DOWN => {
                    let btn = unsafe {
                        CGEventGetIntegerValueField(event, K_CG_MOUSE_EVENT_BUTTON_NUMBER)
                    };
                    if btn == 2 {
                        // Do NOT call `is_gaming_or_fullscreen()` synchronously inside the
                        // CGEventTap callback: cross-process AX IPC can stall and trigger
                        // TAP_DISABLED_BY_TIMEOUT. The worker thread re-checks before firing.
                        let pt = unsafe { CGEventGetLocation(event) };
                        let x = pt.x.round() as i32;
                        let y = pt.y.round() as i32;
                        let hold_gen = HOLD_GEN.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
                        if let Ok(mut t) = TRACKER.lock() {
                            t.on_down_at(x, y, middle_hold_drift_dip(), Instant::now());
                        }
                        let stop = STOP_FLAG.lock().ok().and_then(|g| g.clone());
                        let cb = CALLBACK.lock().ok().and_then(|g| g.clone());
                        let _ = std::thread::Builder::new()
                            .name("mioclip-tools-hold".into())
                            .spawn(move || {
                                if let Some(pair) = stop {
                                    let (lock, cv) = &*pair;
                                    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                                    if *guard {
                                        return;
                                    }
                                    let (after, _) = cv
                                        .wait_timeout(
                                            guard,
                                            Duration::from_millis(MIDDLE_HOLD_MS as u64),
                                        )
                                        .unwrap_or_else(|e| e.into_inner());
                                    if *after {
                                        return;
                                    }
                                } else {
                                    std::thread::sleep(Duration::from_millis(
                                        MIDDLE_HOLD_MS as u64,
                                    ));
                                }
                                if HOLD_GEN.load(Ordering::Acquire) != hold_gen {
                                    return;
                                }
                                let cur = crate::win::cursor_pos();
                                let fire = TRACKER
                                    .lock()
                                    .ok()
                                    .is_some_and(|mut t| t.on_timer(cur.x, cur.y));
                                if fire
                                    && !is_gaming_or_fullscreen()
                                    && let Some(f) = cb
                                    && let Ok(guard) = f.lock()
                                {
                                    (*guard)();
                                }
                            });
                    } else {
                        cancel_hold();
                    }
                }
                K_CG_EVENT_OTHER_MOUSE_UP => {
                    let btn = unsafe {
                        CGEventGetIntegerValueField(event, K_CG_MOUSE_EVENT_BUTTON_NUMBER)
                    };
                    if btn == 2 {
                        cancel_hold();
                    }
                }
                K_CG_EVENT_LEFT_MOUSE_DOWN | K_CG_EVENT_RIGHT_MOUSE_DOWN | K_CG_EVENT_KEY_DOWN => {
                    cancel_hold();
                }
                K_CG_EVENT_SCROLL_WHEEL => {
                    let momentum = unsafe {
                        CGEventGetIntegerValueField(event, K_CG_SCROLL_WHEEL_EVENT_MOMENTUM_PHASE)
                    };
                    if momentum != 0 {
                        return;
                    }
                    let is_continuous = unsafe {
                        CGEventGetIntegerValueField(event, K_CG_SCROLL_WHEEL_EVENT_IS_CONTINUOUS)
                    } != 0;
                    let d1 = unsafe {
                        CGEventGetIntegerValueField(event, K_CG_SCROLL_WHEEL_EVENT_DELTA_AXIS1)
                    };
                    let d2 = unsafe {
                        CGEventGetIntegerValueField(event, K_CG_SCROLL_WHEEL_EVENT_DELTA_AXIS2)
                    };
                    let p1 = unsafe {
                        CGEventGetIntegerValueField(
                            event,
                            K_CG_SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS1,
                        )
                    };
                    let p2 = unsafe {
                        CGEventGetIntegerValueField(
                            event,
                            K_CG_SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS2,
                        )
                    };
                    if d1 == 0 && d2 == 0 && p1 == 0 && p2 == 0 {
                        return;
                    }
                    let cancelled = TRACKER.lock().ok().is_some_and(|mut t| {
                        if is_continuous && (p1 != 0 || p2 != 0) {
                            t.on_wheel_continuous_xy(p1, p2)
                        } else if d1 != 0 || d2 != 0 {
                            t.on_wheel_discrete_xy(d1, d2)
                        } else {
                            false
                        }
                    });
                    if cancelled {
                        HOLD_GEN.fetch_add(1, Ordering::AcqRel);
                    }
                }
                K_CG_EVENT_OTHER_MOUSE_DRAGGED => {
                    let pt = unsafe { CGEventGetLocation(event) };
                    let cancelled = TRACKER
                        .lock()
                        .ok()
                        .is_some_and(|mut t| t.on_move(pt.x.round() as i32, pt.y.round() as i32));
                    if cancelled {
                        HOLD_GEN.fetch_add(1, Ordering::AcqRel);
                    }
                }
                _ => {}
            }
        }));
        event
    }

    pub struct ToolsTriggerMonitor {
        run_loop: Arc<Mutex<usize>>,
        stop: Arc<(Mutex<bool>, Condvar)>,
        handle: Option<JoinHandle<()>>,
    }

    impl ToolsTriggerMonitor {
        pub fn start<F: Fn() + Send + 'static>(on_trigger: F) -> anyhow::Result<Self> {
            let run_loop = Arc::new(Mutex::new(0usize));
            let rl_bg = Arc::clone(&run_loop);
            let stop = Arc::new((Mutex::new(false), Condvar::new()));
            let stop_bg = Arc::clone(&stop);
            let cb_wrap: TriggerCb = Arc::new(Mutex::new(Box::new(on_trigger)));
            let handle = std::thread::Builder::new()
                .name("mioclip-tools-trig".into())
                .spawn(move || {
                    let mask: CGEventMask = (1u64 << K_CG_EVENT_OTHER_MOUSE_DOWN)
                        | (1u64 << K_CG_EVENT_OTHER_MOUSE_UP)
                        | (1u64 << K_CG_EVENT_OTHER_MOUSE_DRAGGED)
                        | (1u64 << K_CG_EVENT_LEFT_MOUSE_DOWN)
                        | (1u64 << K_CG_EVENT_RIGHT_MOUSE_DOWN)
                        | (1u64 << K_CG_EVENT_SCROLL_WHEEL)
                        | (1u64 << K_CG_EVENT_KEY_DOWN);
                    let mut logged = false;
                    let wait_retry = |stop_ref: &StopFlag| -> bool {
                        let (lock, cv) = &**stop_ref;
                        let Ok(guard) = lock.lock() else {
                            return true;
                        };
                        if *guard {
                            return true;
                        }
                        let (guard, _) = cv
                            .wait_timeout(guard, Duration::from_secs(1))
                            .unwrap_or_else(|e| e.into_inner());
                        *guard
                    };

                    loop {
                        if !crate::win::accessibility_trusted() {
                            if !logged {
                                tracing::warn!(
                                    "waiting for macOS Accessibility permission before starting middle-hold monitor"
                                );
                                logged = true;
                            }
                            if wait_retry(&stop_bg) {
                                return;
                            }
                            continue;
                        }
                        let tap = unsafe {
                            CGEventTapCreate(
                                K_CG_SESSION_EVENT_TAP,
                                K_CG_HEAD_INSERT_EVENT_TAP,
                                K_CG_EVENT_TAP_OPTION_LISTEN_ONLY,
                                mask,
                                Some(tap_callback),
                                ptr::null_mut(),
                            )
                        };
                        let Some(_tap_guard) = CfGuard::new(tap) else {
                            if !logged {
                                tracing::warn!(
                                    "CGEventTapCreate returned null for middle-hold monitor; retrying"
                                );
                                logged = true;
                            }
                            if wait_retry(&stop_bg) {
                                return;
                            }
                            continue;
                        };
                        let source = unsafe { CFMachPortCreateRunLoopSource(ptr::null(), tap, 0) };
                        let Some(_source_guard) = CfGuard::new(source) else {
                            if wait_retry(&stop_bg) {
                                return;
                            }
                            continue;
                        };
                        {
                            let (lock, _) = &*stop_bg;
                            if lock.lock().map(|g| *g).unwrap_or(true) {
                                return;
                            }
                        }
                        if logged {
                            tracing::info!(
                                "macOS Accessibility permission granted; middle-hold monitor started automatically"
                            );
                        }
                        if let Ok(mut g) = CALLBACK.lock() {
                            *g = Some(Arc::clone(&cb_wrap));
                        }
                        if let Ok(mut g) = STOP_FLAG.lock() {
                            *g = Some(Arc::clone(&stop_bg));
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
                        if let Ok(mut g) = rl_bg.lock() {
                            *g = rl as usize;
                        }
                        unsafe {
                            CFRunLoopRun();
                        }
                        TAP_PTR.store(0, Ordering::Release);
                        cancel_hold();
                        if let Ok(mut g) = CALLBACK.lock() {
                            *g = None;
                        }
                        if let Ok(mut g) = STOP_FLAG.lock() {
                            *g = None;
                        }
                        break;
                    }
                })?;

            Ok(Self {
                run_loop,
                stop,
                handle: Some(handle),
            })
        }
    }

    impl Drop for ToolsTriggerMonitor {
        fn drop(&mut self) {
            cancel_hold();
            let (lock, cv) = &*self.stop;
            if let Ok(mut stopped) = lock.lock() {
                *stopped = true;
                cv.notify_all();
            }
            let addr = self.run_loop.lock().map(|g| *g).unwrap_or(0);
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
            let release_addr = self
                .run_loop
                .lock()
                .map(|mut g| std::mem::replace(&mut *g, 0))
                .unwrap_or(0);
            if release_addr != 0 {
                unsafe {
                    CFRelease(release_addr as CFTypeRef);
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use x11rb::connection::Connection;
    use x11rb::protocol::record::{self, ConnectionExt as _};
    use x11rb::protocol::xproto::{
        BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ButtonPressEvent, ButtonReleaseEvent,
        MOTION_NOTIFY_EVENT, MotionNotifyEvent,
    };
    use x11rb::rust_connection::RustConnection;
    use x11rb::x11_utils::TryParse;

    use super::{MIDDLE_HOLD_MS, MiddleHoldTracker, middle_hold_drift_dip, scaled_drift_radius_px};

    pub fn is_gaming_or_fullscreen() -> bool {
        crate::win::is_foreground_fullscreen()
    }

    struct TimerState {
        tracker: MiddleHoldTracker,
        generation: u64,
        deadline: Option<Instant>,
        stopped: bool,
    }

    struct StopContext {
        ctx: record::Context,
        ctrl_conn: Mutex<RustConnection>,
    }

    pub struct ToolsTriggerMonitor {
        timer_state: Arc<(Mutex<TimerState>, Condvar)>,
        stop: Option<StopContext>,
        hook_handle: Option<JoinHandle<()>>,
        timer_handle: Option<JoinHandle<()>>,
    }

    impl ToolsTriggerMonitor {
        pub fn start<F: Fn() + Send + 'static>(on_trigger: F) -> anyhow::Result<Self> {
            let timer_state = Arc::new((
                Mutex::new(TimerState {
                    tracker: MiddleHoldTracker::new(),
                    generation: 0,
                    deadline: None,
                    stopped: false,
                }),
                Condvar::new(),
            ));

            let ts_timer = Arc::clone(&timer_state);
            let timer_handle = std::thread::Builder::new()
                .name("mioclip-tools-timer".into())
                .stack_size(128 * 1024)
                .spawn(move || {
                    let (lock, cv) = &*ts_timer;
                    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if st.stopped {
                            break;
                        }
                        let Some(deadline) = st.deadline else {
                            st = cv.wait(st).unwrap_or_else(|e| e.into_inner());
                            continue;
                        };
                        let now = Instant::now();
                        if now < deadline {
                            let (next, _) = cv
                                .wait_timeout(st, deadline - now)
                                .unwrap_or_else(|e| e.into_inner());
                            st = next;
                            continue;
                        }
                        let _gen = st.generation;
                        st.deadline = None;
                        let cur = crate::win::cursor_pos();
                        let should_fire = st.tracker.on_timer(cur.x, cur.y);
                        drop(st);
                        if should_fire && !is_gaming_or_fullscreen() {
                            on_trigger();
                        }
                        st = lock.lock().unwrap_or_else(|e| e.into_inner());
                    }
                })?;

            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let ts_hook = Arc::clone(&timer_state);
            let hook_handle = std::thread::Builder::new()
                .name("mioclip-tools-xrecord".into())
                .stack_size(256 * 1024)
                .spawn(move || xrecord_thread(ts_hook, ready_tx))?;

            let stop = match ready_rx.recv() {
                Ok(Some(stop)) => Some(stop),
                _ => {
                    let _ = hook_handle.join();
                    let (lock, cv) = &*timer_state;
                    if let Ok(mut st) = lock.lock() {
                        st.stopped = true;
                        cv.notify_all();
                    }
                    let _ = timer_handle.join();
                    return Ok(Self {
                        timer_state,
                        stop: None,
                        hook_handle: None,
                        timer_handle: None,
                    });
                }
            };

            Ok(Self {
                timer_state,
                stop,
                hook_handle: Some(hook_handle),
                timer_handle: Some(timer_handle),
            })
        }
    }

    impl Drop for ToolsTriggerMonitor {
        fn drop(&mut self) {
            let (lock, cv) = &*self.timer_state;
            if let Ok(mut st) = lock.lock() {
                st.stopped = true;
                st.deadline = None;
                cv.notify_all();
            }
            if let Some(stop) = self.stop.take()
                && let Ok(conn) = stop.ctrl_conn.lock()
            {
                let _ = conn.record_disable_context(stop.ctx);
                let _ = conn.record_free_context(stop.ctx);
                let _ = conn.flush();
            }
            if let Some(h) = self.hook_handle.take() {
                let _ = h.join();
            }
            if let Some(h) = self.timer_handle.take() {
                let _ = h.join();
            }
        }
    }

    fn xrecord_thread(
        timer_state: Arc<(Mutex<TimerState>, Condvar)>,
        ready: std::sync::mpsc::Sender<Option<StopContext>>,
    ) {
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
                first: BUTTON_PRESS_EVENT,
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
        let mut stop = Some(StopContext {
            ctx,
            ctrl_conn: Mutex::new(ctrl_conn),
        });
        let Ok(iter) = data_conn.record_enable_context(ctx) else {
            let _ = ready.send(None);
            return;
        };

        let (lock, cv) = &*timer_state;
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
            if reply.category != 0 {
                continue;
            }
            let now = Instant::now();
            for chunk in reply.data.as_chunks::<32>().0 {
                match chunk[0] & 0x7F {
                    BUTTON_PRESS_EVENT => {
                        let Ok((bp, _)) = ButtonPressEvent::try_parse(chunk) else {
                            continue;
                        };
                        match bp.detail {
                            2 => {
                                let x = i32::from(bp.root_x);
                                let y = i32::from(bp.root_y);
                                let scale = crate::win::monitor_scale((x, y), 0);
                                let drift_px =
                                    scaled_drift_radius_px(middle_hold_drift_dip(), scale);
                                if let Ok(mut st) = lock.lock() {
                                    st.tracker.on_down_at(x, y, drift_px, now);
                                    st.generation = st.generation.wrapping_add(1);
                                    st.deadline = Some(
                                        now + Duration::from_millis(u64::from(MIDDLE_HOLD_MS)),
                                    );
                                    cv.notify_all();
                                }
                            }
                            4..=7 => {
                                let (dy, dx) = match bp.detail {
                                    4 => (1, 0),
                                    5 => (-1, 0),
                                    6 => (0, -1),
                                    _ => (0, 1),
                                };
                                if let Ok(mut st) = lock.lock()
                                    && st.tracker.on_wheel_discrete_xy(dy, dx)
                                {
                                    st.deadline = None;
                                    cv.notify_all();
                                }
                            }
                            _ => {
                                if let Ok(mut st) = lock.lock()
                                    && st.tracker.is_active()
                                {
                                    st.tracker.on_cancel();
                                    st.deadline = None;
                                    cv.notify_all();
                                }
                            }
                        }
                    }
                    BUTTON_RELEASE_EVENT => {
                        let Ok((br, _)) = ButtonReleaseEvent::try_parse(chunk) else {
                            continue;
                        };
                        if br.detail == 2
                            && let Ok(mut st) = lock.lock()
                            && st.tracker.is_active()
                        {
                            st.tracker.on_cancel();
                            st.deadline = None;
                            cv.notify_all();
                        }
                    }
                    MOTION_NOTIFY_EVENT => {
                        let Ok((mn, _)) = MotionNotifyEvent::try_parse(chunk) else {
                            continue;
                        };
                        let x = i32::from(mn.root_x);
                        let y = i32::from(mn.root_y);
                        if let Ok(mut st) = lock.lock()
                            && st.tracker.is_active()
                            && st.tracker.on_move(x, y)
                        {
                            st.deadline = None;
                            cv.notify_all();
                        }
                    }
                    _ => {}
                }
            }
        }
        if stop.is_some() {
            let _ = ready.send(None);
        }
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod platform {
    pub fn is_gaming_or_fullscreen() -> bool {
        false
    }

    pub struct ToolsTriggerMonitor;

    impl ToolsTriggerMonitor {
        pub fn start<F: Fn() + Send + 'static>(_on_trigger: F) -> anyhow::Result<Self> {
            Ok(Self)
        }
    }
}

pub use platform::{ToolsTriggerMonitor, is_gaming_or_fullscreen};

/// Parses `ioreg -r -c IOHIDDevice -d 1` output and returns `true` when an external
/// non-trackpad pointing device (e.g. USB/Bluetooth mouse) is attached.
#[allow(dead_code)]
pub(crate) fn parse_macos_ioreg_has_external_mouse(output: &str) -> bool {
    for block in output.split("+-o ").skip(1) {
        let mut usage_page_is_desktop = false;
        let mut usage_is_mouse = false;
        let mut built_in = false;
        let mut product_lower = String::new();
        for line in block.lines() {
            let t = line.trim();
            if t.starts_with("\"PrimaryUsagePage\" = ") {
                usage_page_is_desktop = t.ends_with("= 1");
            } else if t.starts_with("\"PrimaryUsage\" = ") {
                usage_is_mouse = t.ends_with("= 2");
            } else if t.starts_with("\"Built-In\" = ") {
                built_in = t.ends_with("= Yes");
            } else if let Some(rest) = t.strip_prefix("\"Product\" = ") {
                product_lower = rest.trim_matches('"').to_ascii_lowercase();
            }
        }
        if usage_page_is_desktop
            && usage_is_mouse
            && !built_in
            && !product_lower.contains("trackpad")
            && !product_lower.contains("magic mouse")
        {
            return true;
        }
    }
    false
}

/// Best-effort detection of whether a mouse with a middle button (>= 3 buttons) is attached.
/// Used by the onboarding wizard to highlight touchpad-friendly controls when no mouse is found.
pub fn has_middle_button_mouse() -> bool {
    #[cfg(windows)]
    {
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows::Win32::UI::WindowsAndMessaging::SM_CMOUSEBUTTONS,
            ) >= 3
        }
    }
    #[cfg(target_os = "macos")]
    {
        let Ok(out) = std::process::Command::new("ioreg")
            .args(["-r", "-c", "IOHIDDevice", "-d", "1"])
            .output()
        else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        parse_macos_ioreg_has_external_mouse(&String::from_utf8_lossy(&out.stdout))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_hold_tracker_enforces_drift_and_cancel() {
        let mut t = MiddleHoldTracker::default();
        assert!(!t.on_timer(0, 0));

        // Euclidean circular boundary at default 10 DIP:
        // (6, 8) -> 36 + 64 = 100 <= 100 stays active; (10, 0) triggers once and resets.
        let t0 = Instant::now();
        t.on_down_at(100, 200, MIDDLE_HOLD_MAX_DRIFT_DIP, t0);
        assert!(!t.on_move(106, 208));
        assert!(t.is_active());
        assert!(t.on_timer(110, 200));
        assert!(!t.is_active());
        assert!(!t.on_timer(110, 200));

        // Diagonal (8, 8) -> 64 + 64 = 128 > 100 cancels immediately despite dx <= 10 && dy <= 10.
        t.on_down_at(100, 200, MIDDLE_HOLD_MAX_DRIFT_DIP, t0);
        assert!(t.on_move(108, 208));
        assert!(!t.is_active());
        assert!(!t.on_timer(100, 200));

        // DPI scaling helper matches physical feel across Windows 100%/150%/200% and invalid inputs.
        assert_eq!(scaled_drift_radius_px(10, 1.0), 10);
        assert_eq!(scaled_drift_radius_px(10, 1.5), 15);
        assert_eq!(scaled_drift_radius_px(10, 2.0), 20);
        assert_eq!(scaled_drift_radius_px(10, 0.0), 10);
        assert_eq!(scaled_drift_radius_px(10, f64::NAN), 10);

        // 200% Windows scaled radius (20px) tolerates 18px drift and cancels at 21px.
        let r200 = scaled_drift_radius_px(MIDDLE_HOLD_MAX_DRIFT_DIP, 2.0);
        t.on_down_at(100, 200, r200, t0);
        assert!(!t.on_move(118, 200));
        assert!(t.on_move(121, 200));
        assert!(!t.is_active());

        // Discrete wheel tolerance: up to MIDDLE_HOLD_MAX_WHEEL_NOTCHES (3) are tolerated
        // regardless of elapsed time, and the 4th notch cancels.
        t.on_down_at(50, 50, MIDDLE_HOLD_MAX_DRIFT_DIP, t0);
        assert!(!t.on_wheel_discrete(0));
        assert!(!t.on_wheel_discrete(1));
        assert!(!t.on_wheel_discrete(1));
        assert!(!t.on_wheel_discrete(1));
        assert!(t.is_active());
        assert!(t.on_wheel_discrete(1));
        assert!(!t.is_active());

        // Continuous scroll tolerance: ignores 0-delta phase events, allows cumulative
        // points up to MIDDLE_HOLD_MAX_WHEEL_POINTS (60), and cancels once exceeded.
        t.on_down_at(50, 50, MIDDLE_HOLD_MAX_DRIFT_DIP, t0);
        assert!(!t.on_wheel_continuous(0));
        assert!(!t.on_wheel_continuous(25));
        assert!(!t.on_wheel_continuous(35));
        assert!(t.is_active());
        assert!(t.on_wheel_continuous(1));
        assert!(!t.is_active());

        // Windows high-resolution wheel raw deltas: 12 micro-events of 30 (= 360, 3 notches)
        // stay active, and the next unit cancels.
        t.on_down_at(50, 50, MIDDLE_HOLD_MAX_DRIFT_DIP, t0);
        assert!(!t.on_wheel_raw_delta(0));
        for _ in 0..12 {
            assert!(!t.on_wheel_raw_delta(30));
        }
        assert!(t.is_active());
        assert!(t.on_wheel_raw_delta(1));
        assert!(!t.is_active());

        // Alternating signed raw jitter (+30, -30, ...) stays active up to 960 travel
        // (8 notches) with net displacement 0, then cancels once travel exceeds 960.
        t.on_down_at(50, 50, MIDDLE_HOLD_MAX_DRIFT_DIP, t0);
        for _ in 0..16 {
            assert!(!t.on_wheel_raw_delta(30));
            assert!(!t.on_wheel_raw_delta(-30));
        }
        assert!(t.is_active());
        assert!(t.on_wheel_raw_delta(1));
        assert!(!t.is_active());

        // Alternating signed continuous jitter (+30, -30, ...) stays active up to 180pt
        // travel with net displacement 0, then cancels once travel exceeds 180pt.
        t.on_down_at(50, 50, MIDDLE_HOLD_MAX_DRIFT_DIP, t0);
        for _ in 0..3 {
            assert!(!t.on_wheel_continuous(30));
            assert!(!t.on_wheel_continuous(-30));
        }
        assert!(t.is_active());
        assert!(t.on_wheel_continuous(1));
        assert!(!t.is_active());

        // Independent per-axis net tracking: +300 Y and -300 X do not cancel each other
        // (travel 600 <= 960, |net_y|=300 <= 360, |net_x|=300 <= 360); +61 Y cancels.
        t.on_down_at(50, 50, MIDDLE_HOLD_MAX_DRIFT_DIP, t0);
        assert!(!t.on_wheel_raw_delta_xy(300, 0));
        assert!(!t.on_wheel_raw_delta_xy(0, -300));
        assert!(t.is_active());
        assert!(t.on_wheel_raw_delta_xy(61, 0));
        assert!(!t.is_active());

        // Explicit cancel -> timer does not fire.
        t.on_down(50, 50);
        t.on_cancel();
        assert!(!t.on_timer(50, 50));

        // Runtime drift radius setter clamps safely.
        set_middle_hold_drift_dip(0);
        assert_eq!(middle_hold_drift_dip(), 1);
        set_middle_hold_drift_dip(16);
        assert_eq!(middle_hold_drift_dip(), 16);
        set_middle_hold_drift_dip(999);
        assert_eq!(middle_hold_drift_dip(), 64);
        set_middle_hold_drift_dip(MIDDLE_HOLD_MAX_DRIFT_DIP);
        assert_eq!(middle_hold_drift_dip(), MIDDLE_HOLD_MAX_DRIFT_DIP);
    }

    #[test]
    fn macos_ioreg_mouse_detection_distinguishes_trackpad_and_external_mouse() {
        assert!(!parse_macos_ioreg_has_external_mouse(""));

        let trackpad_only = r#"
+-o AppleInternalKeyboard@0 <class IOHIDDevice>
  {
    "Product" = "Apple Internal Keyboard / Trackpad"
    "Built-In" = Yes
    "PrimaryUsagePage" = 1
    "PrimaryUsage" = 2
  }
"#;
        assert!(!parse_macos_ioreg_has_external_mouse(trackpad_only));

        let magic_mouse = r#"
+-o MagicMouse@1 <class IOHIDDevice>
  {
    "Product" = "Apple Magic Mouse"
    "Built-In" = No
    "PrimaryUsagePage" = 1
    "PrimaryUsage" = 2
  }
"#;
        assert!(!parse_macos_ioreg_has_external_mouse(magic_mouse));

        let external_mouse = r#"
+-o USBReceiver@2 <class IOHIDDevice>
  {
    "Product" = "Logitech MX Master 3S"
    "Built-In" = No
    "PrimaryUsagePage" = 1
    "PrimaryUsage" = 2
  }
"#;
        assert!(parse_macos_ioreg_has_external_mouse(external_mouse));
    }

    #[cfg(windows)]
    #[test]
    fn windows_monitor_starts_restarts_and_drops_cleanly() {
        let m1 = ToolsTriggerMonitor::start(|| {}).expect("start 1");
        std::thread::sleep(std::time::Duration::from_millis(50));
        drop(m1);

        let m2 = ToolsTriggerMonitor::start(|| {}).expect("start 2");
        std::thread::sleep(std::time::Duration::from_millis(50));
        drop(m2);
    }

    #[cfg(windows)]
    #[test]
    fn windows_gaming_guard_runs_without_panic_and_reports_state() {
        use std::mem::size_of;
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        };
        use windows::Win32::UI::Shell::SHQueryUserNotificationState;
        use windows::Win32::UI::WindowsAndMessaging::{
            CURSOR_SHOWING, CURSORINFO, GWL_STYLE, GetClassNameW, GetClipCursor, GetCursorInfo,
            GetForegroundWindow, GetSystemMetrics, GetWindowLongW, GetWindowRect,
            SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
            WS_CAPTION,
        };

        let suppressed = is_gaming_or_fullscreen();

        let mut ci = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        let cursor_ok = unsafe { GetCursorInfo(&mut ci) }.is_ok();
        let cursor_showing = (ci.flags.0 & CURSOR_SHOWING.0) != 0;

        let mut clip = RECT::default();
        let clip_ok = unsafe { GetClipCursor(&mut clip) }.is_ok();
        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };

        let notif_state = unsafe { SHQueryUserNotificationState() }.ok();

        let fg = unsafe { GetForegroundWindow() };
        let mut cls = String::new();
        let mut win_rect = RECT::default();
        let mut mon_rect = RECT::default();
        let mut has_caption = false;
        let mut own_window = false;
        if !fg.is_invalid() {
            own_window = crate::win::is_current_process_window(fg);
            let mut buf = [0u16; 64];
            let len = unsafe { GetClassNameW(fg, &mut buf) };
            if len > 0 {
                cls = String::from_utf16_lossy(&buf[..len as usize]);
            }
            let _ = unsafe { GetWindowRect(fg, &mut win_rect) };
            let hmon = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
                mon_rect = mi.rcMonitor;
            }
            let style = unsafe { GetWindowLongW(fg, GWL_STYLE) } as u32;
            has_caption = (style & WS_CAPTION.0) != 0;
        }

        eprintln!(
            "is_gaming_or_fullscreen={suppressed} | cursor_ok={cursor_ok} showing={cursor_showing} | \
             clip_ok={clip_ok} clip=({},{},{},{}) virt=({vx},{vy},{vw}x{vh}) | notif={notif_state:?} | \
             fg_valid={} own={own_window} cls={cls:?} has_caption={has_caption} \
             win=({},{},{},{}) mon=({},{},{},{})",
            clip.left,
            clip.top,
            clip.right,
            clip.bottom,
            !fg.is_invalid(),
            win_rect.left,
            win_rect.top,
            win_rect.right,
            win_rect.bottom,
            mon_rect.left,
            mon_rect.top,
            mon_rect.right,
            mon_rect.bottom,
        );
    }
}
