//! Thin Win32 helpers shared across capture paths.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use windows::Win32::Foundation::{CloseHandle, HWND, MAX_PATH};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::Shell::{
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
};

use crate::types::Point;

mod apps;
mod browser_url;
mod detect;

pub use apps::*;
pub use browser_url::*;
pub use detect::*;

/// How long a notification-state answer is reused.
///
/// The query is not free and the states it detects (a game going full-screen,
/// a presentation starting) change on human timescales, so the original caches
/// for ten seconds and so do we.
const NOTIFICATION_STATE_CACHE_MS: u64 = 10_000;

pub fn foreground_window() -> Option<HWND> {
    let hwnd = unsafe { GetForegroundWindow() };
    (!hwnd.is_invalid()).then_some(hwnd)
}

pub fn double_click_time_ms() -> u32 {
    unsafe { GetDoubleClickTime() }
}

/// Whether now is a reasonable moment to pop a bar at the user.
///
/// Suppressed while a full-screen D3D app or a presentation is running: in both
/// cases a floating window is at best unwanted and at worst disruptive.
/// Deliberately does *not* suppress on `QUNS_BUSY`, matching the original —
/// that state is common enough that honouring it would make the feature feel
/// broken.
pub fn selection_allowed() -> bool {
    static LAST_CHECK_MS: AtomicU64 = AtomicU64::new(0);
    static LAST_RESULT: AtomicBool = AtomicBool::new(true);

    let now = unsafe { GetTickCount64() };
    let last = LAST_CHECK_MS.load(Ordering::Relaxed);

    // `now < last` can only mean another thread just refreshed; either way the
    // cached answer is current enough.
    if last != 0 && now.saturating_sub(last) < NOTIFICATION_STATE_CACHE_MS {
        return LAST_RESULT.load(Ordering::Relaxed);
    }

    let allowed = match unsafe { SHQueryUserNotificationState() } {
        Ok(state) => state != QUNS_RUNNING_D3D_FULL_SCREEN && state != QUNS_PRESENTATION_MODE,
        // If the state cannot be determined, allow — failing closed here would
        // silently disable the whole feature.
        Err(_) => true,
    };

    LAST_RESULT.store(allowed, Ordering::Relaxed);
    LAST_CHECK_MS.store(now, Ordering::Relaxed);
    allowed
}

/// Milliseconds since boot, on the same clock `MSLLHOOKSTRUCT.time` uses.
///
/// Truncated to `u32` deliberately: it has to be directly comparable with
/// [`RawMouseEvent::time_ms`](crate::RawMouseEvent), which wraps every ~49.7
/// days. Comparisons must be wrapping.
pub fn tick_count() -> u32 {
    (unsafe { GetTickCount64() }) as u32
}

pub fn cursor_pos() -> Point {
    let mut p = windows::Win32::Foundation::POINT::default();
    // A failure here means no desktop input state to read; origin is as good a
    // fallback as any and callers treat it as a hint, not a guarantee.
    let _ = unsafe { GetCursorPos(&mut p) };
    Point::new(p.x, p.y)
}

/// Executable basename of the window's owning process, lowercased.
///
/// Used for the per-app allow/block lists, so it deliberately normalises case:
/// the same binary shows up as both `Chrome.exe` and `chrome.exe` in practice.
pub fn process_name(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }

    // LIMITED_INFORMATION is the weakest right that still allows the query, so
    // this keeps working against processes we can't otherwise touch.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;

    let mut buf = [0u16; MAX_PATH as usize];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    let _ = unsafe { CloseHandle(handle) };
    ok.ok()?;

    let full = String::from_utf16_lossy(&buf[..len as usize]);
    let base = full.rsplit(['\\', '/']).next()?;
    (!base.is_empty()).then(|| base.to_ascii_lowercase())
}

/// Returns the window text/title of a window, falling back to its root ancestor if the child window has no title.
pub fn window_title(hwnd: HWND) -> String {
    let mut title_buf = [0u16; 512];
    let mut len =
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(hwnd, &mut title_buf) };
    if len == 0 {
        let root_hwnd = unsafe {
            let ancestor = windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
            );
            if ancestor.0.is_null() { hwnd } else { ancestor }
        };
        if root_hwnd != hwnd {
            len = unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(root_hwnd, &mut title_buf)
            };
        }
    }
    if len > 0 {
        String::from_utf16_lossy(&title_buf[..len as usize])
            .trim()
            .to_string()
    } else {
        String::new()
    }
}

/// Checks if a Win32 control's window class itself represents a non-readonly, non-password
/// edit/editor surface (using 3-state fail-closed password detection for standard text controls).
pub fn is_win32_edit_class(hwnd: HWND) -> bool {
    let Some(class_lower) = window_class_name(hwnd) else {
        return false;
    };
    if crate::capture::legacy::is_win32_text_control_class(&class_lower) {
        return crate::capture::legacy::win32_text_control_editability(hwnd).unwrap_or(false);
    }
    let is_editor_class = class_lower.contains("scintilla") || class_lower.contains("editor");
    if !is_editor_class {
        return false;
    }
    let style = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
        )
    } as u32;
    const ES_PASSWORD: u32 = 0x0020;
    const ES_READONLY: u32 = 0x0800;
    (style & (ES_READONLY | ES_PASSWORD)) == 0
}

/// Checks if a Win32 control is strictly an explicit non-readonly, non-password
/// `Edit` / `RichEdit` (or WinForms/Delphi equivalent) input field.
pub fn is_win32_edit_only(hwnd: HWND) -> bool {
    crate::capture::legacy::win32_text_control_editability(hwnd).unwrap_or(false)
}

/// Returns `true` when `child` is a descendant window of `parent`.
pub fn is_child_window(parent: HWND, child: HWND) -> bool {
    if parent.is_invalid() || parent.0.is_null() || child.is_invalid() || child.0.is_null() {
        return false;
    }
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsChild(parent, child) }.as_bool()
}

/// Returns the focused child window inside `hwnd`'s owning GUI thread, if any.
pub fn focused_window_in_thread(hwnd: HWND) -> Option<HWND> {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return None;
    }
    let thread_id =
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, None) };
    if thread_id == 0 {
        return None;
    }
    let mut thread_info = windows::Win32::UI::WindowsAndMessaging::GUITHREADINFO {
        cbSize: std::mem::size_of::<windows::Win32::UI::WindowsAndMessaging::GUITHREADINFO>()
            as u32,
        ..Default::default()
    };
    let ok = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetGUIThreadInfo(thread_id, &mut thread_info)
    };
    if ok.is_ok() && !thread_info.hwndFocus.is_invalid() && !thread_info.hwndFocus.0.is_null() {
        Some(thread_info.hwndFocus)
    } else {
        None
    }
}

/// Checks if a window or its focused Win32 control is editable via generic Win32 class detection.
pub fn is_window_editable(hwnd: HWND, _process: &str) -> bool {
    if hwnd.is_invalid() || hwnd.0.is_null() || is_desktop_or_taskbar_window(hwnd) {
        return false;
    }

    let target_hwnd = focused_window_in_thread(hwnd).unwrap_or(hwnd);

    if is_desktop_or_taskbar_window(target_hwnd) {
        return false;
    }

    is_win32_edit_class(target_hwnd)
}

/// Returns the Win32 window handle under a screen point.
pub fn window_from_point(point: crate::types::Point) -> HWND {
    let pt = windows::Win32::Foundation::POINT {
        x: point.x,
        y: point.y,
    };
    unsafe { windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(pt) }
}

const WOKEN_CACHE_CAP: usize = 64;

fn remember_woken_hwnd(
    cache: &mut std::collections::VecDeque<isize>,
    key: isize,
    cap: usize,
) -> bool {
    if key == 0 || cap == 0 || cache.contains(&key) {
        return false;
    }
    if cache.len() >= cap {
        cache.pop_front();
    }
    cache.push_back(key);
    true
}

/// Awakens a dormant Chromium/Electron accessibility provider on a window if needed.
///
/// Chromium and Electron windows keep their accessibility tree dormant until a client
/// sends `WM_GETOBJECT` (`OBJID_CLIENT`). Tracks recently woken HWNDs in a bounded FIFO
/// cache so repeated queries against already-woken windows cost nothing. Returns `true`
/// only when at least one previously unseen Chromium window was woken by this call.
pub fn wake_chromium_uia(hwnd: HWND) -> bool {
    use std::collections::VecDeque;
    use std::sync::{Mutex, OnceLock};
    use windows::core::Interface;

    static WOKEN_HWNDS: OnceLock<Mutex<VecDeque<isize>>> = OnceLock::new();

    if hwnd.is_invalid() || hwnd.0.is_null() {
        return false;
    }

    let root = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetAncestor(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
        )
    };
    let mut candidates = [Some(hwnd), None];
    if !root.is_invalid() && !root.0.is_null() && root != hwnd {
        candidates[1] = Some(root);
    }

    let mut to_wake = [None, None];
    let mut wake_count = 0usize;
    for candidate in candidates.into_iter().flatten() {
        let is_chromium = window_class_name(candidate).is_some_and(|c| c.starts_with("chrome_"));
        if !is_chromium {
            continue;
        }
        let key = candidate.0 as isize;
        let is_new = WOKEN_HWNDS
            .get_or_init(|| Mutex::new(VecDeque::with_capacity(WOKEN_CACHE_CAP)))
            .lock()
            .map(|mut cache| remember_woken_hwnd(&mut cache, key, WOKEN_CACHE_CAP))
            .unwrap_or(false);
        if is_new {
            to_wake[wake_count] = Some(candidate);
            wake_count += 1;
        }
    }

    if wake_count == 0 {
        return false;
    }

    const OBJID_CLIENT: u32 = 0xFFFFFFFC;
    for candidate in to_wake.into_iter().flatten() {
        let mut _acc: Option<windows::Win32::UI::Accessibility::IAccessible> = None;
        let _ = unsafe {
            windows::Win32::UI::Accessibility::AccessibleObjectFromWindow(
                candidate,
                OBJID_CLIENT,
                &windows::Win32::UI::Accessibility::IAccessible::IID,
                &mut _acc as *mut _ as *mut _,
            )
        };
    }
    true
}

/// Converts a raw isize pointer handle to a Win32 HWND.
pub fn to_hwnd(raw: isize) -> HWND {
    windows::Win32::Foundation::HWND(raw as *mut _)
}

/// Checks whether two HWNDs are equal or share the same `GA_ROOT` top-level window.
pub fn same_root_window(a: HWND, b: HWND) -> bool {
    if a.is_invalid() || b.is_invalid() || a.0.is_null() || b.0.is_null() {
        return false;
    }
    if a == b {
        return true;
    }
    let root_of = |h: HWND| {
        let r = unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                h,
                windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
            )
        };
        if r.is_invalid() || r.0.is_null() {
            h
        } else {
            r
        }
    };
    root_of(a) == root_of(b)
}

static IBEAM_CURSOR: std::sync::LazyLock<isize> = std::sync::LazyLock::new(|| unsafe {
    windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
        None,
        windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM,
    )
    .map(|c| c.0 as isize)
    .unwrap_or(0)
});

static ARROW_CURSOR: std::sync::LazyLock<isize> = std::sync::LazyLock::new(|| unsafe {
    windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
        None,
        windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
    )
    .map(|c| c.0 as isize)
    .unwrap_or(0)
});

static STANDARD_NON_TEXT_CURSORS: std::sync::LazyLock<[isize; 10]> =
    std::sync::LazyLock::new(|| {
        use windows::Win32::UI::WindowsAndMessaging::*;
        let load = |id| {
            unsafe { LoadCursorW(None, id) }
                .map(|c| c.0 as isize)
                .unwrap_or(0)
        };
        [
            load(IDC_ARROW),
            load(IDC_HAND),
            load(IDC_WAIT),
            load(IDC_APPSTARTING),
            load(IDC_NO),
            load(IDC_SIZEALL),
            load(IDC_SIZENS),
            load(IDC_SIZEWE),
            load(IDC_SIZENWSE),
            load(IDC_SIZENESW),
        ]
    });

/// Checks if the cursor handle matches the Windows standard I-beam (text edit) cursor.
pub fn is_cursor_ibeam(cursor: isize) -> bool {
    cursor != 0 && cursor == *IBEAM_CURSOR
}

/// Checks if the cursor handle matches the Windows standard arrow cursor.
pub fn is_cursor_arrow(cursor: isize) -> bool {
    cursor != 0 && cursor == *ARROW_CURSOR
}

/// Returns true for standard non-text system cursors (`0`, arrow, hand, wait, resize).
pub fn is_standard_non_text_cursor(cursor: isize) -> bool {
    cursor == 0 || STANDARD_NON_TEXT_CURSORS.contains(&cursor)
}

/// Checks whether a cursor handle matches any cursor kind declared in an `adapter` rule.
pub fn cursor_matches(cursor: isize, allowed: &[crate::manifest::CursorKind]) -> bool {
    use crate::manifest::CursorKind;
    allowed.iter().any(|kind| match kind {
        CursorKind::Hidden => cursor == 0,
        CursorKind::Ibeam => is_cursor_ibeam(cursor),
        CursorKind::Arrow => is_cursor_arrow(cursor),
        CursorKind::Custom => !is_standard_non_text_cursor(cursor) && !is_cursor_ibeam(cursor),
        CursorKind::Unknown => false,
    })
}

/// Checks via `WM_NCHITTEST` whether `point` lies inside `hwnd`'s `HTCLIENT` area.
pub fn is_client_point(hwnd: HWND, point: crate::types::Point) -> bool {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return false;
    }
    let lparam =
        (((point.y as i16 as u16 as usize) << 16) | (point.x as i16 as u16 as usize)) as isize;
    let mut hit = 0usize;
    let ok = unsafe {
        windows::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WM_NCHITTEST,
            windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(lparam),
            windows::Win32::UI::WindowsAndMessaging::SMTO_ABORTIFHUNG,
            30,
            Some(&mut hit),
        )
    };
    ok.0 != 0 && hit == windows::Win32::UI::WindowsAndMessaging::HTCLIENT as usize
}

/// Checks whether screen `point` falls inside `hwnd`'s root client area after applying logical 96-DPI `insets`.
pub fn is_point_inside_client_insets(
    hwnd: HWND,
    point: crate::types::Point,
    insets: crate::manifest::WindowInsets,
) -> bool {
    if insets.is_zero() || hwnd.is_invalid() || hwnd.0.is_null() {
        return true;
    }
    let root = unsafe {
        let r = windows::Win32::UI::WindowsAndMessaging::GetAncestor(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
        );
        if r.is_invalid() || r.0.is_null() {
            hwnd
        } else {
            r
        }
    };
    let mut client = windows::Win32::Foundation::RECT::default();
    if unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(root, &mut client) }.is_err()
    {
        return true;
    }
    let mut origin = windows::Win32::Foundation::POINT { x: 0, y: 0 };
    if !unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(root, &mut origin) }.as_bool() {
        return true;
    }
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(root) };
    let dpi = if dpi == 0 { 96 } else { dpi as i32 };
    let scale = |logical: i32| -> i32 {
        if logical <= 0 {
            0
        } else {
            (logical.saturating_mul(dpi) + 48) / 96
        }
    };
    let left = origin.x + client.left + scale(insets.left);
    let top = origin.y + client.top + scale(insets.top);
    let right = origin.x + client.right - scale(insets.right);
    let bottom = origin.y + client.bottom - scale(insets.bottom);
    if left >= right || top >= bottom {
        return true;
    }
    point.x >= left && point.x < right && point.y >= top && point.y < bottom
}

/// Checks if the Win32 window at a specific screen point is an editable control.
pub fn is_point_window_editable(point: crate::types::Point, _process: &str) -> bool {
    let pt = windows::Win32::Foundation::POINT {
        x: point.x,
        y: point.y,
    };
    let child_hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(pt) };
    if child_hwnd.is_invalid() || child_hwnd.0.is_null() || is_desktop_or_taskbar_window(child_hwnd)
    {
        return false;
    }
    is_win32_edit_class(child_hwnd) || is_window_editable(child_hwnd, "")
}

/// Returns the lowercased Win32 class name of `hwnd`, if available.
pub fn window_class_name(hwnd: HWND) -> Option<String> {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return None;
    }
    let mut class_buf = [0u16; 256];
    let len =
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut class_buf) };
    if len > 0 {
        Some(String::from_utf16_lossy(&class_buf[..len as usize]).to_ascii_lowercase())
    } else {
        None
    }
}

/// Returns the lowercased Win32 class name of `hwnd`'s `GA_ROOT` ancestor.
pub fn root_window_class_name(hwnd: HWND) -> Option<String> {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return None;
    }
    let root = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetAncestor(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
        )
    };
    if root.is_invalid() || root.0.is_null() {
        return None;
    }
    window_class_name(root)
}

/// Builds a [`crate::manifest::WindowSnapshot`] for matching declarative rules against `hwnd`.
pub fn window_snapshot(hwnd: HWND, known_process: Option<&str>) -> crate::manifest::WindowSnapshot {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return crate::manifest::WindowSnapshot {
            process: known_process.unwrap_or_default().to_string(),
            ..Default::default()
        };
    }
    let process = known_process
        .map(ToString::to_string)
        .or_else(|| process_name(hwnd))
        .unwrap_or_default();
    let class_name = window_class_name(hwnd);
    let root_class_name = root_window_class_name(hwnd);
    let title = {
        let t = window_title(hwnd);
        (!t.is_empty()).then_some(t)
    };
    crate::manifest::WindowSnapshot {
        process,
        class_name,
        root_class_name,
        title,
    }
}

fn is_desktop_or_taskbar_root_class(class_lower: &str) -> bool {
    matches!(
        class_lower,
        "progman" | "workerw" | "shell_traywnd" | "shell_secondarytraywnd"
    )
}

/// Checks if an HWND belongs to the Windows Desktop or Taskbar.
pub fn is_desktop_or_taskbar_window(hwnd: HWND) -> bool {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return false;
    }
    if let Some(c) = window_class_name(hwnd)
        && is_desktop_or_taskbar_root_class(&c)
    {
        return true;
    }
    if let Some(root_class) = root_window_class_name(hwnd)
        && is_desktop_or_taskbar_root_class(&root_class)
    {
        return true;
    }
    false
}

/// Checks if a screen point is located on the Windows Desktop or Taskbar.
pub fn is_point_desktop_or_taskbar(point: crate::types::Point) -> bool {
    let pt = windows::Win32::Foundation::POINT {
        x: point.x,
        y: point.y,
    };
    let child_hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(pt) };
    !child_hwnd.is_invalid() && is_desktop_or_taskbar_window(child_hwnd)
}

/// Returns `true` when `hwnd` belongs to the current MioClip process.
pub fn is_current_process_window(hwnd: HWND) -> bool {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid == std::process::id()
}

/// Returns `true` when `hwnd` belongs to the current process and carries `WS_EX_NOACTIVATE`
/// (e.g. the floating selection action bar or its non-activating tooltip popups).
pub fn is_current_process_overlay_window(hwnd: HWND) -> bool {
    if !is_current_process_window(hwnd) {
        return false;
    }
    let ex = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE,
        )
    } as u32;
    (ex & windows::Win32::UI::WindowsAndMessaging::WS_EX_NOACTIVATE.0) != 0
}

/// Trims the process working set memory, telling the Windows OS to reclaim unused and idle pages.
pub fn trim_working_set() {
    unsafe {
        let process = windows::Win32::System::Threading::GetCurrentProcess();
        let _ = windows::Win32::System::Threading::SetProcessWorkingSetSize(
            process,
            usize::MAX,
            usize::MAX,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_desktop_invalid_window_check() {
        let invalid = HWND::default();
        assert!(!is_desktop_or_taskbar_window(invalid));
        assert!(!is_current_process_window(invalid));
        assert!(!is_current_process_overlay_window(invalid));
        assert!(!is_win32_edit_only(invalid));
        assert!(!is_win32_edit_class(invalid));
        assert!(!same_root_window(invalid, invalid));
        assert!(!is_window_editable(invalid, ""));
        assert!(!is_point_window_editable(
            crate::types::Point::new(-99999, -99999),
            ""
        ));
    }

    #[test]
    fn test_desktop_root_class_names() {
        assert!(is_desktop_or_taskbar_root_class("progman"));
        assert!(is_desktop_or_taskbar_root_class("workerw"));
        assert!(is_desktop_or_taskbar_root_class("shell_traywnd"));
        assert!(is_desktop_or_taskbar_root_class("shell_secondarytraywnd"));
        assert!(!is_desktop_or_taskbar_root_class("syslistview32"));
        assert!(!is_desktop_or_taskbar_root_class("notepad"));
        assert!(!is_desktop_or_taskbar_root_class("edit"));
    }

    #[test]
    fn test_cursor_matches_and_client_point() {
        use crate::manifest::CursorKind;
        use windows::Win32::UI::WindowsAndMessaging::{
            IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZEWE, LoadCursorW,
        };
        let load = |id| unsafe { LoadCursorW(None, id) }.unwrap().0 as isize;
        let ibeam = load(IDC_IBEAM);
        let arrow = load(IDC_ARROW);
        let hand = load(IDC_HAND);
        let sizewe = load(IDC_SIZEWE);
        let allowed = [CursorKind::Ibeam, CursorKind::Arrow, CursorKind::Hidden];

        assert!(cursor_matches(0, &allowed));
        assert!(cursor_matches(ibeam, &allowed));
        assert!(cursor_matches(arrow, &allowed));
        assert!(!cursor_matches(hand, &allowed));
        assert!(!cursor_matches(sizewe, &allowed));
        assert!(!cursor_matches(0, &[CursorKind::Ibeam]));
        assert!(cursor_matches(999999, &[CursorKind::Custom]));
        assert!(!cursor_matches(ibeam, &[CursorKind::Custom]));
        assert!(!cursor_matches(arrow, &[CursorKind::Custom]));
        assert!(!is_client_point(
            HWND::default(),
            crate::types::Point::new(0, 0)
        ));
    }

    #[test]
    fn test_remember_woken_hwnd_dedups_and_evicts_fifo() {
        let mut cache = std::collections::VecDeque::new();
        assert!(!remember_woken_hwnd(&mut cache, 0, 3));
        assert!(remember_woken_hwnd(&mut cache, 10, 3));
        assert!(!remember_woken_hwnd(&mut cache, 10, 3));
        assert!(remember_woken_hwnd(&mut cache, 20, 3));
        assert!(remember_woken_hwnd(&mut cache, 30, 3));
        assert_eq!(cache.len(), 3);
        assert!(!remember_woken_hwnd(&mut cache, 20, 3));
        assert!(remember_woken_hwnd(&mut cache, 40, 3));
        assert_eq!(cache.iter().copied().collect::<Vec<_>>(), vec![20, 30, 40]);
        assert!(remember_woken_hwnd(&mut cache, 10, 3));
        assert_eq!(cache.iter().copied().collect::<Vec<_>>(), vec![30, 40, 10]);
    }
}
