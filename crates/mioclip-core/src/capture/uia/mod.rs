//! UI Automation capture path — the only one that yields real text geometry.
//!
//! Ported from selection-hook's `GetTextViaUIAutomation`, `TryGetTextViaTextPattern`
//! and `SetTextRangeCoordinates` (`src/windows/selection_hook.cc`), MIT,
//! (c) 2025 0xfullex. See the NOTICE file at the repository root.
//!
//! Two things here are not provided by the `uiautomation` crate and go against
//! raw COM: `GetBoundingRectangles`, and `GetAttributeValue` for a property id
//! that isn't in the crate's `TextAttribute` enum.

use uiautomation::controls::ControlType;
use uiautomation::patterns::UITextPattern;
use uiautomation::{UIAutomation, UIElement};
use windows::Win32::UI::Accessibility::{IUIAutomationElement, UIA_PATTERN_ID};

use crate::types::CaptureMethod;

mod editability;
mod range;

pub use editability::{
    is_control_type_and_pattern_editable, is_element_editable, is_url_like_value,
};
use editability::{is_web_document_element, is_web_element};
use range::{PatternProbe, finish, range_is_readonly_at_point, try_text_pattern};

/// `UIA_TextPattern2Id`.
///
/// The `uiautomation` crate's `UITextPattern` only ever asks for
/// `UIA_TextPatternId` (10014). It knows 10024 exists — the id is in its
/// pattern enum — but nothing requests it; the crate only casts an
/// already-obtained `IUIAutomationTextPattern` up to version two for two
/// methods, which cannot help an element that never answered the first
/// request.
///
/// An element may register only version two, and then it is invisible to every
/// strategy in this module. Fork does exactly that: focus resolves to a `Text`
/// element, and asking it for 10014 fails, which sent every selection down to
/// the clipboard tier and a second of waiting. Asking for 10024 as well is the
/// whole fix. `IUIAutomationTextPattern2` derives from
/// `IUIAutomationTextPattern`, so what comes back is usable as either.
const UIA_TEXT_PATTERN2_ID: i32 = 10024;

/// How far up the ancestor chain to hunt for a `TextPattern`.
///
/// In Chromium and Edge a container carrying `tabindex` takes UIA focus while
/// the selection is managed by an ancestor — usually the `Document` element —
/// that does support `TextPattern`. Ten levels covers the observed nesting.
const MAX_ANCESTOR_WALK: usize = 10;

/// Web DOM trees (Chromium / Edge / Electron / Gecko) often nest 12–20+ layout
/// containers (`Group`, `Pane`, `Hyperlink`) under `Document` (`RootWebArea`).
/// Web fast-climb skips intermediate containers so a deeper walk still uses fewer
/// cross-process COM calls.
const MAX_WEB_ANCESTOR_WALK: usize = 24;

/// How far up the ancestor chain to hunt for an editable container (stopping
/// immediately at `ControlType::Document | ControlType::Window`).
const MAX_EDITABLE_ANCESTOR_WALK: usize = 16;

/// Tri-state editability verdict from UI Automation at a screen point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointEditability {
    /// UIA positively identified an editable control (e.g. `Edit`, `ComboBox`,
    /// `<div contenteditable="true">`, or native editable `Document`).
    Editable,
    /// UIA resolved the inner control tree at the point (e.g. `Image`, read-only
    /// `Text` / OCR overlay, `Button`, or web `RootWebArea` `Document`) and
    /// confirmed it is NOT editable. Overrides `IDC_IBEAM` cursor heuristics.
    ReadOnly,
    /// UIA positively identified a password control (`IsPassword == true`).
    /// Must abort capture rather than returning bullets or falling back to Ctrl+C.
    Protected,
    /// The window is opaque to UIA (e.g. WeChat DirectUI `Pane`/`Window`).
    /// The caller should fall back to cursor/Win32 heuristics.
    Opaque,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone)]
pub struct UiaOutcome {
    pub text: String,
    pub method: CaptureMethod,
    pub is_editable: bool,
    /// First and last valid line rects, physical screen px.
    ///
    /// Never empty: the original treats a range whose geometry can't be read as
    /// a failed capture even when its text was fine, so that the ancestor walk
    /// and then the clipboard tier still get their turn.
    pub first_rect: TextRect,
    pub last_rect: TextRect,
}

/// The result of one UIA attempt, successful or not.
///
/// `control_type` is reported even on failure, because the clipboard tier needs
/// it: an arrow cursor over a Chromium `Document` still means text, and that is
/// the only way to tell.
#[derive(Debug, Clone, Default)]
pub struct UiaAttempt {
    pub control_type: Option<ControlType>,
    pub outcome: Option<UiaOutcome>,
    /// Text that was read but could not be located on screen.
    ///
    /// The port this came from throws this away and falls through to the
    /// clipboard. That is the wrong trade here: text with no geometry is
    /// exactly what [`PosLevel`](crate::PosLevel) exists to describe, and
    /// anchoring the bar to the mouse is a far smaller loss than provoking a
    /// copy — which perturbs the whole desktop and can fail outright. Kept as a
    /// candidate rather than returned immediately, so a properly located
    /// selection from further up the tree still wins.
    pub text_only: Option<String>,
    /// Whether the focused element (or its non-Document/Window ancestors) was already
    /// observed as editable during the UIA capture pass, avoiding redundant COM walks.
    pub focused_editable: Option<bool>,
    /// Whether UIA reported `IsPassword == true` on the target or its control ancestors.
    /// Must abort the entire capture pipeline without returning bullets or falling back.
    pub is_password: bool,
    /// Whether this capture freshly woke a previously dormant Chromium accessibility tree
    /// and UIA still returned no selection/text after the bounded cold-start retry.
    pub chromium_cold_woke: bool,
}

const CHROMIUM_WAKE_RETRIES: usize = 3;
const CHROMIUM_WAKE_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(25);

pub(crate) fn is_chromium_cold_miss(attempt: &UiaAttempt) -> bool {
    attempt.outcome.is_none()
        && attempt.text_only.is_none()
        && !attempt.is_password
        && matches!(
            attempt.control_type,
            None | Some(
                ControlType::Pane
                    | ControlType::Window
                    | ControlType::Document
                    | ControlType::Custom
            )
        )
}

/// What one text range yielded.
pub(super) enum RangeRead {
    /// Text and the geometry to place the bar against.
    Located(Box<UiaOutcome>),
    /// Text, but nowhere to put the bar.
    TextOnly(String),
    /// Target element is a password control (`IsPassword == true`).
    Protected,
    /// The element has no `TextPattern` at all. Distinct from `Nothing`: it
    /// means the app is opaque to this whole approach, not that the selection
    /// happened to be empty.
    NoPattern,
    Nothing,
}

/// Owns the UIA COM object. Apartment-bound: keep it on one dedicated thread.
pub struct UiaCapture {
    automation: UIAutomation,
}

impl UiaCapture {
    pub fn new() -> anyhow::Result<Self> {
        // `new()` calls CoInitializeEx and fails if this thread already joined a
        // differently-modelled apartment; `new_direct()` skips the init and
        // reuses whatever is there.
        let automation = match UIAutomation::new() {
            Ok(a) => a,
            Err(e) => {
                tracing::debug!("UIAutomation::new failed ({e}), retrying without CoInitialize");
                UIAutomation::new_direct()
                    .map_err(|e| anyhow::anyhow!("UIAutomation init failed: {e}"))?
            }
        };
        let capture = Self { automation };
        capture.warm_up();
        Ok(capture)
    }

    /// Touch the UIA machinery once, at startup, so the first selection does
    /// not pay for it.
    ///
    /// Resolving the focused element and asking it for a text pattern brings up
    /// the cross-process proxies and marshalling that every later call reuses.
    /// Doing it here costs nothing anyone is waiting for; doing it lazily puts
    /// the whole initialisation inside the first capture, which is the one the
    /// user is most likely to be judging.
    fn warm_up(&self) {
        let started = std::time::Instant::now();
        if let Ok(focused) = self.automation.get_focused_element() {
            let _ = text_pattern(&focused);
        }
        tracing::debug!(
            took_ms = started.elapsed().as_millis() as u64,
            "warmed up UI Automation"
        );
    }

    /// Checks whether the element under the mouse position is an editable control.
    pub fn is_point_editable(&self, point: crate::types::Point) -> bool {
        self.point_editability(point, false) == PointEditability::Editable
    }

    /// Query only the leaf UIA control type at a screen point (no ancestor walk or TextPattern).
    pub fn control_type_at(&self, point: crate::types::Point) -> Option<ControlType> {
        let pt = uiautomation::types::Point::new(point.x, point.y);
        self.automation
            .element_from_point(pt)
            .ok()
            .and_then(|el| el.get_control_type().ok())
    }

    /// Evaluates the tri-state editability of the control at `point`.
    ///
    /// Distinguishes three states:
    /// - [`PointEditability::Editable`]: UIA positively identified an editable control
    ///   (`Edit`, `ComboBox`, `<div contenteditable="true">`, or native editable `Document`).
    /// - [`PointEditability::ReadOnly`]: UIA resolved the DOM/control tree at `point`
    ///   (e.g. `Image`, read-only `Text` / OCR overlay on an image, `Button`, or web
    ///   `RootWebArea` `Document`) and confirmed it is NOT editable.
    /// - [`PointEditability::Opaque`]: The window is opaque to UIA (e.g. WeChat DirectUI
    ///   `Pane`/`Window`), so the caller should fall back to cursor heuristics.
    pub fn point_editability(
        &self,
        point: crate::types::Point,
        is_ibeam: bool,
    ) -> PointEditability {
        crate::win::wake_chromium_uia(crate::win::window_from_point(point));

        let pt = uiautomation::types::Point::new(point.x, point.y);
        let Ok(element) = self.automation.element_from_point(pt) else {
            return PointEditability::Opaque;
        };
        let Ok(leaf_ct) = element.get_control_type() else {
            return PointEditability::Opaque;
        };

        if is_password_element(&element) {
            return PointEditability::Protected;
        }

        // 1. Explicitly non-editable visual / UI chrome controls (images, buttons, scrollbars, etc.)
        if is_non_editable_chrome(Some(leaf_ct)) {
            return PointEditability::ReadOnly;
        }

        // 2. Check the leaf element itself
        if is_element_editable(&element) {
            return PointEditability::Editable;
        }

        let mut saw_web = is_web_element(&element)
            || (leaf_ct == ControlType::Document && is_web_document_element(&element));
        let mut doc_element: Option<UIElement> = if leaf_ct == ControlType::Document {
            Some(element.clone())
        } else {
            None
        };

        // 3. Walk ancestors up to the Document / Window boundary.
        // Never treat an ancestor Document (such as Chromium's RootWebArea) as an
        // editable container: if the user is inside an input box or contenteditable
        // region, that container sits *below* the Document.
        if !matches!(leaf_ct, ControlType::Document | ControlType::Window)
            && let Ok(walker) = self.automation.get_control_view_walker()
        {
            let mut current = element.clone();
            for _ in 0..MAX_EDITABLE_ANCESTOR_WALK {
                let Ok(parent) = walker.get_parent(&current) else {
                    break;
                };
                let parent_ct = parent.get_control_type().ok();
                if is_web_element(&parent) {
                    saw_web = true;
                }
                if matches!(parent_ct, Some(ControlType::Document | ControlType::Window)) {
                    if parent_ct == Some(ControlType::Document) {
                        if is_web_document_element(&parent) {
                            saw_web = true;
                        }
                        doc_element = Some(parent);
                    }
                    break;
                }
                if is_password_element(&parent) {
                    return PointEditability::Protected;
                }
                if is_element_editable(&parent) {
                    return PointEditability::Editable;
                }
                current = parent;
            }
        }

        // 4. Query UIA TextPattern RangeFromPoint + UIA_IsReadOnlyAttributeId (40015).
        // In Chromium, Word, RichEdit, and WPF, this inspects the exact DOM/text node
        // at `pt` and reports `Some(false)` when editable or `Some(true)` when read-only.
        let readonly_attr = range_is_readonly_at_point(&element, pt).or_else(|| {
            doc_element
                .as_ref()
                .and_then(|doc| range_is_readonly_at_point(doc, pt))
        });

        if readonly_attr == Some(false) {
            return PointEditability::Editable;
        }

        // 5. Support canvas / overlay editors (Monaco, xterm.js, or custom editors)
        // where a focused editable control contains `point` or is a tiny proxy <textarea>.
        if is_ibeam && self.is_focused_editable_for_point(point) {
            return PointEditability::Editable;
        }

        if readonly_attr == Some(true) {
            return PointEditability::ReadOnly;
        }

        // 6. If UIA resolved into a web DOM tree (not a bare dormant Window/Pane),
        // or resolved a specific read-only control, the point is definitively read-only.
        if saw_web
            && (!matches!(leaf_ct, ControlType::Window | ControlType::Pane)
                || doc_element.is_some())
        {
            return PointEditability::ReadOnly;
        }

        if matches!(
            leaf_ct,
            ControlType::Text
                | ControlType::List
                | ControlType::ListItem
                | ControlType::Tree
                | ControlType::TreeItem
                | ControlType::DataGrid
                | ControlType::DataItem
                | ControlType::Table
                | ControlType::Header
                | ControlType::HeaderItem
        ) {
            return PointEditability::ReadOnly;
        }

        PointEditability::Opaque
    }

    fn is_focused_editable_for_point(&self, point: crate::types::Point) -> bool {
        let Ok(focused) = self.automation.get_focused_element() else {
            return false;
        };
        let Ok(ct) = focused.get_control_type() else {
            return false;
        };
        if matches!(
            ct,
            ControlType::Document | ControlType::Window | ControlType::Pane
        ) {
            return false;
        }
        if is_password_element(&focused) {
            return false;
        }
        if !is_element_editable(&focused) {
            return false;
        }
        let Ok(rect) = focused.get_bounding_rectangle() else {
            return false;
        };
        let width = rect.get_width();
        let height = rect.get_height();
        if width > 0
            && height > 0
            && point.x >= rect.get_left()
            && point.x <= rect.get_right()
            && point.y >= rect.get_top()
            && point.y <= rect.get_bottom()
        {
            return true;
        }
        if ct == ControlType::Edit && (0..=20).contains(&width) && (0..=20).contains(&height) {
            return true;
        }
        false
    }

    /// Hotkey-triggered UIA selection read:
    /// 1. Probe only the focused leaf (covers keyboard-only selections quickly).
    /// 2. If the mouse rests inside the foreground window, probe under the cursor (matching
    ///    the mouse-drag fast path on Chromium/Electron apps without walking huge focus subtrees).
    /// 3. Otherwise (or if still unlocated), walk ancestors of the already-fetched focused element.
    pub fn capture_for_hotkey(&self, mouse: crate::types::Point, cursor_in_fg: bool) -> UiaAttempt {
        let target_hwnd = if cursor_in_fg {
            Some(crate::win::window_from_point(mouse))
        } else {
            crate::win::foreground_window()
        };
        let woken_now = target_hwnd.is_some_and(crate::win::wake_chromium_uia);
        let mut attempt = self.capture_for_hotkey_once(mouse, cursor_in_fg);
        if woken_now && is_chromium_cold_miss(&attempt) {
            for retry in 0..CHROMIUM_WAKE_RETRIES {
                std::thread::sleep(CHROMIUM_WAKE_RETRY_DELAY);
                attempt = self.capture_for_hotkey_once(mouse, cursor_in_fg);
                if !is_chromium_cold_miss(&attempt) {
                    tracing::debug!(
                        retry = retry + 1,
                        "Chromium UIA hotkey retry succeeded after cold wake"
                    );
                    break;
                }
            }
            if is_chromium_cold_miss(&attempt) {
                attempt.chromium_cold_woke = true;
                tracing::debug!(
                    control_type = ?attempt.control_type,
                    "Chromium UIA still warming up after cold wake hotkey retries"
                );
            }
        }
        attempt
    }

    fn capture_for_hotkey_once(
        &self,
        mouse: crate::types::Point,
        cursor_in_fg: bool,
    ) -> UiaAttempt {
        let focused = self
            .automation
            .get_focused_element()
            .inspect_err(|e| tracing::debug!("no focused element: {e}"))
            .ok();
        let focused_ct = focused.as_ref().and_then(|el| el.get_control_type().ok());
        let allow_focused_edit = !is_non_editable_chrome(focused_ct);
        let mut chain_editable = focused
            .as_ref()
            .is_some_and(|el| allow_focused_edit && is_element_editable(el));
        let mut focused_text_only = None;
        let mut focused_range_editable = None;
        let mut without_pattern = 0usize;

        if let Some(el) = focused.as_ref() {
            if is_password_element(el) {
                return UiaAttempt {
                    control_type: focused_ct,
                    focused_editable: Some(false),
                    outcome: None,
                    text_only: None,
                    is_password: true,
                    chromium_cold_woke: false,
                };
            }
            tracing::debug!(control_type = ?focused_ct, "focused element (hotkey leaf probe)");
            let probe = try_text_pattern(el, true, chain_editable);
            merge_range_editable(&mut focused_range_editable, probe.range_editable);
            match probe.read {
                RangeRead::Located(outcome) => {
                    return UiaAttempt {
                        control_type: focused_ct,
                        focused_editable: Some(outcome.is_editable),
                        outcome: Some(*outcome),
                        text_only: None,
                        is_password: false,
                        chromium_cold_woke: false,
                    };
                }
                RangeRead::Protected => {
                    return UiaAttempt {
                        control_type: focused_ct,
                        focused_editable: Some(false),
                        outcome: None,
                        text_only: None,
                        is_password: true,
                        chromium_cold_woke: false,
                    };
                }
                RangeRead::TextOnly(text) => focused_text_only = Some(text),
                RangeRead::NoPattern => without_pattern += 1,
                RangeRead::Nothing => {}
            }
        }

        let mut cursor_ct = None;
        let mut cursor_text_only = None;
        let mut cursor_range_editable = None;
        if cursor_in_fg {
            let (c_ct, cursor_probe) = self.under_cursor(mouse);
            merge_range_editable(&mut cursor_range_editable, cursor_probe.range_editable);
            match cursor_probe.read {
                RangeRead::Located(outcome) => {
                    return UiaAttempt {
                        control_type: c_ct,
                        focused_editable: Some(outcome.is_editable),
                        outcome: Some(*outcome),
                        text_only: None,
                        is_password: false,
                        chromium_cold_woke: false,
                    };
                }
                RangeRead::Protected => {
                    return UiaAttempt {
                        control_type: c_ct,
                        focused_editable: Some(false),
                        outcome: None,
                        text_only: None,
                        is_password: true,
                        chromium_cold_woke: false,
                    };
                }
                RangeRead::TextOnly(text) => cursor_text_only = Some(text),
                RangeRead::NoPattern | RangeRead::Nothing => {}
            }
            cursor_ct = c_ct;
        }

        let has_focused = focused.is_some();
        if let Some(el) = focused
            && let Ok(walker) = self.automation.get_control_view_walker()
        {
            let is_web = is_web_element(&el);
            let mut current = el;
            for depth in 0..ancestor_walk_limit(is_web) {
                let Ok(parent) = walker.get_parent(&current) else {
                    tracing::debug!(depth, "ancestor walk ran out of parents");
                    break;
                };
                current = parent;
                let ct = current.get_control_type().ok();
                let is_doc_or_win = matches!(ct, Some(ControlType::Document | ControlType::Window));
                if !is_doc_or_win && is_password_element(&current) {
                    return UiaAttempt {
                        control_type: focused_ct,
                        focused_editable: Some(false),
                        outcome: None,
                        text_only: None,
                        is_password: true,
                        chromium_cold_woke: false,
                    };
                }
                if should_probe_ancestor(is_web, ct) {
                    if !is_doc_or_win && allow_focused_edit {
                        chain_editable = chain_editable || is_element_editable(&current);
                    }
                    let probe = try_text_pattern(&current, false, chain_editable);
                    merge_range_editable(&mut focused_range_editable, probe.range_editable);
                    match probe.read {
                        RangeRead::Located(outcome) => {
                            tracing::debug!("found selection {} level(s) above focus", depth + 1);
                            return UiaAttempt {
                                control_type: focused_ct,
                                focused_editable: Some(outcome.is_editable),
                                outcome: Some(*outcome),
                                text_only: None,
                                is_password: false,
                                chromium_cold_woke: false,
                            };
                        }
                        RangeRead::Protected => {
                            return UiaAttempt {
                                control_type: focused_ct,
                                focused_editable: Some(false),
                                outcome: None,
                                text_only: None,
                                is_password: true,
                                chromium_cold_woke: false,
                            };
                        }
                        RangeRead::TextOnly(text) if focused_text_only.is_none() => {
                            tracing::debug!(
                                "text {} level(s) above focus, but no geometry",
                                depth + 1
                            );
                            focused_text_only = Some(text);
                        }
                        RangeRead::NoPattern => without_pattern += 1,
                        _ => {}
                    }
                }
                if is_doc_or_win {
                    break;
                }
            }
        }

        if without_pattern > 0 {
            tracing::debug!(
                elements = without_pattern,
                "no TextPattern on focused element or ancestors; falling back"
            );
        }

        if focused_range_editable.is_none() {
            focused_range_editable = cursor_range_editable;
        }
        let focused_editable = has_focused
            .then(|| {
                resolve_focused_editable(
                    !allow_focused_edit,
                    chain_editable,
                    focused_range_editable,
                )
            })
            .flatten();

        UiaAttempt {
            control_type: resolve_fallback_control_type(cursor_ct, focused_ct),
            outcome: None,
            text_only: focused_text_only.or(cursor_text_only),
            focused_editable,
            is_password: false,
            chromium_cold_woke: false,
        }
    }

    /// Read the current selection, starting from whatever sits under the mouse
    /// (where the user actually interacted) and falling back to the focused element.
    ///
    /// `mouse` is where the gesture ended.
    pub fn capture(&self, mouse: crate::types::Point) -> UiaAttempt {
        let woken_now = crate::win::wake_chromium_uia(crate::win::window_from_point(mouse));
        let mut attempt = self.capture_once(mouse);
        if woken_now && is_chromium_cold_miss(&attempt) {
            for retry in 0..CHROMIUM_WAKE_RETRIES {
                std::thread::sleep(CHROMIUM_WAKE_RETRY_DELAY);
                attempt = self.capture_once(mouse);
                if !is_chromium_cold_miss(&attempt) {
                    tracing::debug!(
                        retry = retry + 1,
                        "Chromium UIA retry succeeded after cold wake"
                    );
                    if crate::diag_log::is_verbose() {
                        crate::diag_log::log_entry(
                            "DEBUG",
                            "capture",
                            &format!(
                                "Chromium UIA cold-wake retry #{} resolved ({:?})",
                                retry + 1,
                                attempt.control_type
                            ),
                        );
                    }
                    break;
                }
            }
            if is_chromium_cold_miss(&attempt) {
                attempt.chromium_cold_woke = true;
                tracing::debug!(
                    control_type = ?attempt.control_type,
                    "Chromium UIA still warming up after cold wake retries"
                );
                if crate::diag_log::is_verbose() {
                    crate::diag_log::log_entry(
                        "DEBUG",
                        "capture",
                        &format!(
                            "Chromium UIA still cold after {CHROMIUM_WAKE_RETRIES} retries ({:?})",
                            attempt.control_type
                        ),
                    );
                }
            }
        }
        attempt
    }

    fn capture_once(&self, mouse: crate::types::Point) -> UiaAttempt {
        let (cursor_ct, cursor_probe) = self.under_cursor(mouse);
        match cursor_probe.read {
            RangeRead::Located(outcome) => {
                return UiaAttempt {
                    control_type: cursor_ct,
                    outcome: Some(*outcome),
                    text_only: None,
                    focused_editable: None,
                    is_password: false,
                    chromium_cold_woke: false,
                };
            }
            RangeRead::Protected => {
                return UiaAttempt {
                    control_type: cursor_ct,
                    outcome: None,
                    text_only: None,
                    focused_editable: Some(false),
                    is_password: true,
                    chromium_cold_woke: false,
                };
            }
            RangeRead::TextOnly(text) => {
                let mut attempt = self.at_focus();
                if attempt.is_password {
                    return attempt;
                }
                // If focus element provided geometry-located outcome, prefer it
                if attempt.outcome.is_some() {
                    return attempt;
                }
                // When both are TextOnly, prioritize cursor text (where the user actually interacted)
                attempt.text_only = Some(text);
                return attempt;
            }
            RangeRead::NoPattern | RangeRead::Nothing => {}
        }

        if should_skip_focus_fallback(cursor_ct) {
            return UiaAttempt {
                control_type: cursor_ct,
                ..UiaAttempt::default()
            };
        }

        let mut attempt = self.at_focus();
        attempt.control_type = resolve_fallback_control_type(cursor_ct, attempt.control_type);
        attempt
    }

    /// Walk up from the element under the cursor.
    fn under_cursor(&self, mouse: crate::types::Point) -> (Option<ControlType>, PatternProbe) {
        let point = uiautomation::types::Point::new(mouse.x, mouse.y);
        let Ok(element) = self.automation.element_from_point(point) else {
            tracing::debug!(x = mouse.x, y = mouse.y, "no element under the cursor");
            return (
                None,
                PatternProbe {
                    read: RangeRead::Nothing,
                    range_editable: None,
                },
            );
        };
        let leaf_ct = element.get_control_type().ok();
        tracing::debug!(control_type = ?leaf_ct, "element under the cursor");

        if is_password_element(&element) {
            return (
                leaf_ct,
                PatternProbe {
                    read: RangeRead::Protected,
                    range_editable: Some(false),
                },
            );
        }

        let is_web = is_web_element(&element);
        let mut chain_editable = is_element_editable(&element);
        let mut text_only = None;
        let mut range_editable = None;
        let probe = try_text_pattern(&element, true, chain_editable);
        merge_range_editable(&mut range_editable, probe.range_editable);
        match probe.read {
            RangeRead::Located(outcome) => {
                let out_ed = outcome.is_editable;
                return (
                    leaf_ct,
                    PatternProbe {
                        read: RangeRead::Located(outcome),
                        range_editable: Some(out_ed),
                    },
                );
            }
            RangeRead::TextOnly(text) => text_only = Some(text),
            _ => {}
        }

        let Ok(walker) = self.automation.get_control_view_walker() else {
            return (
                leaf_ct,
                PatternProbe {
                    read: finish(text_only),
                    range_editable,
                },
            );
        };
        let mut current = element;
        for depth in 0..ancestor_walk_limit(is_web) {
            let Ok(parent) = walker.get_parent(&current) else {
                break;
            };
            current = parent;
            let ct = current.get_control_type().ok();
            let is_doc_or_win = matches!(ct, Some(ControlType::Document | ControlType::Window));
            if !is_doc_or_win && is_password_element(&current) {
                return (
                    leaf_ct,
                    PatternProbe {
                        read: RangeRead::Protected,
                        range_editable: Some(false),
                    },
                );
            }
            if should_probe_ancestor(is_web, ct) {
                if !is_doc_or_win {
                    chain_editable = chain_editable || is_element_editable(&current);
                }
                let probe = try_text_pattern(&current, false, chain_editable);
                merge_range_editable(&mut range_editable, probe.range_editable);
                match probe.read {
                    RangeRead::Located(outcome) => {
                        tracing::debug!("found selection {} level(s) above the cursor", depth + 1);
                        let out_ed = outcome.is_editable;
                        return (
                            leaf_ct,
                            PatternProbe {
                                read: RangeRead::Located(outcome),
                                range_editable: Some(out_ed),
                            },
                        );
                    }
                    RangeRead::TextOnly(text) if text_only.is_none() => text_only = Some(text),
                    _ => {}
                }
            }
            if is_doc_or_win {
                break;
            }
        }
        (
            leaf_ct,
            PatternProbe {
                read: finish(text_only),
                range_editable,
            },
        )
    }

    /// Read the current selection from the focused element, if any.
    fn at_focus(&self) -> UiaAttempt {
        let Ok(focused) = self
            .automation
            .get_focused_element()
            .inspect_err(|e| tracing::debug!("no focused element: {e}"))
        else {
            return UiaAttempt::default();
        };

        let control_type = focused.get_control_type().ok();
        let mut attempt = UiaAttempt {
            control_type,
            ..UiaAttempt::default()
        };

        tracing::debug!(?control_type, "focused element");

        if is_password_element(&focused) {
            attempt.focused_editable = Some(false);
            attempt.is_password = true;
            return attempt;
        }

        let allow_focused_edit = !is_non_editable_chrome(control_type);
        let mut chain_editable = allow_focused_edit && is_element_editable(&focused);
        let mut range_editable = None;
        let mut without_pattern = 0usize;
        let probe = try_text_pattern(&focused, true, chain_editable);
        merge_range_editable(&mut range_editable, probe.range_editable);
        match probe.read {
            RangeRead::Located(outcome) => {
                attempt.focused_editable = Some(outcome.is_editable);
                attempt.outcome = Some(*outcome);
                return attempt;
            }
            RangeRead::Protected => {
                attempt.focused_editable = Some(false);
                attempt.is_password = true;
                return attempt;
            }
            RangeRead::TextOnly(text) => attempt.text_only = Some(text),
            RangeRead::NoPattern => without_pattern += 1,
            RangeRead::Nothing => {}
        }

        let Ok(walker) = self.automation.get_control_view_walker() else {
            attempt.focused_editable =
                resolve_focused_editable(!allow_focused_edit, chain_editable, range_editable);
            return attempt;
        };
        let is_web = is_web_element(&focused);
        let mut current = focused;
        for depth in 0..ancestor_walk_limit(is_web) {
            let Ok(parent) = walker.get_parent(&current) else {
                tracing::debug!(depth, "ancestor walk ran out of parents");
                break;
            };
            current = parent;
            let ct = current.get_control_type().ok();
            let is_doc_or_win = matches!(ct, Some(ControlType::Document | ControlType::Window));
            if !is_doc_or_win && is_password_element(&current) {
                attempt.focused_editable = Some(false);
                attempt.is_password = true;
                attempt.text_only = None;
                return attempt;
            }
            if should_probe_ancestor(is_web, ct) {
                if !is_doc_or_win && allow_focused_edit {
                    chain_editable = chain_editable || is_element_editable(&current);
                }
                let probe = try_text_pattern(&current, false, chain_editable);
                merge_range_editable(&mut range_editable, probe.range_editable);
                match probe.read {
                    RangeRead::Located(outcome) => {
                        tracing::debug!("found selection {} level(s) above focus", depth + 1);
                        attempt.focused_editable = Some(outcome.is_editable);
                        attempt.outcome = Some(*outcome);
                        return attempt;
                    }
                    RangeRead::TextOnly(text) if attempt.text_only.is_none() => {
                        tracing::debug!("text {} level(s) above focus, but no geometry", depth + 1);
                        attempt.text_only = Some(text);
                    }
                    RangeRead::NoPattern => without_pattern += 1,
                    _ => {}
                }
            }
            if is_doc_or_win {
                break;
            }
        }

        if without_pattern > 0 {
            tracing::debug!(
                elements = without_pattern,
                "no TextPattern on the focused element or any ancestor; \
                 this app is opaque to UI Automation"
            );
        }
        attempt.focused_editable =
            resolve_focused_editable(!allow_focused_edit, chain_editable, range_editable);
        attempt
    }
}

fn should_skip_focus_fallback(cursor_ct: Option<ControlType>) -> bool {
    matches!(
        cursor_ct,
        Some(
            ControlType::Button
                | ControlType::SplitButton
                | ControlType::ScrollBar
                | ControlType::Slider
                | ControlType::ProgressBar
                | ControlType::Thumb
                | ControlType::ToolBar
                | ControlType::Menu
                | ControlType::MenuBar
                | ControlType::MenuItem
                | ControlType::Tab
                | ControlType::TabItem
                | ControlType::CheckBox
                | ControlType::RadioButton
                | ControlType::StatusBar
                | ControlType::TitleBar
                | ControlType::Separator
                | ControlType::Header
                | ControlType::HeaderItem
        )
    )
}

fn is_password_element(element: &UIElement) -> bool {
    let raw: &IUIAutomationElement = element.as_ref();
    // SAFETY: documented UIA property getter returning a BOOL.
    unsafe { raw.CurrentIsPassword() }
        .map(|b| b.as_bool())
        .unwrap_or(false)
}

fn ancestor_walk_limit(is_web: bool) -> usize {
    if is_web {
        MAX_WEB_ANCESTOR_WALK
    } else {
        MAX_ANCESTOR_WALK
    }
}

fn should_probe_ancestor(is_web: bool, ct: Option<ControlType>) -> bool {
    !is_web || matches!(ct, Some(ControlType::Edit | ControlType::Document))
}

fn merge_range_editable(slot: &mut Option<bool>, next: Option<bool>) {
    match next {
        Some(true) => *slot = Some(true),
        Some(false) if slot.is_none() => *slot = Some(false),
        _ => {}
    }
}

fn resolve_focused_editable(
    is_chrome: bool,
    chain_editable: bool,
    range_editable: Option<bool>,
) -> Option<bool> {
    if is_chrome {
        Some(false)
    } else if chain_editable || range_editable == Some(true) {
        Some(true)
    } else if range_editable == Some(false) {
        Some(false)
    } else {
        None
    }
}

fn is_non_editable_chrome(ct: Option<ControlType>) -> bool {
    matches!(
        ct,
        Some(
            ControlType::Image
                | ControlType::Button
                | ControlType::ScrollBar
                | ControlType::Slider
                | ControlType::ProgressBar
                | ControlType::Thumb
                | ControlType::ToolBar
                | ControlType::Menu
                | ControlType::MenuBar
                | ControlType::MenuItem
                | ControlType::Tab
                | ControlType::TabItem
                | ControlType::CheckBox
                | ControlType::RadioButton
                | ControlType::StatusBar
                | ControlType::TitleBar
                | ControlType::Separator
                | ControlType::Hyperlink
        )
    )
}

/// An element's text pattern, whichever version it publishes.
///
/// Both are asked because an element may answer only one, and which one is not
/// predictable from anything else about it. See [`UIA_TEXT_PATTERN2_ID`].
pub(super) fn text_pattern(element: &UIElement) -> Option<UITextPattern> {
    // An unsupported pattern comes back as an error carrying HRESULT 0 — UIA
    // returns S_OK with a null pattern pointer, and the crate has nowhere else
    // to put that.
    if let Ok(pattern) = element.get_pattern::<UITextPattern>() {
        return Some(pattern);
    }

    let raw: &IUIAutomationElement = element.as_ref();
    // SAFETY: a documented request for one pattern id; a null result is
    // reported as an error rather than handed back.
    let unknown = unsafe { raw.GetCurrentPattern(UIA_PATTERN_ID(UIA_TEXT_PATTERN2_ID)) }.ok()?;
    let pattern = UITextPattern::try_from(unknown).ok()?;
    tracing::debug!("this element publishes TextPattern2 but not TextPattern");
    Some(pattern)
}

fn resolve_fallback_control_type(
    cursor_ct: Option<ControlType>,
    focus_ct: Option<ControlType>,
) -> Option<ControlType> {
    if matches!(
        cursor_ct,
        Some(ControlType::Text | ControlType::Edit | ControlType::Document | ControlType::Group)
    ) {
        return cursor_ct;
    }
    if cursor_ct.is_some()
        && matches!(
            focus_ct,
            None | Some(ControlType::Document | ControlType::Window | ControlType::Pane)
        )
    {
        return cursor_ct;
    }
    focus_ct
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_control_type_editability() {
        // Edit & ComboBox are always editable
        assert!(is_control_type_and_pattern_editable(
            ControlType::Edit,
            false,
            false
        ));
        assert!(is_control_type_and_pattern_editable(
            ControlType::ComboBox,
            false,
            false
        ));

        // Text is never editable
        assert!(!is_control_type_and_pattern_editable(
            ControlType::Text,
            true,
            false
        ));

        // Document & Custom respect ValuePattern & is_readonly
        assert!(is_control_type_and_pattern_editable(
            ControlType::Document,
            true,
            false
        ));
        assert!(!is_control_type_and_pattern_editable(
            ControlType::Document,
            true,
            true
        ));
        assert!(!is_control_type_and_pattern_editable(
            ControlType::Document,
            false,
            false
        ));

        assert!(is_control_type_and_pattern_editable(
            ControlType::Custom,
            true,
            false
        ));
        assert!(!is_control_type_and_pattern_editable(
            ControlType::Custom,
            true,
            true
        ));

        // Desktop / File Manager shell containers must NEVER be editable even with non-readonly ValuePattern
        assert!(!is_control_type_and_pattern_editable(
            ControlType::ListItem,
            true,
            false
        ));
        assert!(!is_control_type_and_pattern_editable(
            ControlType::List,
            true,
            false
        ));
        assert!(!is_control_type_and_pattern_editable(
            ControlType::Pane,
            true,
            false
        ));
        assert!(!is_control_type_and_pattern_editable(
            ControlType::Group,
            true,
            false
        ));
        assert!(!is_control_type_and_pattern_editable(
            ControlType::Window,
            true,
            false
        ));
        assert!(!is_control_type_and_pattern_editable(
            ControlType::Button,
            true,
            false
        ));
        assert!(!is_control_type_and_pattern_editable(
            ControlType::ScrollBar,
            true,
            false
        ));

        // Readonly Edit / ComboBox controls must not be treated as editable
        assert!(!is_control_type_and_pattern_editable(
            ControlType::Edit,
            true,
            true
        ));
        assert!(!is_control_type_and_pattern_editable(
            ControlType::ComboBox,
            true,
            true
        ));
        assert!(is_control_type_and_pattern_editable(
            ControlType::Edit,
            true,
            false
        ));
    }

    #[test]
    fn test_url_like_value_detection() {
        assert!(is_url_like_value("https://www.feishu.cn/messenger/"));
        assert!(is_url_like_value("chrome-extension://abcdef/index.html"));
        assert!(is_url_like_value("file:///C:/Users/test/image.png"));
        assert!(is_url_like_value("about:blank"));
        assert!(is_url_like_value("data:text/html,<h1>Hi</h1>"));
        assert!(is_url_like_value("blob:https://feishu.cn/1234-5678"));
        assert!(is_url_like_value("bytedance://image_viewer"));
        assert!(!is_url_like_value(""));
        assert!(!is_url_like_value("Hello world"));
        assert!(!is_url_like_value("first line\nhttps://example.com"));
    }

    #[test]
    fn fallback_control_type_prefers_text_bearing_cursor_over_stale_focus() {
        assert_eq!(
            resolve_fallback_control_type(Some(ControlType::Text), Some(ControlType::Button)),
            Some(ControlType::Text)
        );
        assert_eq!(
            resolve_fallback_control_type(Some(ControlType::Edit), Some(ControlType::Button)),
            Some(ControlType::Edit)
        );
        assert_eq!(
            resolve_fallback_control_type(
                Some(ControlType::ScrollBar),
                Some(ControlType::Document)
            ),
            Some(ControlType::ScrollBar)
        );
        assert_eq!(
            resolve_fallback_control_type(Some(ControlType::Pane), Some(ControlType::Button)),
            Some(ControlType::Button)
        );
    }

    #[test]
    fn focused_editable_verdict_is_tristate() {
        assert_eq!(
            resolve_focused_editable(true, true, Some(true)),
            Some(false)
        );
        assert_eq!(resolve_focused_editable(false, true, None), Some(true));
        assert_eq!(
            resolve_focused_editable(false, false, Some(true)),
            Some(true)
        );
        assert_eq!(
            resolve_focused_editable(false, false, Some(false)),
            Some(false)
        );
        assert_eq!(resolve_focused_editable(false, false, None), None);
    }

    #[test]
    fn web_fast_climb_skips_layout_containers_and_probes_edit_and_document() {
        assert_eq!(ancestor_walk_limit(false), MAX_ANCESTOR_WALK);
        assert_eq!(ancestor_walk_limit(true), MAX_WEB_ANCESTOR_WALK);

        assert!(should_probe_ancestor(false, Some(ControlType::Group)));
        assert!(should_probe_ancestor(false, Some(ControlType::Hyperlink)));

        assert!(!should_probe_ancestor(true, Some(ControlType::Group)));
        assert!(!should_probe_ancestor(true, Some(ControlType::Pane)));
        assert!(!should_probe_ancestor(true, Some(ControlType::Hyperlink)));
        assert!(!should_probe_ancestor(true, Some(ControlType::Window)));
        assert!(!should_probe_ancestor(true, None));
        assert!(should_probe_ancestor(true, Some(ControlType::Edit)));
        assert!(should_probe_ancestor(true, Some(ControlType::Document)));
    }

    #[test]
    fn focus_fallback_skips_chrome_controls_but_allows_text_containers() {
        for chrome in [
            ControlType::Button,
            ControlType::ScrollBar,
            ControlType::Slider,
            ControlType::TabItem,
            ControlType::MenuItem,
            ControlType::CheckBox,
            ControlType::RadioButton,
            ControlType::TitleBar,
        ] {
            assert!(
                should_skip_focus_fallback(Some(chrome)),
                "should skip focus fallback on {chrome:?}"
            );
        }
        for allowed in [
            ControlType::Text,
            ControlType::Edit,
            ControlType::Document,
            ControlType::Pane,
            ControlType::Window,
            ControlType::Group,
            ControlType::Hyperlink,
        ] {
            assert!(
                !should_skip_focus_fallback(Some(allowed)),
                "should allow focus fallback on {allowed:?}"
            );
        }
        assert!(!should_skip_focus_fallback(None));
    }

    #[test]
    fn chromium_cold_miss_matches_only_empty_non_password_containers() {
        for ct in [
            None,
            Some(ControlType::Pane),
            Some(ControlType::Window),
            Some(ControlType::Document),
            Some(ControlType::Custom),
        ] {
            let attempt = UiaAttempt {
                control_type: ct,
                ..UiaAttempt::default()
            };
            assert!(
                is_chromium_cold_miss(&attempt),
                "expected cold miss for {ct:?}"
            );
        }

        for chrome in [
            ControlType::Button,
            ControlType::TabItem,
            ControlType::ScrollBar,
            ControlType::Text,
            ControlType::Edit,
        ] {
            let attempt = UiaAttempt {
                control_type: Some(chrome),
                ..UiaAttempt::default()
            };
            assert!(
                !is_chromium_cold_miss(&attempt),
                "expected non-cold-miss for {chrome:?}"
            );
        }

        let with_text = UiaAttempt {
            control_type: Some(ControlType::Pane),
            text_only: Some("hello".into()),
            ..UiaAttempt::default()
        };
        assert!(!is_chromium_cold_miss(&with_text));

        let with_password = UiaAttempt {
            control_type: Some(ControlType::Pane),
            is_password: true,
            ..UiaAttempt::default()
        };
        assert!(!is_chromium_cold_miss(&with_password));
    }
}
