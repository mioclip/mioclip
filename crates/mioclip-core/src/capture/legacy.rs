//! Legacy non-UIA Windows fallback: direct Win32 `Edit`/`RichEdit` selection read
//! via bounded `SendMessageTimeoutW` (no `ReadProcessMemory`, no clipboard touch) and
//! MSAA (`IAccessible`) role/state/password verification.

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Variant::{VARENUM, VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    AccessibleObjectFromPoint, AccessibleObjectFromWindow, IAccessible,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_GETTEXT,
    WM_GETTEXTLENGTH,
};
use windows::core::Interface;

use crate::types::Point;
use crate::win;

const WIN32_MSG_TIMEOUT_MS: u32 = 50;
const MAX_WIN32_TEXT_UTF16: usize = 131_072;

const EM_GETSEL: u32 = 0x00B0;
const EM_GETPASSWORDCHAR: u32 = 0x00D2;
const ES_PASSWORD: u32 = 0x0020;
const ES_READONLY: u32 = 0x0800;

const OBJID_CLIENT: u32 = 0xFFFF_FFFC;

const STATE_SYSTEM_UNAVAILABLE: u32 = 0x0000_0001;
const STATE_SYSTEM_READONLY: u32 = 0x0000_0040;
const STATE_SYSTEM_PROTECTED: u32 = 0x2000_0000;

const ROLE_SYSTEM_TITLEBAR: u32 = 0x01;
const ROLE_SYSTEM_MENUBAR: u32 = 0x02;
const ROLE_SYSTEM_SCROLLBAR: u32 = 0x03;
const ROLE_SYSTEM_GRIP: u32 = 0x04;
const ROLE_SYSTEM_MENUPOPUP: u32 = 0x0B;
const ROLE_SYSTEM_MENUITEM: u32 = 0x0C;
const ROLE_SYSTEM_SEPARATOR: u32 = 0x15;
const ROLE_SYSTEM_TOOLBAR: u32 = 0x16;
const ROLE_SYSTEM_STATUSBAR: u32 = 0x17;
const ROLE_SYSTEM_COLUMNHEADER: u32 = 0x19;
const ROLE_SYSTEM_ROWHEADER: u32 = 0x1A;
const ROLE_SYSTEM_PAGETAB: u32 = 0x25;
const ROLE_SYSTEM_GRAPHIC: u32 = 0x28;
const ROLE_SYSTEM_STATICTEXT: u32 = 0x29;
const ROLE_SYSTEM_TEXT: u32 = 0x2A;
const ROLE_SYSTEM_PUSHBUTTON: u32 = 0x2B;
const ROLE_SYSTEM_CHECKBUTTON: u32 = 0x2C;
const ROLE_SYSTEM_RADIOBUTTON: u32 = 0x2D;
const ROLE_SYSTEM_COMBOBOX: u32 = 0x2E;
const ROLE_SYSTEM_PROGRESSBAR: u32 = 0x30;
const ROLE_SYSTEM_SLIDER: u32 = 0x33;
const ROLE_SYSTEM_SPINBUTTON: u32 = 0x34;

/// Result of attempting a direct Win32 `Edit`/`RichEdit` selection read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Win32EditRead {
    Selected {
        text: String,
        is_editable: bool,
        class: String,
    },
    Protected {
        class: String,
    },
    NoSelection {
        is_editable: bool,
        class: String,
    },
    Unsupported,
}

/// Role/state verdict from MSAA (`IAccessible`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MsaaVerdict {
    Protected,
    EditableText,
    ReadOnly,
    NonTextChrome,
    Opaque,
}

/// Returns `true` for standard Win32, WinForms, and Delphi text control window classes
/// (lowercased) that safely honor `EM_GETSEL`, `EM_GETPASSWORDCHAR`, and `WM_GETTEXT`.
pub fn is_win32_text_control_class(class_lower: &str) -> bool {
    class_lower == "edit"
        || class_lower.starts_with("richedit")
        || class_lower.starts_with("windowsforms10.edit.")
        || class_lower.starts_with("windowsforms10.richedit")
        || matches!(
            class_lower,
            "tedit"
                | "tmemo"
                | "trichedit"
                | "tdbedit"
                | "tdbmemo"
                | "tunicodedit"
                | "tunicodememo"
        )
}

/// Returns `true` when `class_lower` identifies a `RichEdit` family control whose
/// `EM_GETSEL` offsets count `\r\n` line breaks as a single `\r` UTF-16 code unit.
pub fn is_richedit_class(class_lower: &str) -> bool {
    class_lower.contains("richedit")
}

/// Slices a UTF-16 buffer using Win32 `EM_GETSEL` offsets.
///
/// For `RichEdit` controls (`normalize_crlf_for_richedit = true`), `\r\n` pairs from
/// `WM_GETTEXT` are collapsed to `\r` before slicing so character offsets match 1:1,
/// and `\r` is normalized to `\n` in the returned string.
pub fn extract_utf16_selection(
    units: &[u16],
    start: u32,
    end: u32,
    normalize_crlf_for_richedit: bool,
) -> Option<String> {
    let (lo, hi) = if start <= end {
        (start as usize, end as usize)
    } else {
        (end as usize, start as usize)
    };
    if lo == hi {
        return None;
    }

    let text = if normalize_crlf_for_richedit {
        let mut norm = Vec::with_capacity(units.len());
        let mut i = 0;
        while i < units.len() {
            if units[i] == 0x000D && i + 1 < units.len() && units[i + 1] == 0x000A {
                norm.push(0x000D);
                i += 2;
            } else {
                norm.push(units[i]);
                i += 1;
            }
        }
        let s = lo.min(norm.len());
        let e = hi.min(norm.len());
        if s >= e {
            return None;
        }
        String::from_utf16_lossy(&norm[s..e]).replace('\r', "\n")
    } else {
        let s = lo.min(units.len());
        let e = hi.min(units.len());
        if s >= e {
            return None;
        }
        String::from_utf16_lossy(&units[s..e])
    };

    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Classifies an MSAA role/state pair into MioClip's capture/editability verdict.
pub fn classify_msaa_role_state(role: Option<u32>, state: u32) -> MsaaVerdict {
    if (state & STATE_SYSTEM_PROTECTED) != 0 {
        return MsaaVerdict::Protected;
    }
    if let Some(r) = role {
        if matches!(
            r,
            ROLE_SYSTEM_TITLEBAR
                | ROLE_SYSTEM_MENUBAR
                | ROLE_SYSTEM_SCROLLBAR
                | ROLE_SYSTEM_GRIP
                | ROLE_SYSTEM_MENUPOPUP
                | ROLE_SYSTEM_MENUITEM
                | ROLE_SYSTEM_SEPARATOR
                | ROLE_SYSTEM_TOOLBAR
                | ROLE_SYSTEM_STATUSBAR
                | ROLE_SYSTEM_COLUMNHEADER
                | ROLE_SYSTEM_ROWHEADER
                | ROLE_SYSTEM_PAGETAB
                | ROLE_SYSTEM_GRAPHIC
                | ROLE_SYSTEM_PUSHBUTTON
                | ROLE_SYSTEM_CHECKBUTTON
                | ROLE_SYSTEM_RADIOBUTTON
                | ROLE_SYSTEM_PROGRESSBAR
                | ROLE_SYSTEM_SLIDER
                | ROLE_SYSTEM_SPINBUTTON
        ) {
            return MsaaVerdict::NonTextChrome;
        }
        if r == ROLE_SYSTEM_STATICTEXT {
            return MsaaVerdict::ReadOnly;
        }
        if matches!(r, ROLE_SYSTEM_TEXT | ROLE_SYSTEM_COMBOBOX) {
            return if (state & (STATE_SYSTEM_READONLY | STATE_SYSTEM_UNAVAILABLE)) != 0 {
                MsaaVerdict::ReadOnly
            } else {
                MsaaVerdict::EditableText
            };
        }
    }
    if (state & STATE_SYSTEM_READONLY) != 0 {
        return MsaaVerdict::ReadOnly;
    }
    MsaaVerdict::Opaque
}

fn send_msg_timeout(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<usize> {
    let mut result = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            msg,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            WIN32_MSG_TIMEOUT_MS,
            Some(&mut result),
        )
    };
    (ok.0 != 0).then_some(result)
}

/// Fast editability check for classic Win32/WinForms/Delphi text controls without touching UIA.
/// Returns `Some(true)` for normal editable controls, `Some(false)` for read-only or password
/// controls, and `None` for non-text window classes (zero Win32 messages sent).
pub fn win32_text_control_editability(hwnd: HWND) -> Option<bool> {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return None;
    }
    let class = win::window_class_name(hwnd)?;
    if !is_win32_text_control_class(&class) {
        return None;
    }
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    if (style & ES_PASSWORD) != 0 {
        return Some(false);
    }
    if let Some(pw_char) = send_msg_timeout(hwnd, EM_GETPASSWORDCHAR, WPARAM(0), LPARAM(0))
        && pw_char != 0
    {
        return Some(false);
    }
    Some((style & ES_READONLY) == 0)
}

/// Fast password-box detector for Win32/WinForms/Delphi text controls.
/// Returns `Some(class_name)` when any valid candidate has `ES_PASSWORD` or `EM_GETPASSWORDCHAR != 0`.
pub fn is_win32_password_control(candidates: &[HWND]) -> Option<String> {
    for (idx, &hwnd) in candidates.iter().enumerate() {
        if hwnd.is_invalid() || hwnd.0.is_null() {
            continue;
        }
        if candidates[..idx].contains(&hwnd) {
            continue;
        }
        let Some(class) = win::window_class_name(hwnd) else {
            continue;
        };
        if !is_win32_text_control_class(&class) {
            continue;
        }
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        if (style & ES_PASSWORD) != 0 {
            return Some(class);
        }
        if let Some(pw_char) = send_msg_timeout(hwnd, EM_GETPASSWORDCHAR, WPARAM(0), LPARAM(0))
            && pw_char != 0
        {
            return Some(class);
        }
    }
    None
}

/// Reads the selected text from a classic Win32 `Edit`/`RichEdit`/WinForms/Delphi text control
/// using bounded `SendMessageTimeoutW`. Never touches the clipboard and never reads password fields.
pub fn read_win32_edit_selection(hwnd: HWND) -> Win32EditRead {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return Win32EditRead::Unsupported;
    }
    let Some(class) = win::window_class_name(hwnd) else {
        return Win32EditRead::Unsupported;
    };
    if !is_win32_text_control_class(&class) {
        return Win32EditRead::Unsupported;
    }

    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    if (style & ES_PASSWORD) != 0 {
        return Win32EditRead::Protected { class };
    }

    if let Some(pw_char) = send_msg_timeout(hwnd, EM_GETPASSWORDCHAR, WPARAM(0), LPARAM(0))
        && pw_char != 0
    {
        return Win32EditRead::Protected { class };
    }

    let is_editable = (style & ES_READONLY) == 0;

    let mut start: u32 = 0;
    let mut end: u32 = 0;
    let Some(packed) = send_msg_timeout(
        hwnd,
        EM_GETSEL,
        WPARAM((&mut start as *mut u32) as usize),
        LPARAM((&mut end as *mut u32) as isize),
    ) else {
        return Win32EditRead::Unsupported;
    };
    if start == 0 && end == 0 && packed != 0 {
        start = (packed & 0xFFFF) as u32;
        end = ((packed >> 16) & 0xFFFF) as u32;
    }
    if start == end {
        return Win32EditRead::NoSelection { is_editable, class };
    }

    let Some(len) = send_msg_timeout(hwnd, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0)) else {
        return Win32EditRead::NoSelection { is_editable, class };
    };
    if len == 0 || len > MAX_WIN32_TEXT_UTF16 {
        return Win32EditRead::NoSelection { is_editable, class };
    }

    let mut buf = vec![0u16; len + 1];
    let Some(copied) = send_msg_timeout(
        hwnd,
        WM_GETTEXT,
        WPARAM(buf.len()),
        LPARAM(buf.as_mut_ptr() as isize),
    ) else {
        return Win32EditRead::NoSelection { is_editable, class };
    };
    let slice_len = copied.min(buf.len());
    match extract_utf16_selection(&buf[..slice_len], start, end, is_richedit_class(&class)) {
        Some(text) => Win32EditRead::Selected {
            text,
            is_editable,
            class,
        },
        None => Win32EditRead::NoSelection { is_editable, class },
    }
}

/// Tries candidate HWNDs in priority order (deduplicating invalid/repeated handles).
/// Returns immediately on `Protected` or `Selected`.
pub fn try_capture_win32_edit(candidates: &[HWND]) -> Win32EditRead {
    let mut first_no_sel: Option<Win32EditRead> = None;
    for (idx, &hwnd) in candidates.iter().enumerate() {
        if hwnd.is_invalid() || hwnd.0.is_null() {
            continue;
        }
        if candidates[..idx].contains(&hwnd) {
            continue;
        }
        match read_win32_edit_selection(hwnd) {
            res @ (Win32EditRead::Protected { .. } | Win32EditRead::Selected { .. }) => return res,
            res @ Win32EditRead::NoSelection { .. } if first_no_sel.is_none() => {
                first_no_sel = Some(res);
            }
            _ => {}
        }
    }
    first_no_sel.unwrap_or(Win32EditRead::Unsupported)
}

fn variant_to_u32(v: &VARIANT) -> Option<u32> {
    let vt = unsafe { VARENUM(v.Anonymous.Anonymous.vt.0) };
    if vt == VT_I4 {
        let raw = unsafe { v.Anonymous.Anonymous.Anonymous.lVal };
        Some(raw as u32)
    } else {
        None
    }
}

fn classify_accessible(acc: &IAccessible, child: &VARIANT) -> MsaaVerdict {
    let role = unsafe { acc.get_accRole(child) }
        .ok()
        .and_then(|v| variant_to_u32(&v));
    let state = unsafe { acc.get_accState(child) }
        .ok()
        .and_then(|v| variant_to_u32(&v))
        .unwrap_or(0);
    classify_msaa_role_state(role, state)
}

/// Queries MSAA role/state at a screen point (`AccessibleObjectFromPoint`).
pub fn probe_msaa_at(point: Point) -> MsaaVerdict {
    let mut acc: Option<IAccessible> = None;
    let mut child = VARIANT::default();
    let ok = unsafe {
        AccessibleObjectFromPoint(
            POINT {
                x: point.x,
                y: point.y,
            },
            &mut acc,
            &mut child,
        )
    };
    if ok.is_err() {
        return MsaaVerdict::Opaque;
    }
    match acc {
        Some(acc) => classify_accessible(&acc, &child),
        None => MsaaVerdict::Opaque,
    }
}

/// Queries MSAA role/state for a specific Win32 control window (`AccessibleObjectFromWindow`).
pub fn probe_msaa_window(hwnd: HWND) -> MsaaVerdict {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return MsaaVerdict::Opaque;
    }
    let mut acc: Option<IAccessible> = None;
    let ok = unsafe {
        AccessibleObjectFromWindow(
            hwnd,
            OBJID_CLIENT,
            &IAccessible::IID,
            &mut acc as *mut _ as *mut _,
        )
    };
    if ok.is_err() {
        return MsaaVerdict::Opaque;
    }
    let child = VARIANT::from(0i32);
    match acc {
        Some(acc) => classify_accessible(&acc, &child),
        None => MsaaVerdict::Opaque,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WS_POPUP,
    };
    use windows::core::PCWSTR;

    const WM_SETTEXT: u32 = 0x000C;
    const EM_SETSEL: u32 = 0x00B1;
    const EM_SETPASSWORDCHAR: u32 = 0x00CC;
    const ES_MULTILINE: u32 = 0x0004;

    struct HiddenWindow(HWND);

    impl HiddenWindow {
        fn new(class: &str, style: u32) -> Self {
            let class_w: Vec<u16> = class.encode_utf16().chain(Some(0)).collect();
            let title_w: [u16; 1] = [0];
            let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(class_w.as_ptr()),
                    PCWSTR(title_w.as_ptr()),
                    WINDOW_STYLE(WS_POPUP.0 | style),
                    -2000,
                    -2000,
                    240,
                    48,
                    None,
                    None,
                    Some(hinst.into()),
                    None,
                )
            }
            .expect("create hidden Win32 control");
            Self(hwnd)
        }

        fn set_text(&self, text: &str) {
            let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            let ok = send_msg_timeout(
                self.0,
                WM_SETTEXT,
                WPARAM(0),
                LPARAM(wide.as_ptr() as isize),
            );
            assert!(ok.is_some(), "WM_SETTEXT timed out");
        }

        fn set_sel(&self, start: u32, end: u32) {
            let ok = send_msg_timeout(
                self.0,
                EM_SETSEL,
                WPARAM(start as usize),
                LPARAM(end as isize),
            );
            assert!(ok.is_some(), "EM_SETSEL timed out");
        }
    }

    impl Drop for HiddenWindow {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    #[test]
    fn class_whitelist_matches_win32_winforms_delphi_and_rejects_browsers() {
        for cls in [
            "edit",
            "richedit20w",
            "richedit50w",
            "richeditd2dpt",
            "windowsforms10.edit.app.0.141b42a_r6_ad1",
            "windowsforms10.richedit20w.app.0.141b42a_r6_ad1",
            "tedit",
            "tmemo",
            "trichedit",
        ] {
            assert!(is_win32_text_control_class(cls), "expected match: {cls}");
        }
        for cls in [
            "button",
            "scrollbar",
            "chrome_renderwidgethosthwnd",
            "mozillawindowclass",
            "directuihwnd",
            "scintilla",
        ] {
            assert!(!is_win32_text_control_class(cls), "unexpected match: {cls}");
        }
    }

    #[test]
    fn utf16_selection_handles_unicode_emoji_reversed_bounds_and_richedit_crlf() {
        let sample: Vec<u16> = "Hello 世界 🚀 MioClip".encode_utf16().collect();
        // "Hello " = 6 units; "世界 🚀" = 2 + 1 + 2 = 5 units (end = 11)
        assert_eq!(
            extract_utf16_selection(&sample, 6, 11, false).as_deref(),
            Some("世界 🚀")
        );
        // Reversed bounds
        assert_eq!(
            extract_utf16_selection(&sample, 11, 6, false).as_deref(),
            Some("世界 🚀")
        );
        // Empty selection
        assert_eq!(extract_utf16_selection(&sample, 4, 4, false), None);
        // Out-of-bounds clamp
        assert_eq!(
            extract_utf16_selection(&sample, 12, 999, false).as_deref(),
            Some("MioClip")
        );

        // RichEdit CRLF offset alignment: "Line1\r\n第二行 🚀\r\nLine3"
        // Internal RichEdit offsets: "Line1\r" = 6, "第二行 🚀" = 6 (3 CJK + space + 2-unit emoji) => [6..12]
        let re_units: Vec<u16> = "Line1\r\n第二行 🚀\r\nLine3".encode_utf16().collect();
        assert_eq!(
            extract_utf16_selection(&re_units, 6, 12, true).as_deref(),
            Some("第二行 🚀")
        );
        // Multi-line RichEdit selection preserves \n
        assert_eq!(
            extract_utf16_selection(&re_units, 0, 12, true).as_deref(),
            Some("Line1\n第二行 🚀")
        );
    }

    #[test]
    fn msaa_classification_prioritizes_protected_and_filters_chrome() {
        assert_eq!(
            classify_msaa_role_state(Some(ROLE_SYSTEM_TEXT), STATE_SYSTEM_PROTECTED),
            MsaaVerdict::Protected
        );
        assert_eq!(
            classify_msaa_role_state(Some(ROLE_SYSTEM_PUSHBUTTON), STATE_SYSTEM_PROTECTED),
            MsaaVerdict::Protected
        );
        assert_eq!(
            classify_msaa_role_state(Some(ROLE_SYSTEM_TEXT), 0),
            MsaaVerdict::EditableText
        );
        assert_eq!(
            classify_msaa_role_state(Some(ROLE_SYSTEM_TEXT), STATE_SYSTEM_READONLY),
            MsaaVerdict::ReadOnly
        );
        assert_eq!(
            classify_msaa_role_state(Some(ROLE_SYSTEM_STATICTEXT), 0),
            MsaaVerdict::ReadOnly
        );
        assert_eq!(
            classify_msaa_role_state(Some(ROLE_SYSTEM_PUSHBUTTON), 0),
            MsaaVerdict::NonTextChrome
        );
        assert_eq!(
            classify_msaa_role_state(Some(ROLE_SYSTEM_SCROLLBAR), 0),
            MsaaVerdict::NonTextChrome
        );
        assert_eq!(classify_msaa_role_state(None, 0), MsaaVerdict::Opaque);
    }

    #[test]
    fn real_win32_edit_normal_readonly_and_password_controls() {
        let edit = HiddenWindow::new("EDIT", 0);
        edit.set_text("Hello 世界 🚀 MioClip");
        edit.set_sel(6, 11);
        assert_eq!(
            read_win32_edit_selection(edit.0),
            Win32EditRead::Selected {
                text: "世界 🚀".into(),
                is_editable: true,
                class: "edit".into(),
            }
        );
        assert!(win::is_win32_edit_class(edit.0));

        // No selection fast path
        edit.set_sel(2, 2);
        assert_eq!(
            read_win32_edit_selection(edit.0),
            Win32EditRead::NoSelection {
                is_editable: true,
                class: "edit".into(),
            }
        );

        // Read-only Edit
        let ro = HiddenWindow::new("EDIT", ES_READONLY);
        ro.set_text("ReadOnly 只读文本");
        ro.set_sel(9, 13);
        assert_eq!(
            read_win32_edit_selection(ro.0),
            Win32EditRead::Selected {
                text: "只读文本".into(),
                is_editable: false,
                class: "edit".into(),
            }
        );
        assert!(!win::is_win32_edit_class(ro.0));

        // Password Edit via ES_PASSWORD style
        let pw = HiddenWindow::new("EDIT", ES_PASSWORD);
        pw.set_text("super-secret");
        pw.set_sel(0, 12);
        assert_eq!(
            read_win32_edit_selection(pw.0),
            Win32EditRead::Protected {
                class: "edit".into(),
            }
        );
        assert!(!win::is_win32_edit_class(pw.0));

        // Dynamic password char via EM_SETPASSWORDCHAR
        let dyn_pw = HiddenWindow::new("EDIT", 0);
        dyn_pw.set_text("hidden-token");
        let _ = send_msg_timeout(
            dyn_pw.0,
            EM_SETPASSWORDCHAR,
            WPARAM('*' as usize),
            LPARAM(0),
        );
        dyn_pw.set_sel(0, 12);
        assert_eq!(
            read_win32_edit_selection(dyn_pw.0),
            Win32EditRead::Protected {
                class: "edit".into(),
            }
        );
    }

    #[test]
    fn real_richedit50w_multiline_selection_has_zero_crlf_drift() {
        let dll: Vec<u16> = "Msftedit.dll".encode_utf16().chain(Some(0)).collect();
        let lib = unsafe { LoadLibraryW(PCWSTR(dll.as_ptr())) };
        assert!(lib.is_ok(), "Msftedit.dll should load on Windows");

        let re = HiddenWindow::new("RICHEDIT50W", ES_MULTILINE);
        re.set_text("Line1\r\n第二行 🚀\r\nLine3");
        re.set_sel(6, 12);
        assert_eq!(
            read_win32_edit_selection(re.0),
            Win32EditRead::Selected {
                text: "第二行 🚀".into(),
                is_editable: true,
                class: "richedit50w".into(),
            }
        );
    }

    #[test]
    fn real_msaa_window_verdicts_cover_edit_readonly_password_button_and_scrollbar() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let edit = HiddenWindow::new("EDIT", 0);
        let ro = HiddenWindow::new("EDIT", ES_READONLY);
        let pw = HiddenWindow::new("EDIT", ES_PASSWORD);
        let btn = HiddenWindow::new("BUTTON", 0);
        let sb = HiddenWindow::new("SCROLLBAR", 0);

        assert_eq!(probe_msaa_window(edit.0), MsaaVerdict::EditableText);
        assert_eq!(probe_msaa_window(ro.0), MsaaVerdict::ReadOnly);
        assert_eq!(probe_msaa_window(pw.0), MsaaVerdict::Protected);
        assert_eq!(probe_msaa_window(btn.0), MsaaVerdict::NonTextChrome);
        assert_eq!(probe_msaa_window(sb.0), MsaaVerdict::NonTextChrome);
    }

    #[test]
    fn ab_comparison_and_latency_budget() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let edit = HiddenWindow::new("EDIT", 0);
        edit.set_text("Hello 世界 🚀 MioClip");
        let ro = HiddenWindow::new("EDIT", ES_READONLY);
        ro.set_text("ReadOnly 只读文本");
        ro.set_sel(9, 13);
        let pw = HiddenWindow::new("EDIT", ES_PASSWORD);
        pw.set_text("secret123");
        pw.set_sel(0, 9);
        let btn = HiddenWindow::new("BUTTON", 0);
        let sb = HiddenWindow::new("SCROLLBAR", 0);

        let iters = 500u32;

        // 1. Non-Edit class fast reject (BUTTON)
        let t0 = Instant::now();
        for _ in 0..iters {
            assert_eq!(read_win32_edit_selection(btn.0), Win32EditRead::Unsupported);
        }
        let non_edit_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

        // 2. Win32 Edit no-selection fast path
        edit.set_sel(2, 2);
        let t1 = Instant::now();
        for _ in 0..iters {
            assert!(matches!(
                read_win32_edit_selection(edit.0),
                Win32EditRead::NoSelection { .. }
            ));
        }
        let no_sel_us = t1.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

        // 3. Win32 Edit active selection read
        edit.set_sel(6, 11);
        let t2 = Instant::now();
        for _ in 0..iters {
            assert!(matches!(
                read_win32_edit_selection(edit.0),
                Win32EditRead::Selected { .. }
            ));
        }
        let sel_us = t2.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

        // 4. MSAA window verdict probe
        let t3 = Instant::now();
        for _ in 0..iters {
            assert_eq!(probe_msaa_window(edit.0), MsaaVerdict::EditableText);
        }
        let msaa_us = t3.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

        println!("\n=== Item 8 A/B Comparison (Before vs After) ===");
        println!(
            "| Scenario                  | Before (A)                   | After (B)                                |"
        );
        println!(
            "|---------------------------|------------------------------|------------------------------------------|"
        );
        println!(
            "| Non-UIA Edit selection    | Falls back to Ctrl+C (~60ms) | Direct read, 0 clipboard ({sel_us:.1} us)      |"
        );
        println!(
            "| ReadOnly Edit selection   | Falls back to Ctrl+C (~60ms) | Direct read, editable=false              |"
        );
        println!(
            "| Password Edit (ES_PW)     | No ES_PASSWORD block         | Blocked immediately (Protected)          |"
        );
        println!(
            "| Button/ScrollBar (MSAA)   | Heuristic fallback           | Blocked as NonTextChrome ({msaa_us:.1} us)     |"
        );
        println!(
            "| Non-Edit fast reject      | N/A                          | {non_edit_us:.1} us avg (0 messages)               |"
        );
        println!(
            "| Edit no-selection path    | N/A                          | {no_sel_us:.1} us avg (skips WM_GETTEXT)          |"
        );
        println!(
            "| Modern UIA hit path       | UIA direct                   | UIA direct (+0.0 us, legacy not called)  |"
        );
        assert_eq!(probe_msaa_window(ro.0), MsaaVerdict::ReadOnly);
        assert_eq!(probe_msaa_window(pw.0), MsaaVerdict::Protected);
        assert_eq!(probe_msaa_window(btn.0), MsaaVerdict::NonTextChrome);
        assert_eq!(probe_msaa_window(sb.0), MsaaVerdict::NonTextChrome);

        assert!(
            non_edit_us < 50.0,
            "non-edit fast reject too slow: {non_edit_us:.2} us"
        );
        assert!(
            no_sel_us < 200.0,
            "edit no-selection path too slow: {no_sel_us:.2} us"
        );
        assert!(
            sel_us < 500.0,
            "edit active selection read too slow: {sel_us:.2} us"
        );
        assert!(
            msaa_us < 2_000.0,
            "msaa window probe too slow: {msaa_us:.2} us"
        );
    }

    #[test]
    #[ignore = "live WinForms A/B E2E test driven by MIOCLIP_AB_CONTROLS_JSON"]
    fn live_winforms_ab_e2e() {
        let json_path = std::env::var("MIOCLIP_AB_CONTROLS_JSON")
            .expect("set MIOCLIP_AB_CONTROLS_JSON to ab-controls.json");
        let raw = std::fs::read_to_string(&json_path).expect("read ab-controls.json");
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let controls: Vec<serde_json::Value> =
            serde_json::from_str(raw).expect("parse ab-controls.json");

        let uia = crate::capture::uia::UiaCapture::new().expect("init UIA");

        println!("\n=== LIVE WinForms A/B E2E (Clipboard Fallback OFF) ===");
        println!(
            "| Control            | Class | A (Before: UIA only)                          | B (After: UIA + Win32/MSAA)                              |"
        );
        println!(
            "|--------------------|-------|-----------------------------------------------|----------------------------------------------------------|"
        );

        for c in &controls {
            let name = c["name"].as_str().unwrap_or("");
            let hwnd = win::to_hwnd(c["hwnd"].as_i64().unwrap_or(0) as isize);
            let x = c["x"].as_i64().unwrap_or(0) as i32;
            let y = c["y"].as_i64().unwrap_or(0) as i32;
            let expected = c["expectedText"].as_str().unwrap_or("");
            let pt = Point::new(x, y);
            let cls = win::window_class_name(hwnd).unwrap_or_default();

            // Pipeline A (Before): UIA capture + old class check (no WinForms prefix, no ES_PASSWORD)
            let ta = Instant::now();
            let uia_att = uia.capture(pt);
            let uia_text = uia_att
                .outcome
                .as_ref()
                .map(|o| o.text.clone())
                .or_else(|| uia_att.text_only.clone());
            let old_class_edit = (cls == "edit" || cls.starts_with("richedit"))
                && ((unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32) & ES_READONLY) == 0;
            let a_ed = uia.point_editability(pt, true);
            let a_us = ta.elapsed().as_secs_f64() * 1_000_000.0;
            let a_summary = format!(
                "text={} oldEdit={} uiaEd={a_ed:?} ({a_us:.0}us)",
                uia_text
                    .as_deref()
                    .map(|t| format!("{t:?}"))
                    .unwrap_or_else(|| "NONE".into()),
                old_class_edit
            );

            // Pipeline B (After): matches real Engine::capture flow:
            //   1. Pre-UIA Win32 password check (never leaks "●●●●●●●●●●●"!)
            //   2. UIA capture (if hit, editability checks win32_text_control_editability before point_editability)
            //   3. Post-UIA Win32 direct read + MSAA role/state/password fallback
            let tb = Instant::now();
            let b_summary;
            let b_pw = is_win32_password_control(&[hwnd]);
            let b_win32 = if b_pw.is_none() {
                try_capture_win32_edit(&[hwnd])
            } else {
                Win32EditRead::Protected { class: cls.clone() }
            };
            let b_msaa_pt = probe_msaa_at(pt);
            let b_new_edit = win::is_win32_edit_class(hwnd);
            if let Some(pw_cls) = b_pw {
                let b_us = tb.elapsed().as_secs_f64() * 1_000_000.0;
                b_summary =
                    format!("BLOCKED(password:{pw_cls}) newEdit={b_new_edit} ({b_us:.0}us)");
                assert_eq!(name, "password_edit", "unexpected password block on {name}");
                assert!(
                    b_us < 50_000.0,
                    "password check too slow on {name}: {b_us:.0}us"
                );
            } else {
                let b_fast_ed = win32_text_control_editability(hwnd);
                let b_ed = match b_fast_ed {
                    Some(v) => v,
                    None => match b_msaa_pt {
                        MsaaVerdict::EditableText => true,
                        MsaaVerdict::ReadOnly
                        | MsaaVerdict::Protected
                        | MsaaVerdict::NonTextChrome => false,
                        MsaaVerdict::Opaque => false,
                    },
                };
                let b_us = tb.elapsed().as_secs_f64() * 1_000_000.0;
                b_summary = format!(
                    "win32={b_win32:?} fastEd={b_ed} msaaPt={b_msaa_pt:?} newEdit={b_new_edit} ({b_us:.0}us)"
                );
                match name {
                    "normal_edit" => {
                        assert!(
                            matches!(&b_win32, Win32EditRead::Selected { text, is_editable: true, .. } if text == expected),
                            "normal_edit mismatch: {b_win32:?}"
                        );
                        assert!(b_ed && b_new_edit, "normal_edit must be editable");
                    }
                    "readonly_edit" => {
                        assert!(
                            matches!(&b_win32, Win32EditRead::Selected { text, is_editable: false, .. } if text == expected),
                            "readonly_edit mismatch: {b_win32:?}"
                        );
                        assert!(!b_ed && !b_new_edit, "readonly_edit must not be editable");
                        assert!(
                            b_us < 500_000.0,
                            "readonly_edit must not stall in UIA: {b_us:.0}us"
                        );
                    }
                    "password_edit" => panic!("password_edit must be blocked before UIA!"),
                    "richedit_multiline" => {
                        assert!(
                            matches!(&b_win32, Win32EditRead::Selected { text, is_editable: true, .. } if text == expected),
                            "richedit_multiline mismatch: {b_win32:?}"
                        );
                        assert!(b_ed, "richedit_multiline must be editable");
                    }
                    "button" | "scrollbar" => {
                        assert_eq!(
                            b_win32,
                            Win32EditRead::Unsupported,
                            "{name} must be Unsupported by Win32 reader"
                        );
                        assert!(!b_ed && b_msaa_pt == MsaaVerdict::NonTextChrome);
                    }
                    _ => {}
                }
            }

            let cls_short = cls.split('.').nth(1).unwrap_or(&cls);
            println!("| {name:<18} | {cls_short:<5} | {a_summary:<45} | {b_summary:<56} |");
        }
    }
}
