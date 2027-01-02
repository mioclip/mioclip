//! Legacy non-UIA Windows fallback: direct Win32 `Edit`/`RichEdit` selection read
//! via bounded `SendMessageTimeoutW` (no `ReadProcessMemory`, no clipboard touch),
//! fail-closed 3-state password verification, explicit target ownership, and
//! timeout-isolated MSAA (`IAccessible`) role/state/password verification.

use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Variant::{VARENUM, VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    AccessibleObjectFromPoint, AccessibleObjectFromWindow, IAccessible,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetWindowLongW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_GETTEXT,
    WM_GETTEXTLENGTH,
};
use windows::core::Interface;

use crate::hook::gesture::TriggerKind;
use crate::types::Point;
use crate::win;

pub const WIN32_MSG_TIMEOUT_MS: u32 = 50;
pub const LEGACY_TOTAL_BUDGET_MS: u64 = 80;
pub const MSAA_TIMEOUT_MS: u64 = 50;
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

/// Fail-closed tri-state password status for a Win32 text control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordState {
    /// Confirmed neither `ES_PASSWORD` nor `EM_GETPASSWORDCHAR` is set.
    Clear,
    /// Confirmed password control (`ES_PASSWORD` or non-zero `EM_GETPASSWORDCHAR`).
    Protected,
    /// `EM_GETPASSWORDCHAR` timed out or failed; must NOT be treated as safe to read.
    Unknown,
}

/// Pure classifier combining window style bits and the `EM_GETPASSWORDCHAR` result.
pub fn classify_password_state(style: u32, pw_char_reply: Option<usize>) -> PasswordState {
    if (style & ES_PASSWORD) != 0 {
        return PasswordState::Protected;
    }
    match pw_char_reply {
        Some(0) => PasswordState::Clear,
        Some(_) => PasswordState::Protected,
        None => PasswordState::Unknown,
    }
}

/// Cached single-probe result for one Win32 text control inside a single capture call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Win32ControlProbe {
    pub hwnd: HWND,
    pub class: String,
    pub is_readonly: bool,
    pub password: PasswordState,
}

impl Win32ControlProbe {
    /// Returns `true` only when the control is confirmed non-password and non-readonly.
    pub fn is_editable(&self) -> bool {
        self.password == PasswordState::Clear && !self.is_readonly
    }
}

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

/// Pure inputs describing which Win32 control (if any) owns the current trigger gesture.
#[derive(Debug, Clone, Copy)]
pub struct Win32TargetInputs<H: Copy + Eq> {
    pub trigger_kind: TriggerKind,
    pub triggered_by_user: bool,
    pub drag_overshot_window: bool,
    pub start_hwnd: Option<H>,
    pub end_hwnd: Option<H>,
    pub focused_hwnd: Option<H>,
    pub start_is_text: bool,
    pub end_is_text: bool,
    pub start_is_ancestor_of_focused: bool,
    pub end_is_ancestor_of_focused: bool,
}

/// Selects the single Win32 text control that owns the gesture.
///
/// Crucially, pointer gestures NEVER unconditionally fall back to an unrelated sibling
/// `focused_hwnd` in the same top-level window — preventing stale selections in another
/// input box from popping up when the user drags across a custom canvas or button.
pub fn select_win32_target<H: Copy + Eq>(input: &Win32TargetInputs<H>) -> Option<H> {
    if input.triggered_by_user {
        return input
            .focused_hwnd
            .or_else(|| input.end_is_text.then_some(input.end_hwnd).flatten());
    }
    match input.trigger_kind {
        TriggerKind::Drag => {
            if input.drag_overshot_window {
                if input.start_is_text {
                    input.start_hwnd
                } else if input.start_is_ancestor_of_focused {
                    input.focused_hwnd
                } else {
                    None
                }
            } else if input.start_is_text {
                input.start_hwnd
            } else if input.end_is_text {
                input.end_hwnd
            } else if input.start_is_ancestor_of_focused || input.end_is_ancestor_of_focused {
                input.focused_hwnd
            } else {
                None
            }
        }
        TriggerKind::DoubleClick | TriggerKind::ShiftClick | TriggerKind::Hold => {
            if input.end_is_text {
                input.end_hwnd
            } else if input.end_is_ancestor_of_focused {
                input.focused_hwnd
            } else {
                None
            }
        }
    }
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
                // Coodesker 2.0 ATL-superclassed Explorer rename Edit control.
                | "_cls_xedit_"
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

fn send_msg_timeout(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    timeout_ms: u32,
) -> Option<usize> {
    if timeout_ms == 0 {
        return None;
    }
    let mut result = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            msg,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            timeout_ms,
            Some(&mut result),
        )
    };
    (ok.0 != 0).then_some(result)
}

fn remaining_ms(deadline: Instant) -> Option<u32> {
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return None;
    }
    Some(rem.as_millis().clamp(1, u128::from(WIN32_MSG_TIMEOUT_MS)) as u32)
}

fn hwnd_is_text_control(hwnd: HWND) -> bool {
    !hwnd.is_invalid()
        && !hwnd.0.is_null()
        && win::window_class_name(hwnd).is_some_and(|c| is_win32_text_control_class(&c))
}

/// Unified single-probe for a Win32/WinForms/Delphi text control.
/// Returns `None` for non-text window classes (zero Win32 messages sent).
pub fn probe_win32_control(hwnd: HWND, timeout_ms: u32) -> Option<Win32ControlProbe> {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return None;
    }
    let class = win::window_class_name(hwnd)?;
    if !is_win32_text_control_class(&class) {
        return None;
    }
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    let pw_reply = if (style & ES_PASSWORD) != 0 {
        None
    } else {
        send_msg_timeout(hwnd, EM_GETPASSWORDCHAR, WPARAM(0), LPARAM(0), timeout_ms)
    };
    let password = classify_password_state(style, pw_reply);
    Some(Win32ControlProbe {
        hwnd,
        class,
        is_readonly: (style & ES_READONLY) != 0,
        password,
    })
}

/// Resolves the single owning Win32 text control for a gesture and probes it once.
#[allow(clippy::too_many_arguments)]
pub fn resolve_win32_target_probe(
    root_hwnd: HWND,
    trigger_kind: TriggerKind,
    triggered_by_user: bool,
    drag_overshot_window: bool,
    start_hwnd: HWND,
    end_hwnd: HWND,
    focused_hwnd: Option<HWND>,
    timeout_ms: u32,
) -> Option<Win32ControlProbe> {
    let valid_same_root = |h: HWND| {
        (!h.is_invalid() && !h.0.is_null() && win::same_root_window(h, root_hwnd)).then_some(h)
    };
    let start = valid_same_root(start_hwnd);
    let end = valid_same_root(end_hwnd);
    let focused = focused_hwnd.and_then(valid_same_root);
    let start_is_text = start.is_some_and(hwnd_is_text_control);
    let end_is_text = end.is_some_and(hwnd_is_text_control);
    let start_is_ancestor_of_focused = matches!(
        (start, focused),
        (Some(s), Some(f)) if s != f && win::is_child_window(s, f)
    );
    let end_is_ancestor_of_focused = matches!(
        (end, focused),
        (Some(e), Some(f)) if e != f && win::is_child_window(e, f)
    );

    let target = select_win32_target(&Win32TargetInputs {
        trigger_kind,
        triggered_by_user,
        drag_overshot_window,
        start_hwnd: start,
        end_hwnd: end,
        focused_hwnd: focused,
        start_is_text,
        end_is_text,
        start_is_ancestor_of_focused,
        end_is_ancestor_of_focused,
    })?;
    probe_win32_control(target, timeout_ms)
}

/// Fast fail-closed editability check for classic Win32/WinForms/Delphi text controls.
/// Returns `Some(true)` only when confirmed non-password and non-readonly, `Some(false)` for
/// read-only/password/timed-out text controls, and `None` for non-text window classes.
pub fn win32_text_control_editability(hwnd: HWND) -> Option<bool> {
    probe_win32_control(hwnd, WIN32_MSG_TIMEOUT_MS).map(|p| p.is_editable())
}

/// Reads the selected text using an already-completed [`Win32ControlProbe`] and a total
/// time budget. Never touches the clipboard and fails closed when `password != Clear`.
pub fn read_win32_edit_selection_from_probe(
    probe: &Win32ControlProbe,
    budget: Duration,
) -> Win32EditRead {
    match probe.password {
        PasswordState::Protected => {
            return Win32EditRead::Protected {
                class: probe.class.clone(),
            };
        }
        PasswordState::Unknown => {
            return Win32EditRead::Unsupported;
        }
        PasswordState::Clear => {}
    }

    let deadline = Instant::now() + budget;
    let is_editable = !probe.is_readonly;
    let mut start: u32 = 0;
    let mut end: u32 = 0;
    let Some(t_sel) = remaining_ms(deadline) else {
        return Win32EditRead::NoSelection {
            is_editable,
            class: probe.class.clone(),
        };
    };
    let Some(packed) = send_msg_timeout(
        probe.hwnd,
        EM_GETSEL,
        WPARAM((&mut start as *mut u32) as usize),
        LPARAM((&mut end as *mut u32) as isize),
        t_sel,
    ) else {
        return Win32EditRead::Unsupported;
    };
    if start == 0 && end == 0 && packed != 0 {
        start = (packed & 0xFFFF) as u32;
        end = ((packed >> 16) & 0xFFFF) as u32;
    }
    if start == end {
        return Win32EditRead::NoSelection {
            is_editable,
            class: probe.class.clone(),
        };
    }

    let Some(t_len) = remaining_ms(deadline) else {
        return Win32EditRead::NoSelection {
            is_editable,
            class: probe.class.clone(),
        };
    };
    let Some(len) = send_msg_timeout(probe.hwnd, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0), t_len)
    else {
        return Win32EditRead::NoSelection {
            is_editable,
            class: probe.class.clone(),
        };
    };
    if len == 0 || len > MAX_WIN32_TEXT_UTF16 {
        return Win32EditRead::NoSelection {
            is_editable,
            class: probe.class.clone(),
        };
    }

    let Some(t_get) = remaining_ms(deadline) else {
        return Win32EditRead::NoSelection {
            is_editable,
            class: probe.class.clone(),
        };
    };
    let mut buf = vec![0u16; len + 1];
    let Some(copied) = send_msg_timeout(
        probe.hwnd,
        WM_GETTEXT,
        WPARAM(buf.len()),
        LPARAM(buf.as_mut_ptr() as isize),
        t_get,
    ) else {
        return Win32EditRead::NoSelection {
            is_editable,
            class: probe.class.clone(),
        };
    };
    let slice_len = copied.min(buf.len());
    match extract_utf16_selection(
        &buf[..slice_len],
        start,
        end,
        is_richedit_class(&probe.class),
    ) {
        Some(text) => Win32EditRead::Selected {
            text,
            is_editable,
            class: probe.class.clone(),
        },
        None => Win32EditRead::NoSelection {
            is_editable,
            class: probe.class.clone(),
        },
    }
}

/// Convenience helper probing and reading one Win32 text control with default budgets.
pub fn read_win32_edit_selection(hwnd: HWND) -> Win32EditRead {
    let Some(probe) = probe_win32_control(hwnd, WIN32_MSG_TIMEOUT_MS) else {
        return Win32EditRead::Unsupported;
    };
    read_win32_edit_selection_from_probe(&probe, Duration::from_millis(LEGACY_TOTAL_BUDGET_MS))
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

fn probe_msaa_at_raw(point: Point) -> MsaaVerdict {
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

struct TimeoutWorker<Req: Send + 'static, Resp: Send + 'static> {
    tx: mpsc::SyncSender<(Req, mpsc::SyncSender<Resp>)>,
}

impl<Req: Send + 'static, Resp: Send + 'static> TimeoutWorker<Req, Resp> {
    fn spawn<F>(name: &str, mut init: impl FnMut() + Send + 'static, mut handler: F) -> Self
    where
        F: FnMut(Req) -> Resp + Send + 'static,
    {
        let (tx, rx) = mpsc::sync_channel::<(Req, mpsc::SyncSender<Resp>)>(1);
        let _ = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                init();
                while let Ok((req, reply_tx)) = rx.recv() {
                    let resp = handler(req);
                    let _ = reply_tx.send(resp);
                }
            });
        Self { tx }
    }

    fn call(&self, req: Req, timeout: Duration) -> Option<Resp> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if self.tx.try_send((req, reply_tx)).is_err() {
            return None;
        }
        reply_rx.recv_timeout(timeout).ok()
    }
}

fn msaa_worker() -> &'static TimeoutWorker<Point, MsaaVerdict> {
    static WORKER: OnceLock<TimeoutWorker<Point, MsaaVerdict>> = OnceLock::new();
    WORKER.get_or_init(|| {
        TimeoutWorker::spawn(
            "mioclip-msaa",
            || {
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            },
            probe_msaa_at_raw,
        )
    })
}

/// Queries MSAA role/state at `point` on a persistent STA worker with strict timeout isolation.
/// Returns `(verdict, elapsed_ms)`. If the worker is still blocked on a hung provider, returns
/// `(MsaaVerdict::Opaque, 0)` immediately so subsequent captures are never stalled.
pub fn probe_msaa_at_timeout(point: Point, timeout: Duration) -> (MsaaVerdict, u64) {
    let started = Instant::now();
    match msaa_worker().call(point, timeout) {
        Some(verdict) => (verdict, started.elapsed().as_millis() as u64),
        None => {
            let elapsed_ms = started.elapsed().as_millis() as u64;
            tracing::debug!(
                elapsed_ms,
                timeout_ms = timeout.as_millis() as u64,
                "MSAA probe timed out or worker busy; degrading to Opaque"
            );
            (MsaaVerdict::Opaque, elapsed_ms)
        }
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
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WS_CHILD, WS_POPUP,
        WS_VISIBLE,
    };
    use windows::core::PCWSTR;

    const WM_SETTEXT: u32 = 0x000C;
    const EM_SETSEL: u32 = 0x00B1;
    const EM_SETPASSWORDCHAR: u32 = 0x00CC;
    const ES_MULTILINE: u32 = 0x0004;

    struct HiddenWindow(HWND);

    impl HiddenWindow {
        fn new(class: &str, style: u32) -> Self {
            Self::with_parent(None, class, WS_POPUP.0 | style)
        }

        fn with_parent(parent: Option<HWND>, class: &str, style: u32) -> Self {
            let class_w: Vec<u16> = class.encode_utf16().chain(Some(0)).collect();
            let title_w: [u16; 1] = [0];
            let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(class_w.as_ptr()),
                    PCWSTR(title_w.as_ptr()),
                    WINDOW_STYLE(style),
                    -2000,
                    -2000,
                    240,
                    48,
                    parent,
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
                WIN32_MSG_TIMEOUT_MS,
            );
            assert!(ok.is_some(), "WM_SETTEXT timed out");
        }

        fn set_sel(&self, start: u32, end: u32) {
            let ok = send_msg_timeout(
                self.0,
                EM_SETSEL,
                WPARAM(start as usize),
                LPARAM(end as isize),
                WIN32_MSG_TIMEOUT_MS,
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
            "_cls_xedit_",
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
    fn password_state_fails_closed_on_timeout() {
        assert_eq!(
            classify_password_state(ES_PASSWORD, Some(0)),
            PasswordState::Protected
        );
        assert_eq!(
            classify_password_state(ES_PASSWORD, None),
            PasswordState::Protected
        );
        assert_eq!(
            classify_password_state(0, Some('*' as usize)),
            PasswordState::Protected
        );
        assert_eq!(classify_password_state(0, Some(0)), PasswordState::Clear);
        assert_eq!(classify_password_state(0, None), PasswordState::Unknown);

        let dummy = Win32ControlProbe {
            hwnd: HWND::default(),
            class: "edit".into(),
            is_readonly: false,
            password: PasswordState::Unknown,
        };
        assert!(!dummy.is_editable());
        assert_eq!(
            read_win32_edit_selection_from_probe(&dummy, Duration::from_millis(20)),
            Win32EditRead::Unsupported
        );
    }

    #[test]
    fn win32_target_ownership_prevents_cross_control_stale_selection() {
        // Sibling drag on non-text area B while Edit A holds focus: MUST return None.
        let sibling_drag = Win32TargetInputs {
            trigger_kind: TriggerKind::Drag,
            triggered_by_user: false,
            drag_overshot_window: false,
            start_hwnd: Some(2),
            end_hwnd: Some(2),
            focused_hwnd: Some(1),
            start_is_text: false,
            end_is_text: false,
            start_is_ancestor_of_focused: false,
            end_is_ancestor_of_focused: false,
        };
        assert_eq!(select_win32_target(&sibling_drag), None);

        // Double-click on non-text sibling B while Edit A holds focus: MUST return None.
        let sibling_dbl = Win32TargetInputs {
            trigger_kind: TriggerKind::DoubleClick,
            ..sibling_drag
        };
        assert_eq!(select_win32_target(&sibling_dbl), None);

        // Drag starting inside Edit A and ending on sibling B: picks Edit A.
        let drag_from_a = Win32TargetInputs {
            trigger_kind: TriggerKind::Drag,
            triggered_by_user: false,
            drag_overshot_window: false,
            start_hwnd: Some(1),
            end_hwnd: Some(2),
            focused_hwnd: Some(1),
            start_is_text: true,
            end_is_text: false,
            start_is_ancestor_of_focused: false,
            end_is_ancestor_of_focused: false,
        };
        assert_eq!(select_win32_target(&drag_from_a), Some(1));

        // Drag overshot outside window starting in Edit A: picks Edit A.
        let overshoot = Win32TargetInputs {
            drag_overshot_window: true,
            end_hwnd: Some(99),
            ..drag_from_a
        };
        assert_eq!(select_win32_target(&overshoot), Some(1));

        // Hotkey while mouse hovers over sibling Edit B: prefers focused Edit A.
        let hotkey = Win32TargetInputs {
            trigger_kind: TriggerKind::Drag,
            triggered_by_user: true,
            drag_overshot_window: false,
            start_hwnd: Some(2),
            end_hwnd: Some(2),
            focused_hwnd: Some(1),
            start_is_text: true,
            end_is_text: true,
            start_is_ancestor_of_focused: false,
            end_is_ancestor_of_focused: false,
        };
        assert_eq!(select_win32_target(&hotkey), Some(1));

        // Pointer hits a wrapper container that is an ancestor of focused Edit A: picks Edit A.
        let wrapper_hit = Win32TargetInputs {
            trigger_kind: TriggerKind::Drag,
            triggered_by_user: false,
            drag_overshot_window: false,
            start_hwnd: Some(10),
            end_hwnd: Some(10),
            focused_hwnd: Some(1),
            start_is_text: false,
            end_is_text: false,
            start_is_ancestor_of_focused: true,
            end_is_ancestor_of_focused: true,
        };
        assert_eq!(select_win32_target(&wrapper_hit), Some(1));
    }

    #[test]
    fn real_sibling_controls_do_not_leak_stale_selection_across_boxes() {
        let parent = HiddenWindow::new("STATIC", 0);
        let edit_a = HiddenWindow::with_parent(Some(parent.0), "EDIT", WS_CHILD.0 | WS_VISIBLE.0);
        let btn_b = HiddenWindow::with_parent(Some(parent.0), "BUTTON", WS_CHILD.0 | WS_VISIBLE.0);
        edit_a.set_text("Old stale selection");
        edit_a.set_sel(4, 9);

        let probe = resolve_win32_target_probe(
            parent.0,
            TriggerKind::Drag,
            false,
            false,
            btn_b.0,
            btn_b.0,
            Some(edit_a.0),
            WIN32_MSG_TIMEOUT_MS,
        );
        assert!(
            probe.is_none(),
            "dragging sibling button must not read focused edit A: {probe:?}"
        );

        let hk_probe = resolve_win32_target_probe(
            parent.0,
            TriggerKind::Drag,
            true,
            false,
            btn_b.0,
            btn_b.0,
            Some(edit_a.0),
            WIN32_MSG_TIMEOUT_MS,
        );
        assert_eq!(hk_probe.as_ref().map(|p| p.hwnd), Some(edit_a.0));
        assert!(matches!(
            read_win32_edit_selection_from_probe(
                hk_probe.as_ref().unwrap(),
                Duration::from_millis(LEGACY_TOTAL_BUDGET_MS)
            ),
            Win32EditRead::Selected { text, .. } if text == "stale"
        ));
    }

    #[test]
    fn msaa_timeout_isolation_degrades_quickly_when_provider_stalls() {
        let worker = TimeoutWorker::spawn(
            "mioclip-msaa-test",
            || {},
            |delay_ms: u64| {
                std::thread::sleep(Duration::from_millis(delay_ms));
                MsaaVerdict::EditableText
            },
        );
        let t0 = Instant::now();
        assert_eq!(worker.call(300, Duration::from_millis(40)), None);
        let first_ms = t0.elapsed().as_millis();
        assert!(
            first_ms < 100,
            "stalled worker call took too long: {first_ms}ms"
        );

        // While the worker is still stalled, the next call fails fast instead of queueing.
        let t1 = Instant::now();
        assert_eq!(worker.call(10, Duration::from_millis(40)), None);
        let second_ms = t1.elapsed().as_millis();
        assert!(
            second_ms < 80,
            "queued call during stall took too long: {second_ms}ms"
        );
    }

    #[test]
    fn utf16_selection_handles_unicode_emoji_reversed_bounds_and_richedit_crlf() {
        let sample: Vec<u16> = "Hello 世界 🚀 MioClip".encode_utf16().collect();
        assert_eq!(
            extract_utf16_selection(&sample, 6, 11, false).as_deref(),
            Some("世界 🚀")
        );
        assert_eq!(
            extract_utf16_selection(&sample, 11, 6, false).as_deref(),
            Some("世界 🚀")
        );
        assert_eq!(extract_utf16_selection(&sample, 4, 4, false), None);
        assert_eq!(
            extract_utf16_selection(&sample, 12, 999, false).as_deref(),
            Some("MioClip")
        );

        let re_units: Vec<u16> = "Line1\r\n第二行 🚀\r\nLine3".encode_utf16().collect();
        assert_eq!(
            extract_utf16_selection(&re_units, 6, 12, true).as_deref(),
            Some("第二行 🚀")
        );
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

        edit.set_sel(2, 2);
        assert_eq!(
            read_win32_edit_selection(edit.0),
            Win32EditRead::NoSelection {
                is_editable: true,
                class: "edit".into(),
            }
        );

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

        let dyn_pw = HiddenWindow::new("EDIT", 0);
        dyn_pw.set_text("hidden-token");
        let _ = send_msg_timeout(
            dyn_pw.0,
            EM_SETPASSWORDCHAR,
            WPARAM('*' as usize),
            LPARAM(0),
            WIN32_MSG_TIMEOUT_MS,
        );
        dyn_pw.set_sel(0, 12);
        assert_eq!(
            read_win32_edit_selection(dyn_pw.0),
            Win32EditRead::Protected {
                class: "edit".into(),
            }
        );
        assert!(!win::is_win32_edit_class(dyn_pw.0));
        assert!(!win::is_win32_edit_only(dyn_pw.0));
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

        // Measure actual pre-UIA non-Edit check overhead (GetClassNameW fast-reject).
        let t_pre = Instant::now();
        for _ in 0..iters {
            assert!(
                resolve_win32_target_probe(
                    btn.0,
                    TriggerKind::Drag,
                    false,
                    false,
                    btn.0,
                    btn.0,
                    None,
                    WIN32_MSG_TIMEOUT_MS
                )
                .is_none()
            );
        }
        let pre_uia_non_edit_us = t_pre.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

        // Non-Edit class fast reject
        let t0 = Instant::now();
        for _ in 0..iters {
            assert_eq!(read_win32_edit_selection(btn.0), Win32EditRead::Unsupported);
        }
        let non_edit_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

        // Win32 Edit no-selection fast path
        edit.set_sel(2, 2);
        let t1 = Instant::now();
        for _ in 0..iters {
            assert!(matches!(
                read_win32_edit_selection(edit.0),
                Win32EditRead::NoSelection { .. }
            ));
        }
        let no_sel_us = t1.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

        // Win32 Edit active selection read
        edit.set_sel(6, 11);
        let t2 = Instant::now();
        for _ in 0..iters {
            assert!(matches!(
                read_win32_edit_selection(edit.0),
                Win32EditRead::Selected { .. }
            ));
        }
        let sel_us = t2.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

        // MSAA window verdict probe
        let t3 = Instant::now();
        for _ in 0..iters {
            assert_eq!(probe_msaa_window(edit.0), MsaaVerdict::EditableText);
        }
        let msaa_us = t3.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

        println!("\n=== Item 8 Latency Measurements (500 iters avg) ===");
        println!("Pre-UIA non-Edit target check : {pre_uia_non_edit_us:.1} us");
        println!("Non-Edit fast reject          : {non_edit_us:.1} us");
        println!("Edit no-selection path        : {no_sel_us:.1} us");
        println!("Edit active selection read    : {sel_us:.1} us");
        println!("MSAA window verdict probe     : {msaa_us:.1} us");
        assert_eq!(probe_msaa_window(ro.0), MsaaVerdict::ReadOnly);
        assert_eq!(probe_msaa_window(pw.0), MsaaVerdict::Protected);
        assert_eq!(probe_msaa_window(btn.0), MsaaVerdict::NonTextChrome);
        assert_eq!(probe_msaa_window(sb.0), MsaaVerdict::NonTextChrome);

        assert!(
            pre_uia_non_edit_us < 80.0,
            "pre-UIA non-edit check too slow: {pre_uia_non_edit_us:.2} us"
        );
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
    #[ignore = "live WinForms Engine::capture A/B E2E test driven by MIOCLIP_AB_CONTROLS_JSON"]
    fn live_winforms_ab_e2e() {
        use crate::capture::Engine;
        use crate::hook::gesture::Trigger;
        use crate::types::PosLevel;

        let json_path = std::env::var("MIOCLIP_AB_CONTROLS_JSON")
            .expect("set MIOCLIP_AB_CONTROLS_JSON to ab-controls.json");
        let raw = std::fs::read_to_string(&json_path).expect("read ab-controls.json");
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let controls: Vec<serde_json::Value> =
            serde_json::from_str(raw).expect("parse ab-controls.json");

        let mut engine = Engine::new();
        engine.set_clipboard_enabled(false);
        let uia = crate::capture::uia::UiaCapture::new().expect("init UIA");

        println!("\n=== LIVE WinForms Real Engine::capture A/B E2E (Clipboard OFF) ===");
        for c in &controls {
            let name = c["name"].as_str().unwrap_or("");
            let hwnd = win::to_hwnd(c["hwnd"].as_i64().unwrap_or(0) as isize);
            let x = c["x"].as_i64().unwrap_or(0) as i32;
            let y = c["y"].as_i64().unwrap_or(0) as i32;
            let expected = c["expectedText"].as_str().unwrap_or("");
            let pt = Point::new(x, y);

            // Split baseline UIA timings (capture vs point_editability).
            let t_cap = Instant::now();
            let uia_att = uia.capture(pt);
            let uia_cap_ms = t_cap.elapsed().as_secs_f64() * 1000.0;
            let t_ed = Instant::now();
            let uia_ed = uia.point_editability(pt, true);
            let uia_ed_ms = t_ed.elapsed().as_secs_f64() * 1000.0;

            let trigger = Trigger {
                kind: TriggerKind::Drag,
                hwnd: hwnd.0 as isize,
                mouse_start: pt,
                mouse_end: pt,
                fallback_pos_level: PosLevel::MouseSingle,
                down_cursor: 0,
                up_cursor: 0,
                saw_ibeam: false,
                release_ms: 0,
                clipboard_sequence: 0,
            };
            let t_eng = Instant::now();
            let eng_res = engine.capture(&trigger, false);
            let eng_ms = t_eng.elapsed().as_secs_f64() * 1000.0;

            println!(
                "[{name:<18}] UIA(cap={uia_cap_ms:.1}ms, ed={uia_ed_ms:.1}ms -> {uia_ed:?}, pw={}) | Engine::capture({eng_ms:.1}ms) -> {:?}",
                uia_att.is_password,
                eng_res.as_ref().map(|s| (&s.text, s.is_editable, s.method))
            );

            match name {
                "normal_edit" => {
                    let s = eng_res.expect("normal_edit must capture");
                    assert_eq!(s.text, expected);
                    assert!(s.is_editable);
                }
                "readonly_edit" => {
                    let s = eng_res.expect("readonly_edit must capture");
                    assert_eq!(s.text, expected);
                    assert!(!s.is_editable);
                }
                "password_edit" => {
                    assert!(
                        eng_res.is_none(),
                        "password_edit must be blocked in Engine::capture: {eng_res:?}"
                    );
                }
                "richedit_multiline" => {
                    let s = eng_res.expect("richedit_multiline must capture");
                    assert_eq!(s.text, expected);
                    assert!(s.is_editable);
                }
                "button" | "scrollbar" => {
                    assert!(
                        eng_res.is_none(),
                        "{name} must not capture stale focus selection: {eng_res:?}"
                    );
                }
                _ => {}
            }
        }
    }
}
