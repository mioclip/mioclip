//! macOS window, app, display, cursor, and accessibility metadata helpers.

use std::collections::HashSet;
use std::ffi::c_double;
use std::ptr;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use objc2::msg_send;
use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyClass, AnyObject};

use crate::macos::ffi::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AXUIElementCreateApplication,
    AXUIElementSetAttributeValue, CFArrayGetCount, CFArrayGetTypeID, CFArrayGetValueAtIndex,
    CFDictionaryCreate, CFDictionaryGetValue, CFGetTypeID, CFRetain, CFTypeRef, CGEventCreate,
    CGEventGetLocation, CGPoint, CGWindowListCopyWindowInfo, CfGuard, K_AX_ERROR_SUCCESS,
    K_CG_NULL_WINDOW_ID, K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS,
    K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY, ax_copy_attr, ax_copy_bool, ax_copy_i32, ax_copy_rect,
    ax_copy_string, cf_dict_f64, cf_dict_i32, cf_string, kAXTrustedCheckOptionPrompt,
    kCFBooleanTrue, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks, ns_string,
    ns_to_string,
};
use crate::types::{Point, Rect};

/// Sentinel `hwnd` token identifying MioClip's own floating action bar overlay.
pub const OVERLAY_WINDOW_TOKEN: isize = -1;

/// Lightweight macOS window handle wrapper storing the owning PID (or [`OVERLAY_WINDOW_TOKEN`]).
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

pub fn accessibility_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

pub fn request_accessibility_permission() -> bool {
    unsafe {
        let key: CFTypeRef = kAXTrustedCheckOptionPrompt.cast();
        let val: CFTypeRef = kCFBooleanTrue.cast();
        let dict = CFDictionaryCreate(
            ptr::null(),
            &key,
            &val,
            1,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        let Some(_guard) = CfGuard::new(dict) else {
            return AXIsProcessTrusted();
        };
        AXIsProcessTrustedWithOptions(dict)
    }
}

fn frontmost_pid() -> i32 {
    autoreleasepool(|_| {
        // Non-blocking run-loop pass so NSWorkspace refreshes activation notifications
        // on background threads (matches selection-hook/src/mac/lib/utils.mm).
        if let (Some(rl_cls), Some(date_cls)) =
            (AnyClass::get(c"NSRunLoop"), AnyClass::get(c"NSDate"))
        {
            let rl: *mut AnyObject = unsafe { msg_send![rl_cls, currentRunLoop] };
            let past: *mut AnyObject = unsafe { msg_send![date_cls, distantPast] };
            let mode = ns_string("kCFRunLoopDefaultMode");
            if !rl.is_null() && !past.is_null() && !mode.is_null() {
                let _: objc2::runtime::Bool =
                    unsafe { msg_send![rl, runMode: mode, beforeDate: past] };
            }
        }
        let Some(ws_cls) = AnyClass::get(c"NSWorkspace") else {
            return 0;
        };
        let ws: *mut AnyObject = unsafe { msg_send![ws_cls, sharedWorkspace] };
        if ws.is_null() {
            return 0;
        }
        let app: *mut AnyObject = unsafe { msg_send![ws, frontmostApplication] };
        if app.is_null() {
            return 0;
        }
        let pid: i32 = unsafe { msg_send![app, processIdentifier] };
        pid.max(0)
    })
}

fn running_app_for_pid(pid: i32) -> *mut AnyObject {
    if pid <= 0 {
        return ptr::null_mut();
    }
    let Some(cls) = AnyClass::get(c"NSRunningApplication") else {
        return ptr::null_mut();
    };
    unsafe { msg_send![cls, runningApplicationWithProcessIdentifier: pid] }
}

fn app_display_or_exec_name(app: *mut AnyObject) -> Option<String> {
    if app.is_null() {
        return None;
    }
    let exec_url: *mut AnyObject = unsafe { msg_send![app, executableURL] };
    if !exec_url.is_null() {
        let last: *mut AnyObject = unsafe { msg_send![exec_url, lastPathComponent] };
        if let Some(name) = ns_to_string(last).filter(|s| !s.is_empty()) {
            return Some(name.to_ascii_lowercase());
        }
    }
    let localized: *mut AnyObject = unsafe { msg_send![app, localizedName] };
    if let Some(name) = ns_to_string(localized).filter(|s| !s.is_empty()) {
        return Some(name.to_ascii_lowercase());
    }
    let bid: *mut AnyObject = unsafe { msg_send![app, bundleIdentifier] };
    ns_to_string(bid)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
}

pub fn foreground_window() -> Option<NativeWindow> {
    let pid = frontmost_pid();
    (pid > 0).then_some(NativeWindow(pid as isize))
}

pub fn double_click_time_ms() -> u32 {
    autoreleasepool(|_| {
        let Some(cls) = AnyClass::get(c"NSEvent") else {
            return 500;
        };
        let secs: c_double = unsafe { msg_send![cls, doubleClickInterval] };
        if !secs.is_finite() || secs <= 0.0 {
            return 500;
        }
        ((secs * 1000.0).round() as u32).clamp(150, 1000)
    })
}

pub fn selection_allowed() -> bool {
    accessibility_trusted()
}

pub fn tick_count() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u32
}

pub fn cursor_pos() -> Point {
    let ev = unsafe { CGEventCreate(ptr::null()) };
    if ev.is_null() {
        return Point::default();
    }
    let pt = unsafe { CGEventGetLocation(ev) };
    drop(CfGuard(ev));
    Point::new(pt.x.round() as i32, pt.y.round() as i32)
}

pub fn process_name(hwnd: NativeWindow) -> Option<String> {
    let pid = hwnd.0 as i32;
    if pid <= 0 {
        return None;
    }
    autoreleasepool(|_| app_display_or_exec_name(running_app_for_pid(pid)))
}

pub fn bundle_id(pid: i32) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    autoreleasepool(|_| {
        let app = running_app_for_pid(pid);
        if app.is_null() {
            return None;
        }
        let bid: *mut AnyObject = unsafe { msg_send![app, bundleIdentifier] };
        ns_to_string(bid)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
    })
}

fn ax_focused_window(pid: i32) -> Option<CfGuard> {
    if pid <= 0 {
        return None;
    }
    let app_el = CfGuard::new(unsafe { AXUIElementCreateApplication(pid) })?;
    ax_copy_attr(app_el.as_ptr().cast_mut(), "AXFocusedWindow")
}

pub fn window_title(hwnd: NativeWindow) -> String {
    let pid = hwnd.0 as i32;
    if pid <= 0 || !accessibility_trusted() {
        return String::new();
    }
    let Some(win_el) = ax_focused_window(pid) else {
        return String::new();
    };
    ax_copy_string(win_el.as_ptr().cast_mut(), "AXTitle")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn focused_window_rect(pid: i32) -> Rect {
    if pid <= 0 || !accessibility_trusted() {
        return Rect::default();
    }
    let Some(win_el) = ax_focused_window(pid) else {
        return Rect::default();
    };
    let Some(r) = ax_copy_rect(win_el.as_ptr().cast_mut()) else {
        return Rect::default();
    };
    Rect {
        left: r.origin.x.round() as i32,
        top: r.origin.y.round() as i32,
        right: (r.origin.x + r.size.width).round() as i32,
        bottom: (r.origin.y + r.size.height).round() as i32,
    }
}

pub fn window_snapshot(
    hwnd: NativeWindow,
    known_process: Option<&str>,
) -> crate::manifest::WindowSnapshot {
    if hwnd.is_invalid() || hwnd.0 == OVERLAY_WINDOW_TOKEN {
        return crate::manifest::WindowSnapshot {
            process: known_process.unwrap_or_default().to_string(),
            ..Default::default()
        };
    }
    let pid = hwnd.0 as i32;
    let process = known_process
        .map(ToString::to_string)
        .or_else(|| process_name(hwnd))
        .unwrap_or_default();
    let class_name = bundle_id(pid);
    let title = {
        let t = window_title(hwnd);
        (!t.is_empty()).then_some(t)
    };
    crate::manifest::WindowSnapshot {
        process,
        class_name,
        root_class_name: None,
        title,
    }
}

pub fn is_current_process_window(hwnd: NativeWindow) -> bool {
    hwnd.0 == OVERLAY_WINDOW_TOKEN || hwnd.0 == std::process::id() as isize
}

pub fn is_current_process_overlay_window(hwnd: NativeWindow) -> bool {
    hwnd.0 == OVERLAY_WINDOW_TOKEN
}

pub fn is_browser_window(_hwnd: NativeWindow, process: &str) -> bool {
    let p = process.to_ascii_lowercase();
    matches!(
        p.as_str(),
        "safari"
            | "google chrome"
            | "chromium"
            | "microsoft edge"
            | "arc"
            | "brave browser"
            | "firefox"
            | "vivaldi"
            | "opera"
            | "orion"
            | "zen"
            | "zen browser"
    ) || p.contains("chrome")
        || p.contains("safari")
        || p.contains("firefox")
        || p.contains("edge")
}

pub fn active_browser_url_with(
    hwnd: NativeWindow,
    _process: &str,
    _address_bar_ids: &[String],
    _is_adapter_browser: bool,
) -> Option<String> {
    let pid = hwnd.0 as i32;
    if pid <= 0 || !accessibility_trusted() {
        return None;
    }
    let doc_from_el = |el: *mut std::ffi::c_void| -> Option<String> {
        let doc = ax_copy_string(el, "AXDocument")?;
        let trimmed = doc.trim();
        (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
            .then(|| trimmed.to_string())
    };
    if let Some(win_el) = ax_focused_window(pid)
        && let Some(url) = doc_from_el(win_el.as_ptr().cast_mut())
    {
        return Some(url);
    }
    let app_el = CfGuard::new(unsafe { AXUIElementCreateApplication(pid) })?;
    let focused = ax_copy_attr(app_el.as_ptr().cast_mut(), "AXFocusedUIElement")?;
    doc_from_el(focused.as_ptr().cast_mut())
}

/// Enable `AXEnhancedUserInterface` and `AXManualAccessibility` once per Chromium/Electron/Firefox PID
/// so accessibility text attributes populate reliably (same strategy used by PopClip/selection-hook).
pub fn wake_chromium_uia(hwnd: NativeWindow) -> bool {
    let pid = hwnd.0 as i32;
    if pid <= 0 || !accessibility_trusted() {
        return false;
    }
    static WOKEN: OnceLock<Mutex<HashSet<i32>>> = OnceLock::new();
    let set = WOKEN.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut guard) = set.lock()
        && !guard.insert(pid)
    {
        return false;
    }
    let Some(app_el) = CfGuard::new(unsafe { AXUIElementCreateApplication(pid) }) else {
        return false;
    };
    for attr_name in ["AXEnhancedUserInterface", "AXManualAccessibility"] {
        if let Some(attr) = cf_string(attr_name) {
            let _ = unsafe {
                AXUIElementSetAttributeValue(
                    app_el.as_ptr().cast_mut(),
                    attr.as_ptr(),
                    kCFBooleanTrue.cast(),
                )
            };
        }
    }
    let _ = K_AX_ERROR_SUCCESS;
    true
}

/// Standard Edit menu item queried from the foreground app's `AXMenuBar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditMenuItem {
    Copy,
    Cut,
    Paste,
}

impl EditMenuItem {
    fn ax_identifier(self) -> &'static str {
        match self {
            Self::Copy => "copy:",
            Self::Cut => "cut:",
            Self::Paste => "paste:",
        }
    }

    fn cmd_char(self) -> &'static str {
        match self {
            Self::Copy => "c",
            Self::Cut => "x",
            Self::Paste => "v",
        }
    }
}

fn menu_item_matches(el: *mut std::ffi::c_void, target: EditMenuItem) -> bool {
    if ax_copy_string(el, "AXRole").as_deref() != Some("AXMenuItem") {
        return false;
    }
    if ax_copy_string(el, "AXIdentifier")
        .is_some_and(|id| id.eq_ignore_ascii_case(target.ax_identifier()))
    {
        return true;
    }
    if ax_copy_string(el, "AXMenuItemCmdChar")
        .is_some_and(|ch| ch.eq_ignore_ascii_case(target.cmd_char()))
        && ax_copy_i32(el, "AXMenuItemCmdModifiers").unwrap_or(0) == 0
    {
        return true;
    }
    false
}

fn search_menu_subtree(
    el: *mut std::ffi::c_void,
    target: EditMenuItem,
    depth: u8,
    budget: &mut usize,
) -> Option<(CfGuard, bool)> {
    if el.is_null() || depth > 3 || *budget == 0 {
        return None;
    }
    *budget -= 1;

    if menu_item_matches(el, target) {
        let enabled = ax_copy_bool(el, "AXEnabled").unwrap_or(false);
        let retained = unsafe { CFRetain(el.cast()) };
        return CfGuard::new(retained).map(|g| (g, enabled));
    }

    let children = ax_copy_attr(el, "AXChildren")?;
    if unsafe { CFGetTypeID(children.as_ptr()) != CFArrayGetTypeID() } {
        return None;
    }
    let count = unsafe { CFArrayGetCount(children.as_ptr()) };
    for i in 0..count {
        let child = unsafe { CFArrayGetValueAtIndex(children.as_ptr(), i) };
        if child.is_null() {
            continue;
        }
        if let Some(found) = search_menu_subtree(child.cast_mut(), target, depth + 1, budget) {
            return Some(found);
        }
        if *budget == 0 {
            break;
        }
    }
    None
}

/// Locates a standard Edit menu item (`Copy`, `Cut`, `Paste`) inside the app's `AXMenuBar`.
///
/// Uses the `SelectedTextKit` / PopClip search order: starts at index 3 (usually Edit) and
/// expands outward, bounded to 120 AX nodes and depth 3 so lookups stay fast (< 2 ms).
pub fn find_edit_menu_item(pid: i32, item: EditMenuItem) -> Option<(CfGuard, bool)> {
    if pid <= 0 || !accessibility_trusted() {
        return None;
    }
    let app_el = CfGuard::new(unsafe { AXUIElementCreateApplication(pid) })?;
    let menu_bar = ax_copy_attr(app_el.as_ptr().cast_mut(), "AXMenuBar")?;
    let children = ax_copy_attr(menu_bar.as_ptr().cast_mut(), "AXChildren")?;
    if unsafe { CFGetTypeID(children.as_ptr()) != CFArrayGetTypeID() } {
        return None;
    }
    let total = unsafe { CFArrayGetCount(children.as_ptr()) } as usize;
    if total == 0 {
        return None;
    }

    let mut order = Vec::with_capacity(total);
    let start = 3usize.min(total - 1);
    order.push(start);
    let max_offset = start.max(total.saturating_sub(start + 1));
    for offset in 1..=max_offset {
        if let Some(left) = start.checked_sub(offset) {
            order.push(left);
        }
        let right = start + offset;
        if right < total {
            order.push(right);
        }
    }

    let mut budget = 120usize;
    for idx in order {
        let top = unsafe { CFArrayGetValueAtIndex(children.as_ptr(), idx as isize) };
        if top.is_null() {
            continue;
        }
        if let Some(found) = search_menu_subtree(top.cast_mut(), item, 0, &mut budget) {
            return Some(found);
        }
        if budget == 0 {
            break;
        }
    }
    None
}

/// Returns `Some(enabled)` if the foreground app exposes the Edit menu item, or `None` if absent.
pub fn edit_menu_enabled(pid: i32, item: EditMenuItem) -> Option<bool> {
    find_edit_menu_item(pid, item).map(|(_, enabled)| enabled)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningApp {
    pub process_name: String,
    pub window_title: String,
}

pub fn enumerate_running_gui_apps(all: bool) -> Vec<RunningApp> {
    autoreleasepool(|_| {
        let Some(ws_cls) = AnyClass::get(c"NSWorkspace") else {
            return Vec::new();
        };
        let ws: *mut AnyObject = unsafe { msg_send![ws_cls, sharedWorkspace] };
        if ws.is_null() {
            return Vec::new();
        }
        let apps: *mut AnyObject = unsafe { msg_send![ws, runningApplications] };
        if apps.is_null() {
            return Vec::new();
        }
        let count: usize = unsafe { msg_send![apps, count] };
        let mut names = Vec::with_capacity(count);
        for i in 0..count {
            let app: *mut AnyObject = unsafe { msg_send![apps, objectAtIndex: i] };
            if app.is_null() {
                continue;
            }
            if !all {
                let policy: isize = unsafe { msg_send![app, activationPolicy] };
                // NSApplicationActivationPolicyRegular == 0
                if policy != 0 {
                    continue;
                }
            }
            if let Some(name) = app_display_or_exec_name(app) {
                names.push(name);
            }
        }
        names.sort();
        names.dedup();
        names
            .into_iter()
            .map(|process_name| RunningApp {
                process_name,
                window_title: String::new(),
            })
            .collect()
    })
}

pub fn monitor_scale(_point_px: (i32, i32), _hwnd: isize) -> f64 {
    // Quartz global coordinates and NSH macOS window positions both use logical points.
    1.0
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct NsRect {
    x: c_double,
    y: c_double,
    w: c_double,
    h: c_double,
}

unsafe impl objc2::encode::Encode for NsRect {
    const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Struct(
        "CGRect",
        &[
            objc2::encode::Encoding::Struct("CGPoint", &[c_double::ENCODING, c_double::ENCODING]),
            objc2::encode::Encoding::Struct("CGSize", &[c_double::ENCODING, c_double::ENCODING]),
        ],
    );
}

pub fn monitor_work_area(point_px: (i32, i32), _scale: f64) -> Option<[f32; 4]> {
    autoreleasepool(|_| {
        let cls = AnyClass::get(c"NSScreen")?;
        let screens: *mut AnyObject = unsafe { msg_send![cls, screens] };
        if screens.is_null() {
            return None;
        }
        let count: usize = unsafe { msg_send![screens, count] };
        if count == 0 {
            return None;
        }
        let first: *mut AnyObject = unsafe { msg_send![screens, objectAtIndex: 0usize] };
        if first.is_null() {
            return None;
        }
        let primary_frame: NsRect = unsafe { msg_send![first, frame] };
        let primary_h = primary_frame.h;
        let px = f64::from(point_px.0);
        let py = f64::from(point_px.1);

        let mut fallback: Option<[f32; 4]> = None;
        for i in 0..count {
            let screen: *mut AnyObject = unsafe { msg_send![screens, objectAtIndex: i] };
            if screen.is_null() {
                continue;
            }
            let frame: NsRect = unsafe { msg_send![screen, frame] };
            let visible: NsRect = unsafe { msg_send![screen, visibleFrame] };
            let f_top = primary_h - (frame.y + frame.h);
            let f_bottom = primary_h - frame.y;
            let v_left = visible.x as f32;
            let v_top = (primary_h - (visible.y + visible.h)) as f32;
            let v_right = (visible.x + visible.w) as f32;
            let v_bottom = (primary_h - visible.y) as f32;
            let work = [v_left, v_top, v_right, v_bottom];
            if fallback.is_none() {
                fallback = Some(work);
            }
            if px >= frame.x && px < frame.x + frame.w && py >= f_top && py < f_bottom {
                return Some(work);
            }
        }
        fallback
    })
}

pub fn trim_working_set() {}

pub fn is_cursor_ibeam(cursor: isize) -> bool {
    cursor == 1
}

fn hotspot_eq(a: CGPoint, b: (f64, f64)) -> bool {
    (a.x - b.0).abs() <= 0.5 && (a.y - b.1).abs() <= 0.5
}

pub fn sample_cursor_is_ibeam() -> bool {
    autoreleasepool(|_| {
        let Some(cls) = AnyClass::get(c"NSCursor") else {
            return false;
        };
        let current: *mut AnyObject = unsafe { msg_send![cls, currentSystemCursor] };
        if current.is_null() {
            return false;
        }
        // `currentSystemCursor` returns a snapshot object, so pointer/`isEqual:` comparisons
        // miss system I-beams; compare hotSpot values including earlier macOS & macOS 26.
        let hs: CGPoint = unsafe { msg_send![current, hotSpot] };
        if hotspot_eq(hs, (4.0, 9.0))
            || hotspot_eq(hs, (16.0, 16.0))
            || hotspot_eq(hs, (12.0, 11.0))
        {
            return true;
        }
        let ibeam: *mut AnyObject = unsafe { msg_send![cls, IBeamCursor] };
        if !ibeam.is_null() {
            let ibeam_hs: CGPoint = unsafe { msg_send![ibeam, hotSpot] };
            if hotspot_eq(hs, (ibeam_hs.x, ibeam_hs.y)) {
                return true;
            }
        }
        false
    })
}

/// Front-to-back window hit test in Quartz coordinates.
/// Returns `(OVERLAY_WINDOW_TOKEN, true)` when hitting MioClip's own floating overlay.
pub fn hit_test_window(point: Point) -> (isize, bool) {
    let raw = unsafe {
        CGWindowListCopyWindowInfo(
            K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS,
            K_CG_NULL_WINDOW_ID,
        )
    };
    let Some(list) = CfGuard::new(raw) else {
        return (0, false);
    };
    let self_pid = std::process::id() as i32;
    let px = f64::from(point.x);
    let py = f64::from(point.y);
    let count = unsafe { CFArrayGetCount(list.as_ptr()) };
    let bounds_key = cf_string("kCGWindowBounds");
    for i in 0..count {
        let dict = unsafe { CFArrayGetValueAtIndex(list.as_ptr(), i) };
        if dict.is_null() {
            continue;
        }
        let alpha = cf_dict_f64(dict, "kCGWindowAlpha").unwrap_or(1.0);
        if alpha <= 0.01 {
            continue;
        }
        let Some(bkey) = bounds_key.as_ref() else {
            continue;
        };
        let bounds = unsafe { CFDictionaryGetValue(dict, bkey.as_ptr()) };
        if bounds.is_null() {
            continue;
        }
        let (Some(x), Some(y), Some(w), Some(h)) = (
            cf_dict_f64(bounds, "X"),
            cf_dict_f64(bounds, "Y"),
            cf_dict_f64(bounds, "Width"),
            cf_dict_f64(bounds, "Height"),
        ) else {
            continue;
        };
        if w <= 1.0 || h <= 1.0 {
            continue;
        }
        if px >= x && px < x + w && py >= y && py < y + h {
            let pid = cf_dict_i32(dict, "kCGWindowOwnerPID").unwrap_or(0);
            let layer = cf_dict_i32(dict, "kCGWindowLayer").unwrap_or(0);
            if pid == self_pid && layer > 0 {
                return (OVERLAY_WINDOW_TOKEN, true);
            }
            return (pid.max(0) as isize, false);
        }
    }
    (0, false)
}
