//! Linux window, app, display, cursor, theme, and overlay positioning helpers (X11 + graceful fallback).

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::Instant;

use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask, PropMode,
    StackMode, Window,
};
use x11rb::wrapper::ConnectionExt as _;

use crate::linux::x11::{self, X11Client};
use crate::manifest::WindowInsets;
use crate::types::{Point, Rect};

/// Sentinel `hwnd` token identifying MioClip's own floating action bar overlay.
pub const OVERLAY_WINDOW_TOKEN: isize = -1;

static OVERLAY_XID: AtomicU32 = AtomicU32::new(0);
static SYNTHETIC_INPUT_DEPTH: AtomicUsize = AtomicUsize::new(0);

/// Lightweight Linux window handle wrapper storing the X11 window ID (or [`OVERLAY_WINDOW_TOKEN`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NativeWindow(pub isize);

impl NativeWindow {
    pub fn is_invalid(self) -> bool {
        self.0 == 0
    }
}

pub fn to_hwnd(raw: isize) -> NativeWindow {
    NativeWindow(raw)
}

/// Marks MioClip's own synthetic input injection in progress so XRecord ignores it.
pub fn set_synthetic_input(active: bool) {
    if active {
        SYNTHETIC_INPUT_DEPTH.fetch_add(1, Ordering::AcqRel);
    } else {
        let mut current = SYNTHETIC_INPUT_DEPTH.load(Ordering::Acquire);
        loop {
            let next = current.saturating_sub(1);
            match SYNTHETIC_INPUT_DEPTH.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
    }
}

pub(crate) fn is_synthetic_input() -> bool {
    SYNTHETIC_INPUT_DEPTH.load(Ordering::Acquire) > 0
}

pub fn foreground_window() -> Option<NativeWindow> {
    x11::with_client(|c| {
        let vals = c.get_property_u32(c.root, c.atoms._NET_ACTIVE_WINDOW)?;
        let xid = *vals.first()?;
        (xid != 0).then_some(NativeWindow(xid as isize))
    })
}

pub fn double_click_time_ms() -> u32 {
    400
}

pub fn selection_allowed() -> bool {
    true
}

pub fn tick_count() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u32
}

pub fn cursor_pos() -> Point {
    if crate::linux::is_wayland_session()
        && let Some(pt) = x11::hyprland_cursor_pos()
    {
        return pt;
    }
    x11::with_client(|c| {
        let reply = c.conn.query_pointer(c.root).ok()?.reply().ok()?;
        Some(Point::new(i32::from(reply.root_x), i32::from(reply.root_y)))
    })
    .unwrap_or_default()
}

fn window_pid_x11(c: &X11Client, win: Window) -> Option<u32> {
    if let Some(vals) = c.get_property_u32(win, c.atoms._NET_WM_PID)
        && let Some(&pid) = vals.first()
        && pid > 0
    {
        return Some(pid);
    }
    let spec = ClientIdSpec {
        client: win,
        mask: ClientIdMask::LOCAL_CLIENT_PID,
    };
    let reply = c.conn.res_query_client_ids(&[spec]).ok()?.reply().ok()?;
    for id_val in reply.ids {
        if let Some(&pid) = id_val.value.first()
            && pid > 0
        {
            return Some(pid);
        }
    }
    None
}

pub fn window_pid(hwnd: NativeWindow) -> Option<u32> {
    if hwnd.is_invalid() || hwnd.0 == OVERLAY_WINDOW_TOKEN {
        return Some(std::process::id());
    }
    let win = hwnd.0 as Window;
    x11::with_client(|c| window_pid_x11(c, win))
}

fn read_proc_name(pid: u32) -> Option<String> {
    let comm = format!("/proc/{pid}/comm");
    if let Ok(text) = fs::read_to_string(comm) {
        let name = text.trim();
        if !name.is_empty() {
            return Some(name.to_ascii_lowercase());
        }
    }
    let exe_link = format!("/proc/{pid}/exe");
    fs::read_link(exe_link).ok().and_then(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase())
    })
}

pub fn process_name(hwnd: NativeWindow) -> Option<String> {
    if let Some(pid) = window_pid(hwnd)
        && let Some(name) = read_proc_name(pid)
    {
        return Some(name);
    }
    window_class(hwnd)
}

fn window_title_x11(c: &X11Client, win: Window) -> String {
    if let Some(bytes) = c.get_property_bytes(win, c.atoms._NET_WM_NAME, 1024) {
        let title = String::from_utf8_lossy(&bytes).trim().to_string();
        if !title.is_empty() {
            return title;
        }
    }
    if let Some(bytes) = c.get_property_bytes(win, AtomEnum::WM_NAME.into(), 1024) {
        return String::from_utf8_lossy(&bytes).trim().to_string();
    }
    String::new()
}

pub fn window_title(hwnd: NativeWindow) -> String {
    if hwnd.is_invalid() || hwnd.0 == OVERLAY_WINDOW_TOKEN {
        return String::new();
    }
    let win = hwnd.0 as Window;
    x11::with_client(|c| Some(window_title_x11(c, win))).unwrap_or_default()
}

fn window_class_x11(c: &X11Client, win: Window) -> Option<String> {
    let raw = c.get_property_bytes(win, c.atoms.WM_CLASS, 256)?;
    let (instance, class) = x11::parse_wm_class(&raw);
    class.or(instance)
}

pub fn window_class(hwnd: NativeWindow) -> Option<String> {
    if hwnd.is_invalid() || hwnd.0 == OVERLAY_WINDOW_TOKEN {
        return None;
    }
    let win = hwnd.0 as Window;
    x11::with_client(|c| window_class_x11(c, win))
}

fn window_rect_x11(c: &X11Client, win: Window) -> Option<Rect> {
    let geom = c.conn.get_geometry(win).ok()?.reply().ok()?;
    let coords = c
        .conn
        .translate_coordinates(win, c.root, 0, 0)
        .ok()?
        .reply()
        .ok()?;
    let left = i32::from(coords.dst_x);
    let top = i32::from(coords.dst_y);
    let right = left + i32::from(geom.width);
    let bottom = top + i32::from(geom.height);
    Some(Rect {
        left,
        top,
        right,
        bottom,
    })
}

pub fn window_rect(hwnd: NativeWindow) -> Rect {
    if hwnd.is_invalid() || hwnd.0 == OVERLAY_WINDOW_TOKEN {
        return Rect::default();
    }
    let win = hwnd.0 as Window;
    x11::with_client(|c| window_rect_x11(c, win)).unwrap_or_default()
}

pub fn window_snapshot(
    hwnd: NativeWindow,
    known_process: Option<&str>,
) -> crate::manifest::WindowSnapshot {
    if hwnd.0 == OVERLAY_WINDOW_TOKEN {
        return crate::manifest::WindowSnapshot {
            process: known_process.unwrap_or_default().to_string(),
            ..Default::default()
        };
    }
    if hwnd.is_invalid() {
        if crate::linux::is_wayland_session()
            && let Some((process, class_name, title)) = x11::hyprland_active_window()
        {
            return crate::manifest::WindowSnapshot {
                process: known_process.map(ToString::to_string).unwrap_or(process),
                class_name,
                root_class_name: None,
                title,
            };
        }
        return crate::manifest::WindowSnapshot {
            process: known_process.unwrap_or_default().to_string(),
            ..Default::default()
        };
    }
    let process = known_process
        .map(ToString::to_string)
        .or_else(|| process_name(hwnd))
        .unwrap_or_default();
    let class_name = window_class(hwnd);
    let title = {
        let t = window_title(hwnd);
        (!t.is_empty()).then_some(t)
    };
    if process.is_empty()
        && crate::linux::is_wayland_session()
        && let Some((wl_proc, wl_class, wl_title)) = x11::hyprland_active_window()
    {
        return crate::manifest::WindowSnapshot {
            process: wl_proc,
            class_name: class_name.or(wl_class),
            root_class_name: None,
            title: title.or(wl_title),
        };
    }
    crate::manifest::WindowSnapshot {
        process,
        class_name,
        root_class_name: None,
        title,
    }
}

pub fn is_current_process_window(hwnd: NativeWindow) -> bool {
    if hwnd.0 == OVERLAY_WINDOW_TOKEN {
        return true;
    }
    if hwnd.is_invalid() {
        return false;
    }
    let overlay_xid = OVERLAY_XID.load(Ordering::Acquire);
    if overlay_xid != 0 && hwnd.0 == overlay_xid as isize {
        return true;
    }
    window_pid(hwnd) == Some(std::process::id())
}

pub fn is_current_process_overlay_window(hwnd: NativeWindow) -> bool {
    if hwnd.0 == OVERLAY_WINDOW_TOKEN {
        return true;
    }
    let overlay_xid = OVERLAY_XID.load(Ordering::Acquire);
    overlay_xid != 0 && hwnd.0 == overlay_xid as isize
}

pub fn is_desktop_or_panel_window(hwnd: NativeWindow) -> bool {
    if hwnd.is_invalid() || hwnd.0 == OVERLAY_WINDOW_TOKEN {
        return false;
    }
    let win = hwnd.0 as Window;
    x11::with_client(|c| {
        let types = c.get_property_u32(win, c.atoms._NET_WM_WINDOW_TYPE)?;
        Some(types.iter().any(|&t| {
            t == c.atoms._NET_WM_WINDOW_TYPE_DESKTOP || t == c.atoms._NET_WM_WINDOW_TYPE_DOCK
        }))
    })
    .unwrap_or(false)
}

pub fn is_point_inside_client_insets(
    hwnd: NativeWindow,
    point: Point,
    insets: WindowInsets,
) -> bool {
    let rect = window_rect(hwnd);
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return false;
    }
    let left = rect.left + insets.left;
    let top = rect.top + insets.top;
    let right = rect.right - insets.right;
    let bottom = rect.bottom - insets.bottom;
    point.x >= left && point.x < right && point.y >= top && point.y < bottom
}

pub fn is_browser_window(_hwnd: NativeWindow, process: &str) -> bool {
    let p = process.to_ascii_lowercase();
    p.contains("chrome")
        || p.contains("chromium")
        || p.contains("firefox")
        || p.contains("brave")
        || p.contains("edge")
        || p.contains("vivaldi")
        || p.contains("opera")
        || p.contains("zen")
}

pub fn active_browser_url_with(
    _hwnd: NativeWindow,
    _process: &str,
    _address_bar_ids: &[String],
    _is_adapter_browser: bool,
) -> Option<String> {
    None
}

pub fn wake_chromium_uia(_hwnd: NativeWindow) -> bool {
    false
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningApp {
    pub process_name: String,
    pub window_title: String,
}

pub fn enumerate_running_gui_apps(all: bool) -> Vec<RunningApp> {
    let mut apps = Vec::new();
    let mut seen = HashSet::new();

    if let Some(gui_apps) = x11::with_client(|c| {
        let windows = c.get_property_u32(c.root, c.atoms._NET_CLIENT_LIST)?;
        let mut out = Vec::new();
        for win in windows {
            if let Some(pid) = window_pid_x11(c, win)
                && let Some(name) = read_proc_name(pid)
            {
                let title = window_title_x11(c, win);
                out.push(RunningApp {
                    process_name: name,
                    window_title: title,
                });
            }
        }
        Some(out)
    }) {
        for app in gui_apps {
            if seen.insert(app.process_name.clone()) {
                apps.push(app);
            }
        }
    }

    if all && let Ok(entries) = fs::read_dir(Path::new("/proc")) {
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name_str) = file_name.to_str() else {
                continue;
            };
            if let Ok(pid) = name_str.parse::<u32>()
                && let Some(proc_name) = read_proc_name(pid)
                && seen.insert(proc_name.clone())
            {
                apps.push(RunningApp {
                    process_name: proc_name,
                    window_title: String::new(),
                });
            }
        }
    }

    apps.sort_by(|a, b| a.process_name.cmp(&b.process_name));
    apps
}

pub fn monitor_scale(_point_px: (i32, i32), _hwnd: isize) -> f64 {
    for key in ["GDK_SCALE", "QT_SCALE_FACTOR"] {
        if let Ok(raw) = std::env::var(key)
            && let Ok(val) = raw.trim().parse::<f64>()
            && val.is_finite()
            && val > 0.0
        {
            return val.clamp(1.0, 4.0);
        }
    }
    if let Some(dpi) = x11::with_client(|c| {
        let bytes = c.get_property_bytes(c.root, c.atoms.RESOURCE_MANAGER, 4096)?;
        let text = String::from_utf8_lossy(&bytes);
        x11::parse_xft_dpi(&text)
    }) {
        return (dpi / 96.0).clamp(1.0, 4.0);
    }
    1.0
}

pub fn monitor_work_area(point_px: (i32, i32), scale: f64) -> Option<[f32; 4]> {
    let scale = scale.max(1.0);
    x11::with_client(|c| {
        let screen = c.conn.setup().roots.get(c.screen_num)?;
        let (mut left, mut top, mut right, mut bottom) = (
            0i32,
            0i32,
            i32::from(screen.width_in_pixels),
            i32::from(screen.height_in_pixels),
        );

        // Try RandR CRTC matching `point_px` for multi-monitor setups.
        if let Ok(res_cookie) = c.conn.randr_get_screen_resources_current(c.root)
            && let Ok(res) = res_cookie.reply()
        {
            for &crtc in &res.crtcs {
                if let Ok(info_cookie) = c.conn.randr_get_crtc_info(crtc, res.config_timestamp)
                    && let Ok(info) = info_cookie.reply()
                    && info.width > 0
                    && info.height > 0
                {
                    let cx = i32::from(info.x);
                    let cy = i32::from(info.y);
                    let cw = i32::from(info.width);
                    let ch = i32::from(info.height);
                    if point_px.0 >= cx
                        && point_px.0 < cx + cw
                        && point_px.1 >= cy
                        && point_px.1 < cy + ch
                    {
                        left = cx;
                        top = cy;
                        right = cx + cw;
                        bottom = cy + ch;
                        break;
                    }
                }
            }
        }

        // Intersect with _NET_WORKAREA when published by the window manager.
        if let Some(wa) = c.get_property_u32(c.root, c.atoms._NET_WORKAREA)
            && wa.len() >= 4
        {
            let wl = wa[0] as i32;
            let wt = wa[1] as i32;
            let wr = wl + wa[2] as i32;
            let wb = wt + wa[3] as i32;
            let il = left.max(wl);
            let it = top.max(wt);
            let ir = right.min(wr);
            let ib = bottom.min(wb);
            if ir > il && ib > it {
                left = il;
                top = it;
                right = ir;
                bottom = ib;
            }
        }

        Some([
            (f64::from(left) / scale) as f32,
            (f64::from(top) / scale) as f32,
            (f64::from(right) / scale) as f32,
            (f64::from(bottom) / scale) as f32,
        ])
    })
}

pub fn trim_working_set() {}

pub fn is_cursor_ibeam(cursor: isize) -> bool {
    cursor == 1
}

pub fn sample_cursor_is_ibeam() -> bool {
    x11::with_client(|c| {
        let reply = c
            .conn
            .xfixes_get_cursor_image_and_name()
            .ok()?
            .reply()
            .ok()?;
        let name = String::from_utf8_lossy(&reply.name);
        Some(x11::is_ibeam_cursor_name(&name))
    })
    .unwrap_or(false)
}

/// Top-to-bottom X11 window hit test using `_NET_CLIENT_LIST_STACKING`.
/// Returns `(OVERLAY_WINDOW_TOKEN, true)` when hitting MioClip's own overlay window.
pub fn hit_test_window(point: Point) -> (isize, bool) {
    let self_pid = std::process::id();
    let registered_overlay = OVERLAY_XID.load(Ordering::Acquire);
    x11::with_client(|c| {
        let stacking = c.get_property_u32(c.root, c.atoms._NET_CLIENT_LIST_STACKING)?;
        for &win in stacking.iter().rev() {
            let Ok(attr_cookie) = c.conn.get_window_attributes(win) else {
                continue;
            };
            let Ok(attr) = attr_cookie.reply() else {
                continue;
            };
            if attr.map_state != x11rb::protocol::xproto::MapState::VIEWABLE {
                continue;
            }
            let Some(r) = window_rect_x11(c, win) else {
                continue;
            };
            if point.x >= r.left && point.x < r.right && point.y >= r.top && point.y < r.bottom {
                if (registered_overlay != 0 && win == registered_overlay)
                    || (window_pid_x11(c, win) == Some(self_pid)
                        && window_title_x11(c, win) == "MioClip Actions")
                {
                    return Some((OVERLAY_WINDOW_TOKEN, true));
                }
                return Some((win as isize, false));
            }
        }
        None
    })
    .unwrap_or((0, false))
}

fn find_own_window_by_title(c: &X11Client, title: &str) -> Option<Window> {
    let self_pid = std::process::id();
    // Check _NET_CLIENT_LIST first, then direct root children (override-redirect / fresh windows).
    if let Some(list) = c.get_property_u32(c.root, c.atoms._NET_CLIENT_LIST) {
        for win in list {
            if window_pid_x11(c, win) == Some(self_pid) && window_title_x11(c, win) == title {
                return Some(win);
            }
        }
    }
    let tree = c.conn.query_tree(c.root).ok()?.reply().ok()?;
    tree.children
        .into_iter()
        .rev()
        .find(|&win| window_pid_x11(c, win) == Some(self_pid) && window_title_x11(c, win) == title)
}

/// Positions and raises MioClip's GTK 4 overlay window on X11 with no-focus hints.
/// Returns the overlay XID when located and configured.
pub fn position_overlay_window(
    title: &str,
    x_dip: f32,
    y_dip: f32,
    _w_dip: f32,
    _h_dip: f32,
    scale: f64,
) -> Option<isize> {
    let scale = scale.max(1.0);
    let x_px = (f64::from(x_dip) * scale).round() as i32;
    let y_px = (f64::from(y_dip) * scale).round() as i32;

    x11::with_client(|c| {
        let win = find_own_window_by_title(c, title)?;
        OVERLAY_XID.store(win, Ordering::Release);

        // ICCCM WM_HINTS: set InputHint (bit 0) with input = 0 so WM never steals focus.
        let wm_hints: [u32; 9] = [1, 0, 0, 0, 0, 0, 0, 0, 0];
        let _ = c.conn.change_property32(
            PropMode::REPLACE,
            win,
            c.atoms.WM_HINTS,
            c.atoms.WM_HINTS,
            &wm_hints,
        );

        // Set EWMH state hints directly and notify root WM via ClientMessage.
        let states = [
            c.atoms._NET_WM_STATE_ABOVE,
            c.atoms._NET_WM_STATE_SKIP_TASKBAR,
            c.atoms._NET_WM_STATE_SKIP_PAGER,
            c.atoms._NET_WM_STATE_STICKY,
        ];
        let _ = c.conn.change_property32(
            PropMode::REPLACE,
            win,
            c.atoms._NET_WM_STATE,
            AtomEnum::ATOM,
            &states,
        );
        for chunk in states.chunks(2) {
            let s1 = chunk[0];
            let s2 = chunk.get(1).copied().unwrap_or(0);
            let ev = ClientMessageEvent::new(32, win, c.atoms._NET_WM_STATE, [1, s1, s2, 1, 0]);
            let _ = c.conn.send_event(
                false,
                c.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                ev,
            );
        }

        let aux = ConfigureWindowAux::new()
            .x(x_px)
            .y(y_px)
            .stack_mode(StackMode::ABOVE);
        let _ = c.conn.configure_window(win, &aux);
        let _ = c.conn.flush();
        Some(win as isize)
    })
}

pub(crate) fn system_is_dark() -> bool {
    if let Ok(theme) = std::env::var("GTK_THEME")
        && theme.to_ascii_lowercase().contains(":dark")
    {
        return true;
    }
    if let Some(home) = std::env::var_os("HOME") {
        let kde = Path::new(&home).join(".config").join("kdeglobals");
        if let Ok(contents) = fs::read_to_string(kde) {
            for line in contents.lines() {
                if let Some((k, v)) = line.split_once('=')
                    && k.trim().eq_ignore_ascii_case("ColorScheme")
                {
                    return v.to_ascii_lowercase().contains("dark");
                }
            }
        }
    }
    if let Ok(output) = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
        && output.status.success()
    {
        let stdout = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
        if stdout.contains("prefer-dark") {
            return true;
        }
        if stdout.contains("prefer-light") || stdout.contains("default") {
            return false;
        }
    }
    true
}
