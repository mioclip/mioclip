use std::ffi::c_void;
use std::ptr;

use uiautomation::UIElement;
use uiautomation::controls::ControlType;
use uiautomation::patterns::UITextRange;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayGetVartype, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{VARENUM, VT_BOOL, VT_R8};
use windows::Win32::UI::Accessibility::{IUIAutomationTextRange, UIA_TEXTATTRIBUTE_ID};

use crate::capture::text;
use crate::types::CaptureMethod;

use super::{RangeRead, TextRect, UiaOutcome, is_element_editable, text_pattern};

/// `UIA_IsSelectionActivePropertyId`. Absent from the Windows SDK headers, and
/// from the `uiautomation` crate's `TextAttribute` enum, so it is spelled out
/// here exactly as the original does.
const UIA_IS_SELECTION_ACTIVE_PROPERTY_ID: i32 = 30034;

/// `UIA_IsReadOnlyAttributeId` (from `UIAutomationClient.h`).
/// Queries whether a `UITextRange` at a given point is read-only (`true`) or
/// editable (`false`).
const UIA_IS_READONLY_ATTRIBUTE_ID: i32 = 40015;

/// Rects at or below this width are a collapsed caret, not a selection.
const MIN_RECT_WIDTH: f64 = 1.0;

/// Rects at or above this height are a bogus whole-viewport rect that some apps
/// report instead of per-line geometry; anchoring to one flings the bar far
/// from the text.
const MAX_RECT_HEIGHT: f64 = 100.0;

/// Result of probing one element's `TextPattern`, preserving both any read text and
/// whether an active text range explicitly reported editable (`Some(true)`) or read-only (`Some(false)`).
pub(super) struct PatternProbe {
    pub read: RangeRead,
    pub range_editable: Option<bool>,
}

/// Try to read a selection from one element's `TextPattern`.
///
/// `allow_document_fallback` enables the second strategy: consult the whole
/// document range, but only after `IsSelectionActive` confirms something really
/// is selected — querying that attribute first is what stops this from pulling
/// the entire document every time the caret merely sits somewhere.
pub(super) fn try_text_pattern(
    element: &UIElement,
    allow_document_fallback: bool,
    chain_editable: bool,
) -> PatternProbe {
    let Some(pattern) = text_pattern(element) else {
        // Not logged here: on an app that supports it nowhere, this runs once
        // per ancestor and buries everything else.
        return PatternProbe {
            read: RangeRead::NoPattern,
            range_editable: None,
        };
    };

    let mut is_editable = None;
    let mut get_editable =
        || *is_editable.get_or_insert_with(|| chain_editable || is_element_editable(element));

    let mut text_only = None;
    let mut range_editable = None;

    // First strategy: whatever GetSelection reports. Ranges are tried in order
    // and the first one carrying both text and geometry wins.
    match pattern.get_selection() {
        Ok(ranges) if !ranges.is_empty() => {
            tracing::debug!(ranges = ranges.len(), "GetSelection");
            let editable = get_editable();
            for range in &ranges {
                let ro = range_is_readonly(range);
                if ro == Some(false) {
                    range_editable = Some(true);
                } else if ro == Some(true) && range_editable.is_none() {
                    range_editable = Some(false);
                }
                let range_ed = editable || ro == Some(false);
                match range_to_outcome(range, range_ed) {
                    RangeRead::Located(outcome) => {
                        let out_ed = outcome.is_editable;
                        return PatternProbe {
                            read: RangeRead::Located(outcome),
                            range_editable: Some(out_ed),
                        };
                    }
                    RangeRead::TextOnly(text) if text_only.is_none() => text_only = Some(text),
                    _ => {}
                }
            }
        }
        Ok(_) => {}
        Err(e) => tracing::debug!("GetSelection failed: {e}"),
    }

    if !allow_document_fallback || matches!(element.get_control_type(), Ok(ControlType::Document)) {
        return PatternProbe {
            read: finish(text_only),
            range_editable,
        };
    }

    let Ok(doc) = pattern.get_document_range() else {
        tracing::debug!("no document range");
        return PatternProbe {
            read: finish(text_only),
            range_editable,
        };
    };

    let active = is_selection_active(&doc);
    tracing::debug!(active, "document range selection-active attribute");
    if active {
        let editable = get_editable();
        match range_to_outcome(&doc, editable) {
            RangeRead::Located(outcome) => {
                let out_ed = outcome.is_editable;
                return PatternProbe {
                    read: RangeRead::Located(outcome),
                    range_editable: Some(out_ed),
                };
            }
            RangeRead::TextOnly(text) if text_only.is_none() => text_only = Some(text),
            _ => {}
        }
    }

    PatternProbe {
        read: finish(text_only),
        range_editable,
    }
}

pub(super) fn finish(text_only: Option<String>) -> RangeRead {
    match text_only {
        Some(text) => RangeRead::TextOnly(text),
        None => RangeRead::Nothing,
    }
}

fn range_to_outcome(range: &UITextRange, is_editable: bool) -> RangeRead {
    let raw = match range.get_text(-1) {
        Ok(raw) => raw,
        Err(e) => {
            tracing::debug!("range has no text: {e}");
            return RangeRead::Nothing;
        }
    };
    let text = text::clean(&raw);
    if !text::is_meaningful(&text) {
        tracing::debug!(chars = text.chars().count(), "range text is not meaningful");
        return RangeRead::Nothing;
    }

    // Geometry is preferred, not mandatory. Without it the caller keeps looking
    // for a better-located range, and only settles for this if nothing else
    // turns up.
    match bounding_rects(range.as_ref()) {
        Some((first_rect, last_rect)) => RangeRead::Located(Box::new(UiaOutcome {
            text,
            method: CaptureMethod::UiAutomation,
            is_editable,
            first_rect,
            last_rect,
        })),
        None => {
            tracing::debug!(
                chars = text.chars().count(),
                "range has text but no usable geometry"
            );
            RangeRead::TextOnly(text)
        }
    }
}

/// Whether the range currently holds an active selection.
fn is_selection_active(range: &UITextRange) -> bool {
    let variant = match unsafe {
        range
            .as_ref()
            .GetAttributeValue(UIA_TEXTATTRIBUTE_ID(UIA_IS_SELECTION_ACTIVE_PROPERTY_ID))
    } {
        Ok(v) => v,
        Err(_) => return false,
    };

    // SAFETY: reading the tag before the payload, and only reading the payload
    // once the tag says it is a VARIANT_BOOL.
    unsafe {
        let inner = &variant.Anonymous.Anonymous;
        VARENUM(inner.vt.0) == VT_BOOL && inner.Anonymous.boolVal.as_bool()
    }
}

/// Queries `UIA_IsReadOnlyAttributeId` (40015) on a text range.
/// Returns `Some(true)` if read-only, `Some(false)` if editable, or `None` if unsupported/mixed.
fn range_is_readonly(range: &UITextRange) -> Option<bool> {
    let variant = unsafe {
        range
            .as_ref()
            .GetAttributeValue(UIA_TEXTATTRIBUTE_ID(UIA_IS_READONLY_ATTRIBUTE_ID))
    }
    .ok()?;

    // SAFETY: reading the tag before the payload, and only reading the payload
    // once the tag says it is a VARIANT_BOOL.
    unsafe {
        let inner = &variant.Anonymous.Anonymous;
        if VARENUM(inner.vt.0) == VT_BOOL {
            Some(inner.Anonymous.boolVal.as_bool())
        } else {
            None
        }
    }
}

/// Queries whether the text range at `pt` within `element`'s `TextPattern` is read-only.
pub(super) fn range_is_readonly_at_point(
    element: &UIElement,
    pt: uiautomation::types::Point,
) -> Option<bool> {
    let pattern = text_pattern(element)?;
    let range = pattern.get_range_from_point(pt).ok()?;
    range_is_readonly(&range)
}

/// Ensures the SAFEARRAY from `GetBoundingRectangles` is freed on every path.
struct SafeArrayGuard(*mut SAFEARRAY);

impl Drop for SafeArrayGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { SafeArrayDestroy(self.0) };
        }
    }
}

/// Read a text range's first and last usable line rects.
///
/// `GetBoundingRectangles` hands back a flat SAFEARRAY of doubles in
/// `[left, top, width, height]` quads, one quad per rendered line.
fn bounding_rects(range: &IUIAutomationTextRange) -> Option<(TextRect, TextRect)> {
    let psa = match unsafe { range.GetBoundingRectangles() } {
        Ok(p) if !p.is_null() => p,
        _ => return None,
    };
    let guard = SafeArrayGuard(psa);

    if unsafe { SafeArrayGetDim(guard.0) } != 1
        || unsafe { (*guard.0).cbElements } as usize != std::mem::size_of::<f64>()
        || unsafe { SafeArrayGetVartype(guard.0) }.ok() != Some(VT_R8)
    {
        return None;
    }

    let (lower, upper) = unsafe {
        match (
            SafeArrayGetLBound(guard.0, 1),
            SafeArrayGetUBound(guard.0, 1),
        ) {
            (Ok(l), Ok(u)) => (l, u),
            _ => return None,
        }
    };

    let span = upper.checked_sub(lower)?;
    let count = span.checked_add(1).and_then(|c| usize::try_from(c).ok())?;
    if count < 4 {
        return None;
    }

    let mut data: *mut c_void = ptr::null_mut();
    if unsafe { SafeArrayAccessData(guard.0, &mut data) }.is_err() || data.is_null() {
        return None;
    }

    // SAFETY: verified 1-D VT_R8 array with cbElements == size_of::<f64>().
    // Read unaligned to avoid assuming provider pointer alignment matches f64.
    let quad_count = count / 4;
    let base = data as *const u8;
    let mut first = None;
    let mut last = None;
    for i in 0..quad_count {
        let mut q = [0.0f64; 4];
        for (j, slot) in q.iter_mut().enumerate() {
            let offset = (i * 4 + j) * std::mem::size_of::<f64>();
            *slot = unsafe { ptr::read_unaligned(base.add(offset) as *const f64) };
        }
        if q[2] > MIN_RECT_WIDTH && q[3] < MAX_RECT_HEIGHT {
            let r = to_rect(&q);
            if first.is_none() {
                first = Some(r);
            }
            last = Some(r);
        }
    }
    let quads = quad_count;

    let _ = unsafe { SafeArrayUnaccessData(guard.0) };
    if first.is_none() {
        // Tells "the app reports no geometry at all" apart from "it reports
        // geometry we rejected", which are different bugs with different fixes.
        tracing::debug!(quads, "every line rect was filtered out as implausible");
    }
    Some((first?, last?))
}

/// Convert one `[left, top, width, height]` quad.
///
/// Truncating rather than rounding, matching the original's `static_cast<LONG>`.
/// The distinction is visible on secondary monitors placed left of the primary,
/// where coordinates go negative and the two disagree by a pixel.
fn to_rect(q: &[f64]) -> TextRect {
    TextRect {
        left: q[0] as i32,
        top: q[1] as i32,
        right: (q[0] + q[2]) as i32,
        bottom: (q[1] + q[3]) as i32,
    }
}
