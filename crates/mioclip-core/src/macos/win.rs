//! macOS window, app, display, cursor, and accessibility metadata helpers.

use std::collections::HashMap;
use std::ffi::{c_double, c_int, c_void};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyClass, AnyObject, NSObject};
use objc2::{ClassType, define_class, msg_send, sel};

use crate::macos::ffi::{
    AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AXUIElementCreateApplication,
    AXUIElementSetAttributeValue, CFArrayGetCount, CFArrayGetTypeID, CFArrayGetValueAtIndex,
    CFDictionaryCreate, CFDictionaryGetValue, CFGetTypeID, CFRetain, CFTypeRef, CGEventCreate,
    CGEventGetLocation, CGPoint, CGWindowListCopyWindowInfo, CfGuard, K_AX_ERROR_SUCCESS,
    K_CG_NULL_WINDOW_ID, K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS,
    K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY, ax_copy_attr, ax_copy_bool, ax_copy_i32, ax_copy_rect,
    ax_copy_string, cf_dict_f64, cf_dict_i32, cf_string, cf_to_url_string,
    kAXTrustedCheckOptionPrompt, kCFBooleanTrue, kCFTypeDictionaryKeyCallBacks,
    kCFTypeDictionaryValueCallBacks, ns_string, ns_to_string,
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

/// Prompt the macOS Accessibility trust dialog (registering MioClip in the list if needed)
/// and open System Settings directly to Privacy & Security -> Accessibility.
pub fn open_accessibility_settings() -> bool {
    let _ = request_accessibility_permission();
    std::process::Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn frontmost_pid_inner(pump_runloop: bool) -> i32 {
    autoreleasepool(|_| {
        // Non-blocking run-loop pass so NSWorkspace refreshes activation notifications
        // on background threads (matches selection-hook/src/mac/lib/utils.mm).
        // Skip inside CGEventTap callbacks, which are already executing inside CFRunLoopRun.
        if pump_runloop
            && let (Some(rl_cls), Some(date_cls)) =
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

fn frontmost_pid() -> i32 {
    frontmost_pid_inner(true)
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

static FRONTMOST_PID: AtomicI32 = AtomicI32::new(0);

unsafe extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
    fn pthread_main_np() -> c_int;
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MioClipWorkspaceObserver"]
    struct WorkspaceObserver;

    impl WorkspaceObserver {
        #[unsafe(method(handleAppActivated:))]
        fn handle_app_activated(&self, notif: Option<&AnyObject>) {
            let Some(notif) = notif else { return };
            autoreleasepool(|_| {
                let user_info: *mut AnyObject = unsafe { msg_send![notif, userInfo] };
                if user_info.is_null() {
                    return;
                }
                let key = ns_string("NSWorkspaceApplicationKey");
                if key.is_null() {
                    return;
                }
                let app: *mut AnyObject = unsafe { msg_send![user_info, objectForKey: key] };
                if app.is_null() {
                    return;
                }
                let pid: i32 = unsafe { msg_send![app, processIdentifier] };
                if pid > 0 {
                    FRONTMOST_PID.store(pid, Ordering::Release);
                }
            });
        }
    }
);

extern "C" fn register_frontmost_observer_on_main(_: *mut c_void) {
    static OBSERVER_REGISTERED: Once = Once::new();
    OBSERVER_REGISTERED.call_once(|| {
        autoreleasepool(|_| {
            let Some(ws_cls) = AnyClass::get(c"NSWorkspace") else {
                return;
            };
            let ws: *mut AnyObject = unsafe { msg_send![ws_cls, sharedWorkspace] };
            if ws.is_null() {
                return;
            }
            let nc: *mut AnyObject = unsafe { msg_send![ws, notificationCenter] };
            if nc.is_null() {
                return;
            }
            let notif_name = ns_string("NSWorkspaceDidActivateApplicationNotification");
            if notif_name.is_null() {
                return;
            }
            let observer: objc2::rc::Retained<WorkspaceObserver> =
                unsafe { msg_send![WorkspaceObserver::class(), new] };
            let observer_ptr: *const WorkspaceObserver = &*observer;
            unsafe {
                let _: () = msg_send![
                    nc,
                    addObserver: observer_ptr,
                    selector: sel!(handleAppActivated:),
                    name: notif_name,
                    object: ptr::null_mut::<AnyObject>(),
                ];
            }
            // Keep the observer registered for the lifetime of the process.
            std::mem::forget(observer);

            // Seed cache strictly after registering to avoid missing a concurrent activation.
            let app: *mut AnyObject = unsafe { msg_send![ws, frontmostApplication] };
            if !app.is_null() {
                let pid: i32 = unsafe { msg_send![app, processIdentifier] };
                if pid > 0 {
                    FRONTMOST_PID.store(pid, Ordering::Release);
                }
            }
        });
    });
}

/// Register the main-thread `NSWorkspaceDidActivateApplicationNotification` observer
/// so background/engine threads read a lock-free, consistent `FRONTMOST_PID`.
pub fn init_frontmost_observer() {
    static OBSERVER_SCHEDULED: Once = Once::new();
    OBSERVER_SCHEDULED.call_once(|| {
        if unsafe { pthread_main_np() } != 0 {
            register_frontmost_observer_on_main(ptr::null_mut());
        } else {
            unsafe {
                dispatch_async_f(
                    ptr::addr_of!(_dispatch_main_q),
                    ptr::null_mut(),
                    register_frontmost_observer_on_main,
                );
            }
        }
    });
}

pub fn foreground_window() -> Option<NativeWindow> {
    init_frontmost_observer();
    let cached = FRONTMOST_PID.load(Ordering::Acquire);
    if cached > 0 {
        return Some(NativeWindow(cached as isize));
    }
    let pid = frontmost_pid();
    (pid > 0).then_some(NativeWindow(pid as isize))
}

/// Non-pumping `foreground_window` lookup for periodic UI-thread guard polls.
pub fn foreground_window_no_pump() -> Option<NativeWindow> {
    init_frontmost_observer();
    let cached = FRONTMOST_PID.load(Ordering::Acquire);
    if cached > 0 {
        return Some(NativeWindow(cached as isize));
    }
    let pid = frontmost_pid_inner(false);
    (pid > 0).then_some(NativeWindow(pid as isize))
}

pub(crate) fn foreground_window_in_hook() -> Option<NativeWindow> {
    init_frontmost_observer();
    let cached = FRONTMOST_PID.load(Ordering::Acquire);
    if cached > 0 {
        return Some(NativeWindow(cached as isize));
    }
    let pid = frontmost_pid_inner(false);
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
    let url_from_el = |el: *mut std::ffi::c_void| -> Option<String> {
        for attr in ["AXURL", "AXDocument"] {
            let Some(val) = ax_copy_attr(el, attr) else {
                continue;
            };
            let Some(raw) = cf_to_url_string(val.as_ptr()) else {
                continue;
            };
            let trimmed = raw.trim();
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                return Some(trimmed.to_string());
            }
        }
        None
    };
    if let Some(win_el) = ax_focused_window(pid)
        && let Some(url) = url_from_el(win_el.as_ptr().cast_mut())
    {
        return Some(url);
    }
    let app_el = CfGuard::new(unsafe { AXUIElementCreateApplication(pid) })?;
    let focused = ax_copy_attr(app_el.as_ptr().cast_mut(), "AXFocusedUIElement")?;
    if let Some(url) = url_from_el(focused.as_ptr().cast_mut()) {
        return Some(url);
    }
    // Walk up ancestors to reach `AXWebArea` in Safari, Chrome, Edge, Arc, and Firefox.
    let mut current = focused;
    for _ in 0..12 {
        let Some(parent) = ax_copy_attr(current.as_ptr().cast_mut(), "AXParent") else {
            break;
        };
        if let Some(url) = url_from_el(parent.as_ptr().cast_mut()) {
            return Some(url);
        }
        current = parent;
    }
    None
}

/// Brings the macOS application owning `hwnd` (PID) back to the foreground.
pub fn activate_window(hwnd: NativeWindow) -> bool {
    let pid = hwnd.0 as i32;
    if pid <= 0 {
        return false;
    }
    autoreleasepool(|_| {
        let Some(cls) = AnyClass::get(c"NSRunningApplication") else {
            return false;
        };
        let app: *mut AnyObject =
            unsafe { msg_send![cls, runningApplicationWithProcessIdentifier: pid] };
        if app.is_null() {
            return false;
        }
        // NSApplicationActivateIgnoringOtherApps = 1 << 1
        let ok: objc2::runtime::Bool = unsafe { msg_send![app, activateWithOptions: 2usize] };
        ok.as_bool()
    })
}

fn woken_map() -> &'static Mutex<HashMap<i32, Instant>> {
    static WOKEN: OnceLock<Mutex<HashMap<i32, Instant>>> = OnceLock::new();
    WOKEN.get_or_init(|| Mutex::new(HashMap::new()))
}

fn is_system_ui_bundle(bundle_id: &str) -> bool {
    let b = bundle_id.to_ascii_lowercase();
    matches!(
        b.as_str(),
        "com.apple.dock"
            | "com.apple.controlcenter"
            | "com.apple.loginwindow"
            | "com.apple.finder"
            | "com.apple.systemuiserver"
            | "com.apple.notificationcenterui"
            | "com.apple.windowmanager"
            | "com.apple.spotlight"
            | "com.apple.textinputmenuagent"
            | "com.apple.systempreferences"
    )
}

fn should_proactively_wake_bundle(bundle_id: &str) -> bool {
    if is_system_ui_bundle(bundle_id) {
        return false;
    }
    let b = bundle_id.to_ascii_lowercase();
    [
        "firefox",
        "zen",
        "thunderbird",
        "chromium",
        "chrome",
        "edge",
        "electron",
        "vscode",
        "cursor",
    ]
    .iter()
    .any(|needle| b.contains(needle))
}

fn should_proactively_wake_app(
    process: &str,
    bundle_id: Option<&str>,
    bundle_path: Option<&str>,
) -> bool {
    if bundle_id.is_some_and(is_system_ui_bundle) {
        return false;
    }
    if is_browser_window(NativeWindow(0), process) {
        return true;
    }
    if bundle_id.is_some_and(should_proactively_wake_bundle) {
        return true;
    }
    if let Some(path) = bundle_path {
        let frameworks = Path::new(path).join("Contents").join("Frameworks");
        const KNOWN_FRAMEWORKS: &[&str] = &[
            "Electron Framework.framework",
            "Chromium Embedded Framework.framework",
            "Google Chrome Framework.framework",
            "Microsoft Edge Framework.framework",
            "Brave Browser Framework.framework",
            "Arc Framework.framework",
            "Vivaldi Framework.framework",
            "Opera Framework.framework",
        ];
        if KNOWN_FRAMEWORKS
            .iter()
            .any(|name| frameworks.join(name).exists())
        {
            return true;
        }
    }
    false
}

pub(crate) fn was_woken_within(pid: i32, window: Duration) -> bool {
    woken_map()
        .lock()
        .ok()
        .and_then(|guard| guard.get(&pid).map(|t| t.elapsed() < window))
        .unwrap_or(false)
}

/// Enable `AXEnhancedUserInterface` and `AXManualAccessibility` once per Chromium/Electron/Firefox PID
/// so accessibility text attributes populate reliably (same strategy used by PopClip/selection-hook).
pub fn wake_chromium_uia(hwnd: NativeWindow) -> bool {
    let pid = hwnd.0 as i32;
    if pid <= 0 || pid == std::process::id() as i32 || !accessibility_trusted() {
        return false;
    }
    if bundle_id(pid).as_deref().is_some_and(is_system_ui_bundle) {
        return false;
    }
    if let Ok(mut guard) = woken_map().lock() {
        if guard.contains_key(&pid) {
            return false;
        }
        guard.insert(pid, Instant::now());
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

/// Proactively wake accessibility trees for already-running browsers and Chromium/Electron/Gecko apps
/// right after the macOS event tap starts, so the user's very first selection is not dropped.
pub fn warm_up_running_apps() {
    if !accessibility_trusted() {
        return;
    }
    let self_pid = std::process::id() as i32;
    let targets: Vec<i32> = autoreleasepool(|_| {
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
        let mut pids = Vec::new();
        for i in 0..count {
            let app: *mut AnyObject = unsafe { msg_send![apps, objectAtIndex: i] };
            if app.is_null() {
                continue;
            }
            let policy: isize = unsafe { msg_send![app, activationPolicy] };
            if policy != 0 {
                continue;
            }
            let pid: i32 = unsafe { msg_send![app, processIdentifier] };
            if pid <= 0 || pid == self_pid {
                continue;
            }
            let process = app_display_or_exec_name(app).unwrap_or_default();
            let bid_obj: *mut AnyObject = unsafe { msg_send![app, bundleIdentifier] };
            let bid = ns_to_string(bid_obj).filter(|s| !s.is_empty());
            let bundle_url: *mut AnyObject = unsafe { msg_send![app, bundleURL] };
            let bundle_path = if !bundle_url.is_null() {
                let path_obj: *mut AnyObject = unsafe { msg_send![bundle_url, path] };
                ns_to_string(path_obj).filter(|s| !s.is_empty())
            } else {
                None
            };
            if should_proactively_wake_app(&process, bid.as_deref(), bundle_path.as_deref()) {
                pids.push(pid);
            }
        }
        pids
    });
    let mut woken = 0usize;
    for pid in targets {
        if wake_chromium_uia(NativeWindow(pid as isize)) {
            woken += 1;
        }
    }
    tracing::debug!(woken, "proactively warmed up macOS AX trees");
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

/// Releases idle `libmalloc` heap pages back to macOS when MioClip sits in the menu bar.
pub fn trim_working_set() {
    unsafe {
        crate::macos::ffi::malloc_zone_pressure_relief(ptr::null_mut(), 0);
    }
}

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
            if (ibeam_hs.x != 0.0 || ibeam_hs.y != 0.0) && hotspot_eq(hs, (ibeam_hs.x, ibeam_hs.y))
            {
                return true;
            }
        }
        false
    })
}

fn overlay_visual_rect_slot() -> &'static Mutex<Option<Rect>> {
    static OVERLAY_VISUAL_RECT: OnceLock<Mutex<Option<Rect>>> = OnceLock::new();
    OVERLAY_VISUAL_RECT.get_or_init(|| Mutex::new(None))
}

/// Records the visible bounding box (in logical Quartz points) of MioClip's
/// floating overlay window so clicks in transparent tooltip/shadow padding
/// pass through and dismiss the bar instead of counting as a bar hit.
pub fn set_overlay_visual_rect(rect: Option<Rect>) {
    if let Ok(mut guard) = overlay_visual_rect_slot().lock() {
        *guard = rect;
    }
}

/// Single-pass front-to-back window hit test and foreground window bounds lookup in Quartz coordinates.
/// Returns `(hit_hwnd_or_token, is_overlay, hit_rect, fg_rect)`.
///
/// Full-screen system windows such as the Dock (`layer = 20`, `alpha = 1.0`) sit above
/// `NSFloatingWindowLevel` (`layer = 3`) in `CGWindowListCopyWindowInfo`, so we check our
/// own floating overlays across all non-normal layers first and only treat `layer == 0`
/// windows as target app windows.
pub(crate) fn hit_test_and_fg_rects(point: Point, fg_pid: i32) -> (isize, bool, Rect, Rect) {
    let raw = unsafe {
        CGWindowListCopyWindowInfo(
            K_CG_WINDOW_LIST_OPTION_ON_SCREEN_ONLY | K_CG_WINDOW_LIST_EXCLUDE_DESKTOP_ELEMENTS,
            K_CG_NULL_WINDOW_ID,
        )
    };
    let Some(list) = CfGuard::new(raw) else {
        return (0, false, Rect::default(), Rect::default());
    };
    let self_pid = std::process::id() as i32;
    let px = f64::from(point.x);
    let py = f64::from(point.y);
    let count = unsafe { CFArrayGetCount(list.as_ptr()) };
    let bounds_key = cf_string("kCGWindowBounds");
    let mut first_normal: Option<(isize, Rect)> = None;
    let mut fg_rect: Option<Rect> = None;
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
        let pid = cf_dict_i32(dict, "kCGWindowOwnerPID").unwrap_or(0);
        let layer = cf_dict_i32(dict, "kCGWindowLayer").unwrap_or(0);
        let rect = Rect {
            left: x.round() as i32,
            top: y.round() as i32,
            right: (x + w).round() as i32,
            bottom: (y + h).round() as i32,
        };
        if layer == 0 && fg_pid > 0 && pid == fg_pid && fg_rect.is_none() {
            fg_rect = Some(rect);
        }
        if px >= x && px < x + w && py >= y && py < y + h {
            if pid == self_pid && layer > 0 {
                let visual_rect = overlay_visual_rect_slot().lock().ok().and_then(|g| *g);
                if let Some(r) = visual_rect
                    && (point.x < r.left
                        || point.x >= r.right
                        || point.y < r.top
                        || point.y >= r.bottom)
                {
                    continue;
                }
                return (
                    OVERLAY_WINDOW_TOKEN,
                    true,
                    Rect::default(),
                    fg_rect.unwrap_or_default(),
                );
            }
            if layer == 0 && first_normal.is_none() {
                first_normal = Some((pid.max(0) as isize, rect));
            }
        }
    }
    let (hit_pid, hit_rect) = first_normal.unwrap_or((0, Rect::default()));
    (hit_pid, false, hit_rect, fg_rect.unwrap_or_default())
}

/// Front-to-back window hit test in Quartz coordinates.
/// Returns `(OVERLAY_WINDOW_TOKEN, true)` when hitting MioClip's own floating overlay.
pub fn hit_test_window(point: Point) -> (isize, bool) {
    let (hwnd, is_overlay, _, _) = hit_test_and_fg_rects(point, 0);
    (hwnd, is_overlay)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_macos_system_ui_bundles() {
        assert!(is_system_ui_bundle("com.apple.dock"));
        assert!(is_system_ui_bundle("COM.APPLE.FINDER"));
        assert!(is_system_ui_bundle("com.apple.systempreferences"));
        assert!(!is_system_ui_bundle("com.microsoft.edgemac"));
        assert!(!is_system_ui_bundle("com.apple.Safari"));
    }

    #[test]
    fn proactively_wakes_browser_and_electron_bundles_only() {
        assert!(should_proactively_wake_bundle("com.microsoft.edgemac"));
        assert!(should_proactively_wake_bundle("org.mozilla.firefox"));
        assert!(should_proactively_wake_bundle("com.microsoft.VSCode"));
        assert!(should_proactively_wake_bundle("com.todesktop.cursor"));
        assert!(should_proactively_wake_bundle("app.zen-browser.zen"));
        assert!(!should_proactively_wake_bundle("com.apple.finder"));
        assert!(!should_proactively_wake_bundle("com.apple.Terminal"));
        assert!(!should_proactively_wake_bundle("com.apple.Notes"));
    }

    #[test]
    fn trim_working_set_runs_cleanly() {
        trim_working_set();
    }
}
