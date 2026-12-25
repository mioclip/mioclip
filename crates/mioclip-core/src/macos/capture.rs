//! macOS selection capture engine: `AXUIElement` first, then `NSPasteboard` fallback.

#[path = "clipboard.rs"]
pub mod clipboard;
#[path = "../capture/text.rs"]
pub mod text;

use std::ptr;
use std::sync::Arc;
use std::time::Duration;

use crate::hook::gesture::{Trigger, TriggerKind};
use crate::macos::ffi::{
    AXTextMarkerRangeCopyEndMarker, AXTextMarkerRangeCopyStartMarker, AXTextMarkerRangeCreate,
    AXTextMarkerRef, AXUIElementCopyParameterizedAttributeValue, AXUIElementCreateApplication,
    AXUIElementCreateSystemWide, AXUIElementIsAttributeSettable, AXValueCreate, AXValueGetValue,
    CFArrayGetCount, CFArrayGetTypeID, CFArrayGetValueAtIndex, CFGetTypeID, CFRange, CFRetain,
    CFStringCreateWithSubstring, CFStringGetLength, CFStringGetTypeID, CFTypeRef, CGRect, CfGuard,
    IsSecureEventInputEnabled, K_AX_ERROR_SUCCESS, K_AX_VALUE_CFRANGE_TYPE, K_AX_VALUE_CGRECT_TYPE,
    ax_copy_attr, ax_copy_bool, ax_copy_string, cf_string, cf_to_string, cf_to_string_or_number,
};
use crate::manifest::CompiledRules;
use crate::types::{CaptureMethod, Place, Point, PosLevel, Selection};
use crate::win;

pub struct Engine {
    clipboard_enabled: bool,
    rules: Arc<CompiledRules>,
}

impl Engine {
    pub fn new() -> Self {
        Self {
            clipboard_enabled: false,
            rules: Arc::new(CompiledRules::default()),
        }
    }

    pub fn set_clipboard_enabled(&mut self, enabled: bool) {
        self.clipboard_enabled = enabled;
    }

    pub fn set_app_rules(&mut self, rules: Vec<crate::rules::AppRule>) {
        self.rules = Arc::new(CompiledRules::from_local(&rules, &[]));
    }

    pub fn set_compiled_rules(&mut self, rules: Arc<CompiledRules>) {
        self.rules = rules;
    }

    pub fn capture(&self, trigger: &Trigger, triggered_by_user: bool) -> Option<Selection> {
        let trigger_hwnd = win::to_hwnd(trigger.hwnd);
        if !triggered_by_user && win::is_current_process_window(trigger_hwnd) {
            tracing::debug!("gesture inside MioClip's own window; ignoring");
            return None;
        }
        let mut hwnd = win::foreground_window()?;
        if !triggered_by_user && win::is_current_process_window(hwnd) {
            // Right after dragging directly from MioClip onto another app's window, macOS
            // may momentarily still report MioClip as frontmost before activation settles.
            if trigger.hwnd != 0 && !win::is_current_process_window(trigger_hwnd) {
                for _ in 0..4 {
                    std::thread::sleep(Duration::from_millis(10));
                    if let Some(next) = win::foreground_window()
                        && !win::is_current_process_window(next)
                    {
                        hwnd = next;
                        break;
                    }
                }
            }
            if win::is_current_process_window(hwnd) {
                tracing::debug!("gesture inside MioClip's own window; ignoring");
                return None;
            }
        }

        let process = win::process_name(hwnd).unwrap_or_default();
        let fg_snap = win::window_snapshot(hwnd, Some(&process));
        let profile = self
            .rules
            .resolve_capture_profile(&fg_snap, None, None, None, None);

        win::wake_chromium_uia(hwnd);

        let is_ibeam =
            win::is_cursor_ibeam(trigger.down_cursor) || win::is_cursor_ibeam(trigger.up_cursor);

        if !triggered_by_user && profile.is_trigger_disabled(trigger.kind) {
            tracing::debug!(
                process = %process,
                kind = ?trigger.kind,
                "gesture trigger suppressed by rule"
            );
            return None;
        }

        if profile.mode == Some(crate::rules::AppCaptureMode::Disabled) && !triggered_by_user {
            tracing::info!(process = %process, "selection suppressed by disabled app rule");
            return None;
        }

        let rule_prefer_place = match profile.prefer_place {
            crate::manifest::BarPlacePolicy::Below => Some(Place::Below),
            crate::manifest::BarPlacePolicy::Above => Some(Place::Above),
            _ => None,
        };

        let pid = hwnd.0 as i32;
        if unsafe { IsSecureEventInputEnabled() } {
            tracing::debug!(
                process = %process,
                "capture skipped: macOS Secure Event Input is enabled"
            );
            return None;
        }
        if let Some(focused) = ax_focused_element(pid)
            && ax_is_secure_element(focused.as_ptr().cast_mut())
        {
            tracing::debug!(
                process = %process,
                "capture skipped: focused element is AXSecureTextField"
            );
            return None;
        }
        if trigger.kind == TriggerKind::Hold {
            let is_editable = match profile.editable {
                crate::manifest::EditablePolicy::Never => false,
                crate::manifest::EditablePolicy::Always => true,
                _ => ax_focused_element(pid)
                    .is_some_and(|el| ax_element_is_editable(el.as_ptr().cast_mut())),
            };
            if !is_editable {
                tracing::debug!(
                    process = %process,
                    "Hold gesture on non-editable area; silently ignoring"
                );
                return None;
            }
            let prefer_place = macos_prefer_place(
                rule_prefer_place,
                PosLevel::MouseSingle,
                None,
                trigger.mouse_start,
                trigger.mouse_end,
            );
            return Some(Selection {
                text: String::new(),
                html: None,
                deferred: false,
                method: CaptureMethod::None,
                pos_level: PosLevel::MouseSingle,
                mouse_start: trigger.mouse_start,
                mouse_end: trigger.mouse_end,
                process,
                hwnd: hwnd.0,
                trigger_kind: Some(TriggerKind::Hold),
                is_editable: true,
                prefer_place,
                ..Default::default()
            });
        }

        if !triggered_by_user && !is_ibeam && !trigger.saw_ibeam && profile.suppress_non_ibeam {
            tracing::debug!(
                process = %process,
                "gesture suppressed by rule with non-IBeam cursor; ignoring"
            );
            return None;
        }

        // Tier 1: macOS Accessibility API (`AXUIElement`) — zero clipboard perturbation.
        if win::accessibility_trusted() {
            if let Some(ax_sel) = capture_via_ax(
                trigger,
                pid,
                &process,
                hwnd.0,
                rule_prefer_place,
                profile.editable,
            ) {
                return Some(ax_sel);
            }
            // Newly woken Chromium/Electron/Firefox PIDs build their AX tree asynchronously,
            // and HEAD-inserted CGEventTap callbacks fire before the target finishes mouseUp.
            let freshly_woken = win::was_woken_within(pid, Duration::from_millis(350));
            let (retries, delay_ms) = if freshly_woken {
                (6_u8, 30_u64)
            } else if !triggered_by_user {
                (1_u8, 25_u64)
            } else {
                (0_u8, 0_u64)
            };
            for attempt in 1..=retries {
                std::thread::sleep(Duration::from_millis(delay_ms));
                if let Some(ax_sel) = capture_via_ax(
                    trigger,
                    pid,
                    &process,
                    hwnd.0,
                    rule_prefer_place,
                    profile.editable,
                ) {
                    tracing::debug!(
                        process = %process,
                        attempt,
                        freshly_woken,
                        "AX capture succeeded on retry"
                    );
                    return Some(ax_sel);
                }
            }
        }

        // Tier 2: Auto-copy detection / `AXMenuBar` Copy & `NSPasteboard` fallback.
        let auto_copied = trigger.clipboard_sequence != 0
            && clipboard::change_count() != trigger.clipboard_sequence;
        let copy_menu_enabled = if !triggered_by_user && !auto_copied {
            let enabled = win::edit_menu_enabled(pid, win::EditMenuItem::Copy);
            if enabled == Some(false) {
                tracing::debug!(process = %process, "capture skipped: copy menu disabled");
                return None;
            }
            enabled
        } else {
            None
        };

        let mode_allows_clipboard = match profile.mode {
            Some(crate::rules::AppCaptureMode::PureUia) => false,
            Some(crate::rules::AppCaptureMode::Aggressive) => true,
            _ => self.clipboard_enabled,
        };
        let allow_synthetic_copy = profile.allow_ctrl_c;

        let allow_fallback = triggered_by_user
            || auto_copied
            || (mode_allows_clipboard
                && allow_synthetic_copy
                && (copy_menu_enabled == Some(true)
                    || is_ibeam
                    || trigger.saw_ibeam
                    || trigger.kind == TriggerKind::DoubleClick));

        if !allow_fallback {
            tracing::debug!(
                process = %process,
                clipboard_enabled = self.clipboard_enabled,
                mode = ?profile.mode,
                allow_ctrl_c = profile.allow_ctrl_c,
                is_ibeam,
                saw_ibeam = trigger.saw_ibeam,
                kind = ?trigger.kind,
                "capture skipped: clipboard fallback not allowed"
            );
            return None;
        }

        let Some((raw_text, html)) = clipboard::capture_via_clipboard(
            pid,
            fg_snap.class_name.as_deref(),
            profile.copy_shortcut,
            trigger.clipboard_sequence,
        ) else {
            tracing::debug!(process = %process, "capture skipped: clipboard returned nothing");
            return None;
        };
        let cleaned = text::clean(&raw_text);
        if !text::is_meaningful(&cleaned) {
            tracing::debug!(process = %process, "capture skipped: clipboard text not meaningful");
            return None;
        }
        let is_editable = match profile.editable {
            crate::manifest::EditablePolicy::Never => false,
            crate::manifest::EditablePolicy::Always => true,
            _ => match ax_focused_element(pid) {
                Some(el) => ax_element_is_editable(el.as_ptr().cast_mut()),
                None => win::edit_menu_enabled(pid, win::EditMenuItem::Cut) == Some(true),
            },
        };

        let prefer_place = macos_prefer_place(
            rule_prefer_place,
            trigger.fallback_pos_level,
            None,
            trigger.mouse_start,
            trigger.mouse_end,
        );
        Some(Selection {
            text: cleaned,
            html,
            deferred: false,
            method: CaptureMethod::Clipboard,
            pos_level: trigger.fallback_pos_level,
            mouse_start: trigger.mouse_start,
            mouse_end: trigger.mouse_end,
            process,
            hwnd: hwnd.0,
            trigger_kind: Some(trigger.kind),
            is_editable,
            prefer_place,
            ..Default::default()
        })
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

fn ax_focused_element(pid: i32) -> Option<CfGuard> {
    if pid > 0
        && let Some(app) = CfGuard::new(unsafe { AXUIElementCreateApplication(pid) })
        && let Some(focused) = ax_copy_attr(app.as_ptr().cast_mut(), "AXFocusedUIElement")
    {
        return Some(focused);
    }
    if let Some(sys) = CfGuard::new(unsafe { AXUIElementCreateSystemWide() })
        && let Some(focused) = ax_copy_attr(sys.as_ptr().cast_mut(), "AXFocusedUIElement")
    {
        return Some(focused);
    }
    if pid > 0
        && let Some(app) = CfGuard::new(unsafe { AXUIElementCreateApplication(pid) })
    {
        return ax_copy_attr(app.as_ptr().cast_mut(), "AXFocusedWindow");
    }
    None
}

fn ax_copy_selected_text_via_value_range(el: *mut std::ffi::c_void) -> Option<String> {
    let val_guard = ax_copy_attr(el, "AXValue")?;
    if unsafe { CFGetTypeID(val_guard.as_ptr()) != CFStringGetTypeID() } {
        return None;
    }
    let range_guard = ax_copy_attr(el, "AXSelectedTextRange")?;
    let mut range = CFRange::default();
    let ok = unsafe {
        AXValueGetValue(
            range_guard.as_ptr(),
            K_AX_VALUE_CFRANGE_TYPE,
            (&mut range as *mut CFRange).cast(),
        )
    };
    if !ok || range.length <= 0 {
        return None;
    }
    let total_len = unsafe { CFStringGetLength(val_guard.as_ptr()) };
    if total_len <= 0 {
        return None;
    }
    // Clamp strictly before CFStringCreateWithSubstring; out-of-range CFRange aborts the process.
    let loc = range.location.clamp(0, total_len - 1);
    let len = range.length.min(total_len - loc);
    if len <= 0 {
        return None;
    }
    let sub = CfGuard::new(unsafe {
        CFStringCreateWithSubstring(
            ptr::null(),
            val_guard.as_ptr(),
            CFRange {
                location: loc,
                length: len,
            },
        )
    })?;
    cf_to_string(sub.as_ptr())
}

fn ax_copy_selected_text_via_marker(el: *mut std::ffi::c_void) -> Option<String> {
    let range = ax_copy_attr(el, "AXSelectedTextMarkerRange")?;
    let param_attr = cf_string("AXStringForTextMarkerRange")?;
    let mut result: CFTypeRef = ptr::null();
    let err = unsafe {
        AXUIElementCopyParameterizedAttributeValue(
            el,
            param_attr.as_ptr(),
            range.as_ptr(),
            &mut result,
        )
    };
    if err != K_AX_ERROR_SUCCESS {
        return None;
    }
    let val = CfGuard::new(result)?;
    cf_to_string(val.as_ptr())
}

fn extract_selected_text(el: *mut std::ffi::c_void) -> Option<String> {
    if let Some(val) = ax_copy_attr(el, "AXSelectedText")
        && let Some(s) = cf_to_string_or_number(val.as_ptr()).filter(|s| !s.is_empty())
    {
        return Some(s);
    }
    if let Some(s) = ax_copy_selected_text_via_value_range(el).filter(|s| !s.is_empty()) {
        return Some(s);
    }
    ax_copy_selected_text_via_marker(el).filter(|s| !s.is_empty())
}

fn ax_find_selected_text(focused: &CfGuard) -> Option<(CfGuard, String)> {
    let root = focused.as_ptr().cast_mut();
    // Strategy 1: focused element directly.
    if let Some(s) = extract_selected_text(root)
        && text::is_meaningful(&text::clean(&s))
    {
        let retained = unsafe { CFRetain(focused.as_ptr()) };
        return CfGuard::new(retained).map(|g| (g, s));
    }

    // Strategy 2: direct children (capped at 64).
    if let Some(children) = ax_copy_attr(root, "AXChildren")
        && unsafe { CFGetTypeID(children.as_ptr()) == CFArrayGetTypeID() }
    {
        let count = (unsafe { CFArrayGetCount(children.as_ptr()) }).min(64);
        for i in 0..count {
            let child = unsafe { CFArrayGetValueAtIndex(children.as_ptr(), i) };
            if child.is_null() {
                continue;
            }
            if let Some(s) = extract_selected_text(child.cast_mut())
                && text::is_meaningful(&text::clean(&s))
            {
                let retained = unsafe { CFRetain(child) };
                return CfGuard::new(retained).map(|g| (g, s));
            }
        }
    }

    // Strategy 3: walk up ancestors up to 10 levels (Chromium issue #18 — selection on AXWebArea).
    let mut current = CfGuard::new(unsafe { CFRetain(focused.as_ptr()) })?;
    for _ in 0..10 {
        let Some(parent) = ax_copy_attr(current.as_ptr().cast_mut(), "AXParent") else {
            break;
        };
        if let Some(s) = extract_selected_text(parent.as_ptr().cast_mut())
            && text::is_meaningful(&text::clean(&s))
        {
            return Some((parent, s));
        }
        current = parent;
    }

    None
}

fn ax_is_secure_element(el: *mut std::ffi::c_void) -> bool {
    let mut current = CfGuard::new(unsafe { CFRetain(el) });
    for _ in 0..3 {
        let Some(cur) = current else {
            return false;
        };
        if ax_copy_string(cur.as_ptr().cast_mut(), "AXSubrole").as_deref()
            == Some("AXSecureTextField")
        {
            return true;
        }
        current = ax_copy_attr(cur.as_ptr().cast_mut(), "AXParent");
    }
    false
}

fn ax_element_is_editable(el: *mut std::ffi::c_void) -> bool {
    let Some(value_attr) = cf_string("AXValue") else {
        return false;
    };
    let mut current = CfGuard::new(unsafe { CFRetain(el) });
    for depth in 0..3 {
        let Some(cur) = current else {
            return false;
        };
        let ptr = cur.as_ptr().cast_mut();
        let role = ax_copy_string(ptr, "AXRole");
        if depth > 0
            && matches!(
                role.as_deref(),
                Some("AXWindow" | "AXApplication" | "AXScrollArea")
            )
        {
            return false;
        }
        if let Some(editable) = ax_copy_bool(ptr, "AXEditable") {
            return editable;
        }
        let mut settable = false;
        let err =
            unsafe { AXUIElementIsAttributeSettable(ptr, value_attr.as_ptr(), &mut settable) };
        if err == K_AX_ERROR_SUCCESS {
            if settable {
                return true;
            }
            if depth == 0
                && !matches!(
                    role.as_deref(),
                    Some("AXStaticText" | "AXGroup" | "AXWebArea")
                )
            {
                return false;
            }
        } else if depth == 0 && matches!(role.as_deref(), Some("AXComboBox" | "AXSearchField")) {
            return true;
        }
        if matches!(role.as_deref(), Some("AXWebArea")) {
            return false;
        }
        current = ax_copy_attr(ptr, "AXParent");
    }
    false
}

fn ax_bounds_for(el: *mut std::ffi::c_void, range_attr: &str, bounds_attr: &str) -> Option<CGRect> {
    let range = ax_copy_attr(el, range_attr)?;
    let param_attr = cf_string(bounds_attr)?;
    let mut result: CFTypeRef = ptr::null();
    let err = unsafe {
        AXUIElementCopyParameterizedAttributeValue(
            el,
            param_attr.as_ptr(),
            range.as_ptr(),
            &mut result,
        )
    };
    if err != K_AX_ERROR_SUCCESS {
        return None;
    }
    let val = CfGuard::new(result)?;
    let mut rect = CGRect::default();
    let ok = unsafe {
        AXValueGetValue(
            val.as_ptr(),
            K_AX_VALUE_CGRECT_TYPE,
            (&mut rect as *mut CGRect).cast(),
        )
    };
    ok.then_some(rect)
}

fn is_sane_selection_rect(r: CGRect, mouse_end: Point) -> bool {
    if !r.origin.x.is_finite()
        || !r.origin.y.is_finite()
        || !r.size.width.is_finite()
        || !r.size.height.is_finite()
    {
        return false;
    }
    if r.size.width <= 0.0
        || r.size.height <= 0.0
        || r.size.width > 3000.0
        || r.size.height > 1200.0
    {
        return false;
    }
    let mx = f64::from(mouse_end.x);
    let my = f64::from(mouse_end.y);
    if mx != 0.0 || my != 0.0 {
        let clamped_x = mx.clamp(r.origin.x, r.origin.x + r.size.width);
        let clamped_y = my.clamp(r.origin.y, r.origin.y + r.size.height);
        let dx = mx - clamped_x;
        let dy = my - clamped_y;
        if dx * dx + dy * dy > 450.0 * 450.0 {
            return false;
        }
    }
    true
}

fn ax_selection_bounds(el: *mut std::ffi::c_void, mouse_end: Point) -> Option<CGRect> {
    ax_bounds_for(el, "AXSelectedTextRange", "AXBoundsForRange")
        .filter(|r| is_sane_selection_rect(*r, mouse_end))
        .or_else(|| {
            ax_bounds_for(
                el,
                "AXSelectedTextMarkerRange",
                "AXBoundsForTextMarkerRange",
            )
            .filter(|r| is_sane_selection_rect(*r, mouse_end))
        })
}

fn ax_copy_param_attr(el: *mut std::ffi::c_void, attr: &str, param: CFTypeRef) -> Option<CfGuard> {
    if el.is_null() || param.is_null() {
        return None;
    }
    let param_attr = cf_string(attr)?;
    let mut result: CFTypeRef = ptr::null();
    let err = unsafe {
        AXUIElementCopyParameterizedAttributeValue(el, param_attr.as_ptr(), param, &mut result)
    };
    if err != K_AX_ERROR_SUCCESS {
        return None;
    }
    CfGuard::new(result)
}

fn ax_bounds_for_marker_range(
    el: *mut std::ffi::c_void,
    start: AXTextMarkerRef,
    end: AXTextMarkerRef,
) -> Option<CGRect> {
    if start.is_null() || end.is_null() {
        return None;
    }
    let range = CfGuard::new(unsafe { AXTextMarkerRangeCreate(ptr::null(), start, end) })?;
    let val = ax_copy_param_attr(el, "AXBoundsForTextMarkerRange", range.as_ptr())?;
    let mut rect = CGRect::default();
    let ok = unsafe {
        AXValueGetValue(
            val.as_ptr(),
            K_AX_VALUE_CGRECT_TYPE,
            (&mut rect as *mut CGRect).cast(),
        )
    };
    ok.then_some(rect)
}

fn is_sane_endpoint_rect(r: CGRect, allow_zero_width: bool) -> bool {
    if !r.origin.x.is_finite()
        || !r.origin.y.is_finite()
        || !r.size.width.is_finite()
        || !r.size.height.is_finite()
    {
        return false;
    }
    let width_ok = if allow_zero_width {
        r.size.width >= 0.0
    } else {
        r.size.width > 1.0
    };
    width_ok && r.size.width < 200.0 && r.size.height > 0.0 && r.size.height < 100.0
}

fn rect_is_after(a: CGRect, b: CGRect) -> bool {
    let line_tol = a.size.height.min(b.size.height).max(8.0) * 0.5;
    a.origin.y > b.origin.y + line_tol
        || ((a.origin.y - b.origin.y).abs() <= line_tol && a.origin.x > b.origin.x)
}

fn are_sane_corner_rects(
    first: CGRect,
    last: CGRect,
    mouse_start: Point,
    mouse_end: Point,
) -> bool {
    let (first, last) = if rect_is_after(first, last) {
        (last, first)
    } else {
        (first, last)
    };
    let min_x = first.origin.x.min(last.origin.x);
    let min_y = first.origin.y.min(last.origin.y);
    let max_x = (first.origin.x + first.size.width).max(last.origin.x + last.size.width);
    let max_y = (first.origin.y + first.size.height).max(last.origin.y + last.size.height);
    let u_w = max_x - min_x;
    let u_h = max_y - min_y;
    if !u_w.is_finite() || !u_h.is_finite() || u_w > 3000.0 || u_h > 1200.0 {
        return false;
    }
    if mouse_end != Point::default() {
        let mx = f64::from(mouse_end.x);
        let my = f64::from(mouse_end.y);
        let near_origin = mx.abs() <= 100.0 && my.abs() <= 100.0;
        if !near_origin
            && ((first.origin.x == 0.0 && first.origin.y == 0.0)
                || (last.origin.x == 0.0 && last.origin.y == 0.0))
        {
            return false;
        }
        let clamped_x = mx.clamp(min_x, max_x);
        let clamped_y = my.clamp(min_y, max_y);
        let dx = mx - clamped_x;
        let dy = my - clamped_y;
        if dx * dx + dy * dy > 450.0 * 450.0 {
            return false;
        }
        // For drag gestures, ensure the endpoint nearest `mouse_end` is reasonably close
        // so stale/bogus AX bounds fall back to `MouseDual` instead of jumping across text.
        if mouse_start != Point::default() && mouse_start != mouse_end {
            let start_pt = (first.origin.x, first.origin.y + first.size.height * 0.5);
            let end_pt = (
                last.origin.x + last.size.width,
                last.origin.y + last.size.height * 0.5,
            );
            let d_start_sq = (start_pt.0 - mx).powi(2) + (start_pt.1 - my).powi(2);
            let d_end_sq = (end_pt.0 - mx).powi(2) + (end_pt.1 - my).powi(2);
            let (near_x, near_y) = if d_end_sq <= d_start_sq {
                end_pt
            } else {
                start_pt
            };
            if (near_x - mx).abs() > 240.0 || (near_y - my).abs() > 140.0 {
                return false;
            }
        }
    }
    true
}

fn corners_from_endpoints(first: CGRect, last: CGRect) -> (Point, Point, Point, Point) {
    // Always normalize to visual reading order (top-left -> bottom-right), matching
    // Windows UIA `GetBoundingRectangles`. Chromium/Electron `AXSelectedTextMarkerRange`
    // can preserve backward `anchor -> focus` order on right-to-left / bottom-to-top drags.
    let (first, last) = if rect_is_after(first, last) {
        (last, first)
    } else {
        (first, last)
    };
    (
        Point::new(first.origin.x.round() as i32, first.origin.y.round() as i32),
        Point::new(
            first.origin.x.round() as i32,
            (first.origin.y + first.size.height).round() as i32,
        ),
        Point::new(
            (last.origin.x + last.size.width).round() as i32,
            last.origin.y.round() as i32,
        ),
        Point::new(
            (last.origin.x + last.size.width).round() as i32,
            (last.origin.y + last.size.height).round() as i32,
        ),
    )
}

fn corners_from_whole_rect(
    r: CGRect,
    selected_text: &str,
    mouse_start: Point,
    mouse_end: Point,
) -> Option<(Point, Point, Point, Point)> {
    if !is_sane_selection_rect(r, mouse_end) {
        return None;
    }
    let left = r.origin.x.round() as i32;
    let top = r.origin.y.round() as i32;
    let right = (r.origin.x + r.size.width).round() as i32;
    let bottom = (r.origin.y + r.size.height).round() as i32;
    let is_single_line = r.size.height <= 42.0
        && !selected_text.contains('\n')
        && (mouse_start == Point::default()
            || mouse_end == Point::default()
            || (mouse_end.y - mouse_start.y).abs() <= 24);
    if is_single_line || mouse_end == Point::default() {
        return Some((
            Point::new(left, top),
            Point::new(left, bottom),
            Point::new(right, top),
            Point::new(right, bottom),
        ));
    }
    // Preserve the full vertical band of multi-line selections so the bar never covers
    // any selected line, while clamping X to `mouse_end.x` so a wide line never flings
    // the toolbar far away from the cursor.
    let anchor_x = mouse_end.x.clamp(left, right);
    Some((
        Point::new(anchor_x, top),
        Point::new(anchor_x, bottom),
        Point::new(anchor_x, top),
        Point::new(anchor_x, bottom),
    ))
}

fn ax_bounds_for_cf_range(el: *mut std::ffi::c_void, range: CFRange) -> Option<CGRect> {
    let range_val = CfGuard::new(unsafe {
        AXValueCreate(K_AX_VALUE_CFRANGE_TYPE, (&range as *const CFRange).cast())
    })?;
    let val = ax_copy_param_attr(el, "AXBoundsForRange", range_val.as_ptr())?;
    let mut rect = CGRect::default();
    let ok = unsafe {
        AXValueGetValue(
            val.as_ptr(),
            K_AX_VALUE_CGRECT_TYPE,
            (&mut rect as *mut CGRect).cast(),
        )
    };
    ok.then_some(rect)
}

fn ax_text_range_corners(
    el: *mut std::ffi::c_void,
    mouse_start: Point,
    mouse_end: Point,
) -> Option<(Point, Point, Point, Point)> {
    let range_val = ax_copy_attr(el, "AXSelectedTextRange")?;
    let mut range = CFRange::default();
    let ok = unsafe {
        AXValueGetValue(
            range_val.as_ptr(),
            K_AX_VALUE_CFRANGE_TYPE,
            (&mut range as *mut CFRange).cast(),
        )
    };
    if !ok || range.length <= 0 {
        return None;
    }
    let first = ax_bounds_for_cf_range(
        el,
        CFRange {
            location: range.location,
            length: 1,
        },
    )
    .filter(|r| is_sane_endpoint_rect(*r, false))?;
    let last = ax_bounds_for_cf_range(
        el,
        CFRange {
            location: range.location + range.length - 1,
            length: 1,
        },
    )
    .filter(|r| is_sane_endpoint_rect(*r, false))
    .or_else(|| {
        (range.length >= 2)
            .then(|| {
                ax_bounds_for_cf_range(
                    el,
                    CFRange {
                        location: range.location + range.length - 2,
                        length: 1,
                    },
                )
            })
            .flatten()
            .filter(|r| is_sane_endpoint_rect(*r, false))
    })
    .or_else(|| {
        ax_bounds_for_cf_range(
            el,
            CFRange {
                location: range.location + range.length,
                length: 0,
            },
        )
        .filter(|r| is_sane_endpoint_rect(*r, true))
    })?;
    are_sane_corner_rects(first, last, mouse_start, mouse_end)
        .then(|| corners_from_endpoints(first, last))
}

fn ax_marker_range_corners(
    el: *mut std::ffi::c_void,
    mouse_start: Point,
    mouse_end: Point,
) -> Option<(Point, Point, Point, Point)> {
    let marker_range = ax_copy_attr(el, "AXSelectedTextMarkerRange")?;
    let start_m = CfGuard::new(unsafe { AXTextMarkerRangeCopyStartMarker(marker_range.as_ptr()) })?;
    let end_m = CfGuard::new(unsafe { AXTextMarkerRangeCopyEndMarker(marker_range.as_ptr()) })?;

    // Chromium/Electron can expose backward `anchor -> focus` text marker ranges on
    // right-to-left / bottom-to-top drags. Swap markers before stepping Next/Previous
    // so both sampled character rects stay strictly inside the selection.
    let start_caret = ax_bounds_for_marker_range(el, start_m.as_ptr(), start_m.as_ptr())
        .filter(|r| is_sane_endpoint_rect(*r, true));
    let end_caret = ax_bounds_for_marker_range(el, end_m.as_ptr(), end_m.as_ptr())
        .filter(|r| is_sane_endpoint_rect(*r, true));
    let (start_m, end_m, start_caret, end_caret) = match (start_caret, end_caret) {
        (Some(sc), Some(ec)) if rect_is_after(sc, ec) => (end_m, start_m, Some(ec), Some(sc)),
        _ => (start_m, end_m, start_caret, end_caret),
    };

    let first = ax_copy_param_attr(el, "AXNextTextMarkerForTextMarker", start_m.as_ptr())
        .and_then(|next_m| ax_bounds_for_marker_range(el, start_m.as_ptr(), next_m.as_ptr()))
        .filter(|r| is_sane_endpoint_rect(*r, false))
        .or(start_caret)?;

    let prev_m = ax_copy_param_attr(el, "AXPreviousTextMarkerForTextMarker", end_m.as_ptr());
    let last = prev_m
        .as_ref()
        .and_then(|pm| ax_bounds_for_marker_range(el, pm.as_ptr(), end_m.as_ptr()))
        .filter(|r| is_sane_endpoint_rect(*r, false))
        .or_else(|| {
            // At a cross-block / trailing-newline boundary (`<h2>` -> `<p>`), stepping back
            // one marker from `end_m` can hit a degenerate zero-width newline. Step back
            // one more marker to sample the actual last visible character.
            let pm = prev_m.as_ref()?;
            let prev2_m = ax_copy_param_attr(el, "AXPreviousTextMarkerForTextMarker", pm.as_ptr())?;
            ax_bounds_for_marker_range(el, prev2_m.as_ptr(), pm.as_ptr())
                .filter(|r| is_sane_endpoint_rect(*r, false))
        })
        .or(end_caret)?;

    are_sane_corner_rects(first, last, mouse_start, mouse_end)
        .then(|| corners_from_endpoints(first, last))
}

fn ax_selection_corners(
    el: *mut std::ffi::c_void,
    selected_text: &str,
    mouse_start: Point,
    mouse_end: Point,
) -> Option<(Point, Point, Point, Point)> {
    // Strategy 1: first & last character bounds via AXSelectedTextRange.
    if let Some(corners) = ax_text_range_corners(el, mouse_start, mouse_end) {
        return Some(corners);
    }

    // Strategy 2: first & last character bounds via AXSelectedTextMarkerRange (WebKit/Chromium/Electron).
    if let Some(corners) = ax_marker_range_corners(el, mouse_start, mouse_end) {
        return Some(corners);
    }

    // Strategy 3: whole-range bounds fallback (single-line or hotkey only; multi-line union
    // boxes would fling the bar to the widest line instead of the cursor end).
    let r = ax_selection_bounds(el, mouse_end)?;
    corners_from_whole_rect(r, selected_text, mouse_start, mouse_end)
}

/// Vertical travel threshold (logical points) beyond which a downward drag
/// places the macOS bar below the selection to stay close to the release cursor.
const MACOS_TALL_DOWNWARD_DRAG_PT: i32 = 85;
/// Horizontal slack (logical points) around the AX selection span when anchoring
/// the bar at the release cursor X.
const MACOS_ANCHOR_X_SLACK_PT: i32 = 24;

/// PopClip-style placement policy for macOS:
/// - Honors explicit app rule overrides (`BarPlacePolicy::Above` / `Below`).
/// - Defaults to `Place::Above` so single-line, double-click, compact 2–3 line
///   selections, upward drags, hold popups, and hotkeys sit cleanly above the text
///   (and `preview_deliver` still flips `Below` when the top edge lacks room).
/// - Uses `Place::Below` only when the user dragged far downward (`> 85pt`).
fn macos_prefer_place(
    rule_prefer_place: Option<Place>,
    pos_level: PosLevel,
    sel_top: Option<i32>,
    mouse_start: Point,
    mouse_end: Point,
) -> Option<Place> {
    if let Some(place) = rule_prefer_place {
        return Some(place);
    }
    let tall_downward = match pos_level {
        PosLevel::SelFull => {
            if let Some(top) = sel_top
                && mouse_end != Point::default()
            {
                mouse_end.y - top > MACOS_TALL_DOWNWARD_DRAG_PT
            } else {
                false
            }
        }
        PosLevel::MouseDual => {
            mouse_start != Point::default()
                && mouse_end != Point::default()
                && mouse_end.y - mouse_start.y > MACOS_TALL_DOWNWARD_DRAG_PT
        }
        PosLevel::MouseSingle | PosLevel::None => false,
    };
    if tall_downward {
        Some(Place::Below)
    } else {
        Some(Place::Above)
    }
}

/// Anchors an AX selection horizontally at the release cursor X (clamped near the
/// selection span) while preserving the full vertical avoid band `sel_top..sel_bottom`.
fn anchor_ax_corners_to_cursor(
    st: Point,
    sb: Point,
    et: Point,
    eb: Point,
    mouse_end: Point,
) -> (Point, Point, Point, Point) {
    if mouse_end == Point::default() {
        return (st, sb, et, eb);
    }
    let sel_left = st.x.min(et.x);
    let sel_right = st.x.max(et.x);
    let anchor_x = mouse_end.x.clamp(
        sel_left - MACOS_ANCHOR_X_SLACK_PT,
        sel_right + MACOS_ANCHOR_X_SLACK_PT,
    );
    let sel_top = st.y.min(et.y);
    let sel_bottom = sb.y.max(eb.y);
    (
        Point::new(anchor_x, sel_top),
        Point::new(anchor_x, sel_bottom),
        Point::new(anchor_x, sel_top),
        Point::new(anchor_x, sel_bottom),
    )
}

fn capture_via_ax(
    trigger: &Trigger,
    pid: i32,
    process: &str,
    hwnd: isize,
    rule_prefer_place: Option<Place>,
    editable_policy: crate::manifest::EditablePolicy,
) -> Option<Selection> {
    let focused_guard = ax_focused_element(pid)?;
    let (matched_guard, raw) = ax_find_selected_text(&focused_guard)?;
    let el = matched_guard.as_ptr().cast_mut();
    if ax_is_secure_element(el) {
        return None;
    }
    let cleaned = text::clean(&raw);
    if !text::is_meaningful(&cleaned) {
        return None;
    }
    let is_editable = match editable_policy {
        crate::manifest::EditablePolicy::Never => false,
        crate::manifest::EditablePolicy::Always => true,
        _ => {
            ax_element_is_editable(el) || ax_element_is_editable(focused_guard.as_ptr().cast_mut())
        }
    };
    let (pos_level, start_top, start_bottom, end_top, end_bottom) = if let Some((st, sb, et, eb)) =
        ax_selection_corners(el, &cleaned, trigger.mouse_start, trigger.mouse_end)
    {
        let (st, sb, et, eb) = anchor_ax_corners_to_cursor(st, sb, et, eb, trigger.mouse_end);
        (PosLevel::SelFull, st, sb, et, eb)
    } else {
        (
            trigger.fallback_pos_level,
            Point::default(),
            Point::default(),
            Point::default(),
            Point::default(),
        )
    };
    let sel_top = (pos_level == PosLevel::SelFull).then(|| start_top.y.min(end_top.y));
    let prefer_place = macos_prefer_place(
        rule_prefer_place,
        pos_level,
        sel_top,
        trigger.mouse_start,
        trigger.mouse_end,
    );

    Some(Selection {
        text: cleaned,
        html: None,
        deferred: false,
        method: CaptureMethod::UiAutomation,
        pos_level,
        start_top,
        start_bottom,
        end_top,
        end_bottom,
        mouse_start: trigger.mouse_start,
        mouse_end: trigger.mouse_end,
        process: process.to_string(),
        hwnd,
        trigger_kind: Some(trigger.kind),
        is_editable,
        prefer_place,
    })
}

fn frontmost_pid_and_bundle() -> (i32, Option<String>) {
    let pid = win::foreground_window().map_or(0, |w| w.0 as i32);
    let bid = win::bundle_id(pid);
    (pid, bid)
}

pub fn fetch_deferred_text(_process: &str) -> Option<String> {
    let (pid, bid) = frontmost_pid_and_bundle();
    clipboard::capture_via_clipboard(pid, bid.as_deref(), crate::manifest::CopyShortcut::CtrlC, 0)
        .map(|(t, _)| t)
}

pub fn fetch_deferred_text_with(
    _staged_write_ms: Option<u32>,
    allow_ctrl_c: bool,
) -> Option<String> {
    let shortcut = if allow_ctrl_c {
        crate::manifest::CopyShortcut::CtrlC
    } else {
        crate::manifest::CopyShortcut::None
    };
    let (pid, bid) = frontmost_pid_and_bundle();
    clipboard::capture_via_clipboard(pid, bid.as_deref(), shortcut, 0).map(|(t, _)| t)
}

pub fn fetch_deferred_text_with_shortcut(
    _staged_write_ms: Option<u32>,
    copy_shortcut: crate::manifest::CopyShortcut,
) -> Option<String> {
    let (pid, bid) = frontmost_pid_and_bundle();
    clipboard::capture_via_clipboard(pid, bid.as_deref(), copy_shortcut, 0).map(|(t, _)| t)
}

pub fn fetch_deferred_selection_with_shortcut(
    _staged_write_ms: Option<u32>,
    copy_shortcut: crate::manifest::CopyShortcut,
) -> Option<(String, Option<String>)> {
    let (pid, bid) = frontmost_pid_and_bundle();
    clipboard::capture_via_clipboard(pid, bid.as_deref(), copy_shortcut, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macos::ffi::CGSize;
    use crate::types::Place;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
        CGRect {
            origin: crate::macos::ffi::CGPoint { x, y },
            size: CGSize {
                width: w,
                height: h,
            },
        }
    }

    #[test]
    fn wide_single_line_selection_passes_corner_validation() {
        let first = rect(100.0, 200.0, 10.0, 20.0);
        let last = rect(750.0, 200.0, 12.0, 20.0);
        assert!(is_sane_endpoint_rect(first, false));
        assert!(is_sane_endpoint_rect(last, false));
        // `first` is >650pt away from `mouse_end`, yet the union rect encloses `mouse_end`.
        assert!(are_sane_corner_rects(
            first,
            last,
            Point::new(100, 210),
            Point::new(760, 210)
        ));
    }

    #[test]
    fn multiline_short_second_line_anchors_above_at_cursor_x() {
        // Mirrors screenshot: wide line 1 (x=60..830), short line 2 (x=60..95).
        let first = rect(60.0, 90.0, 14.0, 20.0);
        let last = rect(81.0, 120.0, 14.0, 20.0);
        let mouse_start = Point::new(60, 100);
        let mouse_end = Point::new(95, 130);

        assert!(are_sane_corner_rects(first, last, mouse_start, mouse_end));
        let (st, sb, et, eb) = corners_from_endpoints(first, last);
        assert_eq!(eb, Point::new(95, 140));
        let (st, sb, et, eb) = anchor_ax_corners_to_cursor(st, sb, et, eb, mouse_end);
        let prefer_place = macos_prefer_place(
            None,
            PosLevel::SelFull,
            Some(st.y.min(et.y)),
            mouse_start,
            mouse_end,
        );
        let sel = Selection {
            text: "line1 line2".into(),
            pos_level: PosLevel::SelFull,
            start_top: st,
            start_bottom: sb,
            end_top: et,
            end_bottom: eb,
            mouse_start,
            mouse_end,
            prefer_place,
            ..Default::default()
        };
        let anchor = sel.anchor_with(0, 1.0).unwrap();
        assert_eq!(anchor.x, 95);
        assert_eq!(anchor.place, Place::Above);
        assert_eq!(anchor.avoid_top, 90 - 8);
        assert_eq!(anchor.avoid_bottom, 140 + 8);

        // Union bounding box keeps the full vertical avoid band (90..140) while clamping X
        // to the release cursor (95, never 830) so the toolbar stays near the cursor without
        // overlapping any selected line.
        let union = rect(60.0, 90.0, 770.0, 50.0);
        assert_eq!(
            corners_from_whole_rect(union, "line1 line2", mouse_start, mouse_end),
            Some((
                Point::new(95, 90),
                Point::new(95, 140),
                Point::new(95, 90),
                Point::new(95, 140),
            ))
        );
    }

    #[test]
    fn popclip_prefer_place_matrix() {
        // Single-line selection -> Above.
        assert_eq!(
            macos_prefer_place(
                None,
                PosLevel::SelFull,
                Some(200),
                Point::new(100, 210),
                Point::new(280, 212),
            ),
            Some(Place::Above)
        );
        // Compact 2-line cross-block selection (GitHub screenshot) -> Above.
        assert_eq!(
            macos_prefer_place(
                None,
                PosLevel::SelFull,
                Some(100),
                Point::new(100, 112),
                Point::new(300, 152),
            ),
            Some(Place::Above)
        );
        // Tall downward drag (SelFull) -> Below.
        assert_eq!(
            macos_prefer_place(
                None,
                PosLevel::SelFull,
                Some(100),
                Point::new(100, 112),
                Point::new(300, 210),
            ),
            Some(Place::Below)
        );
        // Tall downward drag (MouseDual clipboard fallback) -> Below.
        assert_eq!(
            macos_prefer_place(
                None,
                PosLevel::MouseDual,
                None,
                Point::new(100, 112),
                Point::new(300, 210),
            ),
            Some(Place::Below)
        );
        // Tall upward drag -> Above.
        assert_eq!(
            macos_prefer_place(
                None,
                PosLevel::SelFull,
                Some(100),
                Point::new(300, 240),
                Point::new(100, 110),
            ),
            Some(Place::Above)
        );
        assert_eq!(
            macos_prefer_place(
                None,
                PosLevel::MouseDual,
                None,
                Point::new(300, 240),
                Point::new(100, 110),
            ),
            Some(Place::Above)
        );
        // Double-click / Hold (MouseSingle) -> Above.
        assert_eq!(
            macos_prefer_place(
                None,
                PosLevel::MouseSingle,
                None,
                Point::new(200, 200),
                Point::new(200, 200),
            ),
            Some(Place::Above)
        );
        // Explicit rule override wins in both directions.
        assert_eq!(
            macos_prefer_place(
                Some(Place::Below),
                PosLevel::SelFull,
                Some(200),
                Point::new(100, 210),
                Point::new(280, 212),
            ),
            Some(Place::Below)
        );
        assert_eq!(
            macos_prefer_place(
                Some(Place::Above),
                PosLevel::SelFull,
                Some(100),
                Point::new(100, 112),
                Point::new(300, 260),
            ),
            Some(Place::Above)
        );
    }

    #[test]
    fn anchor_ax_corners_clamps_cursor_x_with_slack() {
        let st = Point::new(100, 100);
        let sb = Point::new(100, 120);
        let et = Point::new(400, 130);
        let eb = Point::new(400, 150);

        // Inside span -> exact cursor X, full vertical avoid band.
        let (nst, nsb, net, neb) =
            anchor_ax_corners_to_cursor(st, sb, et, eb, Point::new(260, 140));
        assert_eq!(nst, Point::new(260, 100));
        assert_eq!(nsb, Point::new(260, 150));
        assert_eq!(net, Point::new(260, 100));
        assert_eq!(neb, Point::new(260, 150));

        // Far right of span -> clamped to sel_right + 24.
        let (nst, _, _, _) = anchor_ax_corners_to_cursor(st, sb, et, eb, Point::new(600, 140));
        assert_eq!(nst.x, 424);

        // Far left of span -> clamped to sel_left - 24.
        let (nst, _, _, _) = anchor_ax_corners_to_cursor(st, sb, et, eb, Point::new(10, 110));
        assert_eq!(nst.x, 76);

        // Hotkey (no mouse_end) -> untouched.
        assert_eq!(
            anchor_ax_corners_to_cursor(st, sb, et, eb, Point::default()),
            (st, sb, et, eb)
        );
    }

    #[test]
    fn single_line_whole_rect_and_hotkey_multiline_allowed() {
        let single = rect(100.0, 200.0, 240.0, 20.0);
        assert_eq!(
            corners_from_whole_rect(
                single,
                "hello world",
                Point::new(100, 210),
                Point::new(340, 210)
            ),
            Some((
                Point::new(100, 200),
                Point::new(100, 220),
                Point::new(340, 200),
                Point::new(340, 220),
            ))
        );

        let union = rect(60.0, 90.0, 770.0, 50.0);
        assert!(
            corners_from_whole_rect(union, "line1\nline2", Point::default(), Point::default())
                .is_some()
        );
    }

    #[test]
    fn bogus_origin_endpoint_far_from_cursor_is_rejected() {
        let bogus = rect(0.0, 0.0, 10.0, 20.0);
        let valid = rect(500.0, 400.0, 12.0, 20.0);
        assert!(!are_sane_corner_rects(
            bogus,
            valid,
            Point::new(400, 410),
            Point::new(510, 410)
        ));
        assert!(!are_sane_corner_rects(
            valid,
            bogus,
            Point::new(400, 410),
            Point::new(510, 410)
        ));
    }

    #[test]
    fn reversed_endpoints_from_backward_drag_normalize_to_top_left_above() {
        let bottom_right = rect(600.0, 420.0, 14.0, 20.0);
        let top_left = rect(100.0, 300.0, 14.0, 20.0);
        let mouse_start = Point::new(610, 430);
        let mouse_end = Point::new(100, 305);

        assert!(are_sane_corner_rects(
            bottom_right,
            top_left,
            mouse_start,
            mouse_end
        ));
        let (st, sb, et, eb) = corners_from_endpoints(bottom_right, top_left);
        assert_eq!(st, Point::new(100, 300));
        assert_eq!(eb, Point::new(614, 440));

        let sel = Selection {
            text: "line1\nline2".into(),
            pos_level: PosLevel::SelFull,
            start_top: st,
            start_bottom: sb,
            end_top: et,
            end_bottom: eb,
            mouse_start,
            mouse_end,
            ..Default::default()
        };
        let anchor = sel.anchor_with(0, 1.0).unwrap();
        assert_eq!(anchor.x, 100);
        assert_eq!(anchor.place, Place::Above);
    }

    #[test]
    fn drag_endpoint_far_from_release_cursor_is_rejected() {
        let first = rect(100.0, 200.0, 12.0, 20.0);
        let last = rect(700.0, 320.0, 12.0, 20.0);
        // Cursor released in the middle, >240pt from both endpoints -> falls back to `MouseDual`.
        assert!(!are_sane_corner_rects(
            first,
            last,
            Point::new(100, 210),
            Point::new(400, 210)
        ));
    }
}
