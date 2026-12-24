//! Selection capture: strategies plus the fallback chain that sequences them.

pub mod clipboard;
pub mod legacy;
pub mod ole;
pub mod text;
pub mod uia;

use std::sync::Arc;

use crate::hook::gesture::Trigger;
use crate::manifest::{CompiledRules, EditablePolicy, EffectiveWindowProfile};
use crate::types::{CaptureMethod, Point, PosLevel, Selection};
use crate::win;

/// Runs capture strategies in order of decreasing fidelity.
///
/// Apartment-bound (it owns a COM object) and the clipboard tier blocks for up
/// to half a second, so this belongs on a dedicated capture thread — never the
/// UI thread.
pub struct Engine {
    uia: Option<uia::UiaCapture>,
    clipboard: clipboard::ClipboardTier,
    clipboard_enabled: bool,
    rules: Arc<CompiledRules>,
}

impl Engine {
    pub fn new() -> Self {
        // Before anything needs it: the first clipboard read is as much a race
        // as every one after it, and should not also be paying to start a
        // thread. See `ole`.
        ole::warm_up();

        let uia = match uia::UiaCapture::new() {
            Ok(u) => Some(u),
            Err(e) => {
                // Not fatal: the clipboard tier still works, we just lose
                // geometry and have to anchor off the mouse.
                tracing::warn!("UIA unavailable, degrading to clipboard capture: {e}");
                None
            }
        };
        Self {
            uia,
            clipboard: clipboard::ClipboardTier,
            clipboard_enabled: false,
            rules: Arc::new(CompiledRules::default()),
        }
    }

    /// Turn the clipboard fallback off.
    ///
    /// Worth exposing to users: it is the only tier that perturbs global state,
    /// and some people would rather lose coverage than have their clipboard
    /// touched.
    pub fn set_clipboard_enabled(&mut self, enabled: bool) {
        self.clipboard_enabled = enabled;
    }

    /// Set application capture strategy rules (local rules only).
    pub fn set_app_rules(&mut self, rules: Vec<crate::rules::AppRule>) {
        self.rules = Arc::new(CompiledRules::from_local(&rules, &[]));
    }

    /// Set the unified compiled ruleset (user overrides + active subscriptions).
    pub fn set_compiled_rules(&mut self, rules: Arc<CompiledRules>) {
        self.rules = rules;
    }

    /// Capture the selection a completed gesture just produced.
    ///
    /// `triggered_by_user` marks an explicit user-driven capture (e.g. hotkey)
    /// rather than an automatic gesture. It relaxes the clipboard tier's guards, since an explicit
    /// request carries intent that an automatic mouse drag does not.
    pub fn capture(&self, trigger: &Trigger, triggered_by_user: bool) -> Option<Selection> {
        let capture_started = std::time::Instant::now();
        let hwnd = win::foreground_window()?;
        let trigger_hwnd = win::to_hwnd(trigger.hwnd);
        if !triggered_by_user
            && (win::is_current_process_window(hwnd)
                || win::is_current_process_window(trigger_hwnd))
        {
            tracing::debug!("gesture inside MioClip's own window; ignoring");
            return None;
        }
        let process = win::process_name(hwnd).unwrap_or_default();
        let is_ibeam =
            win::is_cursor_ibeam(trigger.down_cursor) || win::is_cursor_ibeam(trigger.up_cursor);

        let point_hwnd = win::window_from_point(trigger.mouse_end);
        let start_hwnd = win::window_from_point(trigger.mouse_start);
        let drag_overshot_window = trigger.kind == crate::hook::gesture::TriggerKind::Drag
            && !point_hwnd.is_invalid()
            && !win::same_root_window(point_hwnd, hwnd);

        let fg_snap = win::window_snapshot(hwnd, Some(&process));
        let snap_other = |h: windows::Win32::Foundation::HWND| {
            (h != hwnd && !h.is_invalid() && !h.0.is_null()).then(|| win::window_snapshot(h, None))
        };
        let trigger_snap = snap_other(trigger_hwnd);
        let point_snap = snap_other(point_hwnd);
        let start_snap = if start_hwnd == point_hwnd {
            point_snap.clone()
        } else {
            snap_other(start_hwnd)
        };
        let effective_point_snap = if drag_overshot_window {
            start_snap.as_ref()
        } else {
            point_snap.as_ref()
        };

        let profile = self.rules.resolve_capture_profile(
            &fg_snap,
            trigger_snap.as_ref(),
            effective_point_snap,
            start_snap.as_ref(),
            effective_point_snap,
        );

        // When triggered by user hotkey, bypass gesture heuristics and proceed to capture.
        if !triggered_by_user && !is_ibeam {
            if win::is_desktop_or_taskbar_window(hwnd)
                || (!start_hwnd.is_invalid() && win::is_desktop_or_taskbar_window(start_hwnd))
                || (!drag_overshot_window
                    && !point_hwnd.is_invalid()
                    && win::is_desktop_or_taskbar_window(point_hwnd))
                || (trigger.hwnd != 0 && win::is_desktop_or_taskbar_window(trigger_hwnd))
            {
                tracing::debug!(
                    process = %process,
                    "gesture on Windows Desktop or Taskbar with non-IBeam cursor; ignoring"
                );
                return None;
            }

            if profile.suppress_non_ibeam {
                tracing::debug!(
                    process = %process,
                    "gesture suppressed by rule with non-IBeam cursor; ignoring"
                );
                return None;
            }

            if !profile.client_insets.is_zero()
                && (!win::is_point_inside_client_insets(
                    hwnd,
                    trigger.mouse_start,
                    profile.client_insets,
                ) || (trigger.kind != crate::hook::gesture::TriggerKind::Drag
                    && !win::is_point_inside_client_insets(
                        hwnd,
                        trigger.mouse_end,
                        profile.client_insets,
                    )))
            {
                tracing::debug!(
                    process = %process,
                    "non-IBeam gesture outside adapter clientInsets; ignoring"
                );
                return None;
            }
        }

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

        let prefer_place = match profile.prefer_place {
            crate::manifest::BarPlacePolicy::Below => Some(crate::types::Place::Below),
            crate::manifest::BarPlacePolicy::Above => Some(crate::types::Place::Above),
            _ => None,
        };

        let effective_point_hwnd = if drag_overshot_window {
            start_hwnd
        } else {
            point_hwnd
        };

        // Fast path for auto-copy adapters that skip UIA (e.g. Herdr GPUI terminal).
        // Run before `resolve_win32_target_probe` so cross-process probes cannot
        // consume the `autoCopyMs` polling window on cold wakeup.
        let auto_copy_eligible = profile.auto_copy_ms.filter(|&ms| ms > 0).is_some()
            && !triggered_by_user
            && win::same_root_window(trigger_hwnd, hwnd)
            && trigger.clipboard_sequence != 0
            && profile.mode != Some(crate::rules::AppCaptureMode::PureUia)
            && (self.clipboard_enabled
                || profile.mode == Some(crate::rules::AppCaptureMode::Aggressive));
        if trigger.kind != crate::hook::gesture::TriggerKind::Hold
            && profile.uia_skip
            && auto_copy_eligible
            && let Some(auto_ms) = profile.auto_copy_ms
            && let Some(text) = clipboard::read_auto_copy(trigger, auto_ms)
        {
            let (is_editable, _) = self.resolve_editability(
                hwnd,
                trigger,
                trigger_hwnd,
                effective_point_hwnd,
                &process,
                &profile,
                is_ibeam,
                None,
            );
            tracing::debug!(
                process = %process,
                auto_ms,
                elapsed_ms = win::tick_count().wrapping_sub(trigger.release_ms),
                chars = text.chars().count(),
                "captured text via auto-copy (uia skipped)"
            );
            return Some(Selection {
                text,
                is_editable,
                prefer_place,
                process,
                hwnd: hwnd.0 as isize,
                mouse_start: trigger.mouse_start,
                mouse_end: trigger.mouse_end,
                trigger_kind: Some(trigger.kind),
                method: CaptureMethod::Clipboard,
                pos_level: trigger.fallback_pos_level,
                ..Default::default()
            });
        }

        let win32_probe = legacy::resolve_win32_target_probe(
            hwnd,
            trigger.kind,
            triggered_by_user,
            drag_overshot_window,
            start_hwnd,
            point_hwnd,
            win::focused_window_in_thread(hwnd),
            legacy::WIN32_MSG_TIMEOUT_MS,
        );
        // Block classic Win32/WinForms/Delphi password boxes before UIA or Hold can touch them.
        if win32_probe
            .as_ref()
            .is_some_and(|p| p.password == legacy::PasswordState::Protected)
        {
            let class = win32_probe.as_ref().map(|p| p.class.as_str()).unwrap_or("");
            tracing::debug!(
                process = %process,
                class = %class,
                "blocked Win32 password control before UIA"
            );
            if crate::diag_log::is_verbose() {
                crate::diag_log::log_entry(
                    "DEBUG",
                    "capture",
                    &format!("blocked password control ({class}) pre-UIA"),
                );
            }
            return None;
        }

        // Fast path for Hold gestures: no selected text to extract.
        if trigger.kind == crate::hook::gesture::TriggerKind::Hold {
            let (is_editable, is_uia) = self.resolve_editability(
                hwnd,
                trigger,
                trigger_hwnd,
                effective_point_hwnd,
                &process,
                &profile,
                is_ibeam,
                win32_probe.as_ref(),
            );

            if !is_editable {
                tracing::debug!(
                    process = %process,
                    x = trigger.mouse_end.x,
                    y = trigger.mouse_end.y,
                    is_ibeam,
                    "Hold gesture on non-editable area; silently ignoring"
                );
                return None;
            }

            let method = if is_uia {
                CaptureMethod::UiAutomation
            } else {
                CaptureMethod::Clipboard
            };

            return Some(Selection {
                text: String::new(),
                deferred: false,
                method,
                pos_level: trigger.fallback_pos_level,
                is_editable: true,
                prefer_place,
                mouse_start: trigger.mouse_start,
                mouse_end: trigger.mouse_end,
                process,
                hwnd: hwnd.0 as isize,
                trigger_kind: Some(trigger.kind),
                ..Default::default()
            });
        }

        let cursor_in_fg = !point_hwnd.is_invalid() && win::same_root_window(point_hwnd, hwnd);
        let uia_started = std::time::Instant::now();
        let attempt = if profile.uia_skip {
            uia::UiaAttempt::default()
        } else {
            let uia_point = if drag_overshot_window {
                trigger.mouse_start
            } else {
                trigger.mouse_end
            };
            match &self.uia {
                Some(uia) if triggered_by_user => uia.capture_for_hotkey(uia_point, cursor_in_fg),
                Some(uia) => uia.capture(uia_point),
                None => uia::UiaAttempt::default(),
            }
        };
        let uia_ms = uia_started.elapsed().as_millis() as u64;

        // Abort entire capture immediately if UIA reported IsPassword == true.
        if attempt.is_password {
            tracing::debug!(
                process = %process,
                triggered_by_user,
                uia_ms,
                "UIA reported IsPassword=true; aborting capture"
            );
            if crate::diag_log::is_verbose() {
                crate::diag_log::log_entry(
                    "DEBUG",
                    "capture",
                    &format!("blocked UIA password control in {uia_ms}ms"),
                );
            }
            return None;
        }

        let mut cached_editable: Option<(bool, u64)> = None;
        let focused_editable_hint = attempt.focused_editable;
        let mut resolve_editable = || -> (bool, u64) {
            if let Some(cached) = cached_editable {
                return cached;
            }
            let ed_started = std::time::Instant::now();
            let val = if profile.editable == EditablePolicy::Never {
                false
            } else if triggered_by_user {
                match focused_editable_hint {
                    Some(true) => true,
                    Some(false) => !profile.is_browser && win::is_window_editable(hwnd, &process),
                    None => {
                        self.resolve_editability(
                            hwnd,
                            trigger,
                            trigger_hwnd,
                            effective_point_hwnd,
                            &process,
                            &profile,
                            is_ibeam,
                            win32_probe.as_ref(),
                        )
                        .0
                    }
                }
            } else {
                self.resolve_editability(
                    hwnd,
                    trigger,
                    trigger_hwnd,
                    effective_point_hwnd,
                    &process,
                    &profile,
                    is_ibeam,
                    win32_probe.as_ref(),
                )
                .0
            };
            let res = (val, ed_started.elapsed().as_millis() as u64);
            cached_editable = Some(res);
            res
        };

        let base = Selection {
            mouse_start: trigger.mouse_start,
            mouse_end: trigger.mouse_end,
            process: process.clone(),
            hwnd: hwnd.0 as isize,
            trigger_kind: Some(trigger.kind),
            is_editable: false,
            prefer_place,
            ..Default::default()
        };

        if let Some(outcome) = attempt.outcome {
            tracing::debug!(
                process = %process,
                triggered_by_user,
                uia_ms,
                total_ms = capture_started.elapsed().as_millis() as u64,
                chars = outcome.text.chars().count(),
                "captured text via UIA"
            );
            return Some(Selection {
                text: outcome.text,
                method: outcome.method,
                is_editable: outcome.is_editable,
                pos_level: PosLevel::SelFull,
                start_top: Point::new(outcome.first_rect.left, outcome.first_rect.top),
                start_bottom: Point::new(outcome.first_rect.left, outcome.first_rect.bottom),
                end_top: Point::new(outcome.last_rect.right, outcome.last_rect.top),
                end_bottom: Point::new(outcome.last_rect.right, outcome.last_rect.bottom),
                ..base
            });
        }

        if let Some(text) = attempt.text_only {
            let (is_editable, editable_ms) = resolve_editable();
            tracing::debug!(
                process = %process,
                triggered_by_user,
                uia_ms,
                editable_ms,
                total_ms = capture_started.elapsed().as_millis() as u64,
                chars = text.chars().count(),
                "UIA text with no geometry; anchoring to the mouse"
            );
            return Some(Selection {
                text,
                is_editable,
                method: CaptureMethod::UiAutomation,
                pos_level: trigger.fallback_pos_level,
                ..base
            });
        }

        tracing::debug!(
            process = %process,
            triggered_by_user,
            uia_ms,
            control_type = ?attempt.control_type,
            "UIA yielded no selection; falling through"
        );

        // MSAA Protected / NonTextChrome guard runs before Win32 read, auto-copy, and clipboard fallback
        // (including ControlType::Edit for custom non-Win32 password boxes).
        let win32_clear = win32_probe
            .as_ref()
            .is_some_and(|p| p.password == legacy::PasswordState::Clear);
        let mut msaa_blocks_fallback = false;
        if should_probe_msaa_fallback(
            profile.is_browser,
            profile.uia_skip,
            attempt.control_type,
            win32_clear,
        ) {
            let probe_point = if drag_overshot_window {
                trigger.mouse_start
            } else {
                trigger.mouse_end
            };
            let (msaa_verdict, msaa_ms) = legacy::probe_msaa_at_timeout(
                probe_point,
                std::time::Duration::from_millis(legacy::MSAA_TIMEOUT_MS),
            );
            if crate::diag_log::is_verbose() && msaa_ms >= 5 {
                crate::diag_log::log_entry(
                    "DEBUG",
                    "capture",
                    &format!("MSAA probe verdict={msaa_verdict:?} took={msaa_ms}ms"),
                );
            }
            match msaa_verdict {
                legacy::MsaaVerdict::Protected => {
                    tracing::debug!(
                        process = %process,
                        msaa_ms,
                        "MSAA reported STATE_SYSTEM_PROTECTED; aborting capture"
                    );
                    if crate::diag_log::is_verbose() {
                        crate::diag_log::log_entry(
                            "DEBUG",
                            "capture",
                            &format!(
                                "blocked protected MSAA control (STATE_SYSTEM_PROTECTED) in {msaa_ms}ms"
                            ),
                        );
                    }
                    return None;
                }
                legacy::MsaaVerdict::NonTextChrome
                    if !triggered_by_user
                        && attempt.control_type
                            != Some(uiautomation::controls::ControlType::Edit) =>
                {
                    tracing::debug!(
                        process = %process,
                        msaa_ms,
                        "MSAA reported non-text chrome control; suppressing fallback"
                    );
                    if crate::diag_log::is_verbose() {
                        crate::diag_log::log_entry(
                            "DEBUG",
                            "capture",
                            &format!("suppressed fallback on MSAA NonTextChrome in {msaa_ms}ms"),
                        );
                    }
                    msaa_blocks_fallback = true;
                }
                _ => {}
            }
        }

        // Legacy non-UIA Win32 Edit/RichEdit direct read (reuses win32_probe; zero duplicate messages).
        if !profile.uia_skip
            && !profile.is_browser
            && !msaa_blocks_fallback
            && let Some(probe) = win32_probe.as_ref()
        {
            let legacy_started = std::time::Instant::now();
            let legacy_res = legacy::read_win32_edit_selection_from_probe(
                probe,
                std::time::Duration::from_millis(legacy::LEGACY_TOTAL_BUDGET_MS),
            );
            let legacy_ms = legacy_started.elapsed().as_millis() as u64;
            match legacy_res {
                legacy::Win32EditRead::Protected { class } => {
                    tracing::debug!(
                        process = %process,
                        class = %class,
                        legacy_ms,
                        "blocked password Win32 control; skipping capture"
                    );
                    if crate::diag_log::is_verbose() {
                        crate::diag_log::log_entry(
                            "DEBUG",
                            "capture",
                            &format!("blocked password control ({class}) in {legacy_ms}ms"),
                        );
                    }
                    return None;
                }
                legacy::Win32EditRead::Selected {
                    text,
                    is_editable: ctrl_editable,
                    class,
                } => {
                    let is_editable =
                        resolve_win32_selected_editability(profile.editable, ctrl_editable, || {
                            resolve_editable().0
                        });
                    let chars = text.chars().count();
                    tracing::debug!(
                        process = %process,
                        triggered_by_user,
                        class = %class,
                        is_editable,
                        uia_ms,
                        legacy_ms,
                        total_ms = capture_started.elapsed().as_millis() as u64,
                        chars,
                        "captured text via Win32 Edit/RichEdit"
                    );
                    if crate::diag_log::is_verbose() {
                        crate::diag_log::log_entry(
                            "DEBUG",
                            "capture",
                            &format!(
                                "method=LegacyAccessible class={class} chars={chars} took={legacy_ms}ms"
                            ),
                        );
                    }
                    return Some(Selection {
                        text,
                        is_editable,
                        method: CaptureMethod::LegacyAccessible,
                        pos_level: trigger.fallback_pos_level,
                        ..base
                    });
                }
                legacy::Win32EditRead::NoSelection { .. } | legacy::Win32EditRead::Unsupported => {}
            }
        }

        // For non-uia_skip auto-copy adapters (e.g. Windows Terminal running TUI agents
        // or copyOnSelect), check auto-copy only after UIA returns empty so normal UIA
        // selections pay zero wait penalty.
        if !profile.uia_skip
            && !msaa_blocks_fallback
            && auto_copy_eligible
            && let Some(auto_ms) = profile.auto_copy_ms
            && let Some(text) = clipboard::read_auto_copy(trigger, auto_ms)
        {
            let (is_editable, editable_ms) = resolve_editable();
            tracing::debug!(
                process = %process,
                auto_ms,
                uia_ms,
                editable_ms,
                elapsed_ms = win::tick_count().wrapping_sub(trigger.release_ms),
                chars = text.chars().count(),
                "captured text via auto-copy after UIA miss"
            );
            return Some(Selection {
                text,
                is_editable,
                method: CaptureMethod::Clipboard,
                pos_level: trigger.fallback_pos_level,
                ..base
            });
        }

        let mut allow_synthetic_keys = if !profile.allow_ctrl_c || msaa_blocks_fallback {
            false
        } else {
            match profile.mode {
                Some(crate::rules::AppCaptureMode::PureUia) => false,
                Some(crate::rules::AppCaptureMode::Aggressive) => true,
                _ => {
                    self.clipboard_enabled
                        && self.clipboard.should_attempt(
                            trigger,
                            attempt.control_type,
                            triggered_by_user,
                            profile.suppress_non_ibeam,
                            profile.cursor_exempt,
                            profile.is_browser,
                            attempt.chromium_cold_woke,
                        )
                }
            }
        };

        if !allow_synthetic_keys
            && profile.allow_ctrl_c
            && !profile.suppress_non_ibeam
            && !matches!(
                profile.mode,
                Some(
                    crate::rules::AppCaptureMode::PureUia | crate::rules::AppCaptureMode::Disabled
                )
            )
            && self.clipboard_enabled
            && !clipboard::stood_down()
            && trigger.kind == crate::hook::gesture::TriggerKind::Drag
            && trigger.mouse_start.distance_sq(trigger.mouse_end) >= MIN_INTERIOR_PROBE_DISTANCE_SQ
            && clipboard::is_arrow_or_hand_cursor(trigger.up_cursor)
            && !win::is_desktop_or_taskbar_window(hwnd)
            && (trigger.hwnd == 0 || !win::is_desktop_or_taskbar_window(trigger_hwnd))
        {
            let start_same_root =
                !start_hwnd.is_invalid() && win::same_root_window(start_hwnd, hwnd);
            let start_ct = if start_same_root && !profile.uia_skip {
                self.uia
                    .as_ref()
                    .and_then(|u| u.control_type_at(trigger.mouse_start))
            } else {
                None
            };

            if allow_gated_drag_clipboard_fallback(
                start_same_root,
                start_ct,
                trigger.saw_ibeam,
                false,
            ) {
                tracing::debug!(
                    process = %process,
                    ?start_ct,
                    "mid-drag I-Beam observed on non-interactive drag; allowing clipboard fallback"
                );
                allow_synthetic_keys = true;
            } else if start_same_root
                && !is_interactive_drag_start(start_ct)
                && !profile.uia_skip
                && let Some(uia) = &self.uia
            {
                for pt in drag_interior_probe_points(trigger.mouse_start, trigger.mouse_end) {
                    let probe_hwnd = win::window_from_point(pt);
                    if probe_hwnd.is_invalid() || !win::same_root_window(probe_hwnd, hwnd) {
                        continue;
                    }
                    let probe_ct = uia.control_type_at(pt);
                    if allow_gated_drag_clipboard_fallback(
                        start_same_root,
                        start_ct,
                        false,
                        is_text_leaf_control(probe_ct),
                    ) {
                        tracing::debug!(
                            process = %process,
                            probe = ?pt,
                            ?start_ct,
                            ?probe_ct,
                            "drag interior hit same-window UIA Text/Edit; allowing clipboard fallback"
                        );
                        allow_synthetic_keys = true;
                        break;
                    }
                }
            }
        }

        let mut clipboard_ms = 0u64;
        if allow_synthetic_keys {
            let cb_started = std::time::Instant::now();
            let text_opt = if triggered_by_user {
                self.clipboard
                    .fetch_on_demand_for_user(profile.staged_write_ms, profile.copy_shortcut)
            } else {
                self.clipboard
                    .fetch_on_demand_with(profile.staged_write_ms, profile.copy_shortcut)
            };
            clipboard_ms = cb_started.elapsed().as_millis() as u64;
            if let Some(text) = text_opt
                && !text.trim().is_empty()
            {
                let (is_editable, editable_ms) = resolve_editable();
                tracing::debug!(
                    process = %process,
                    triggered_by_user,
                    uia_ms,
                    editable_ms,
                    clipboard_ms,
                    total_ms = capture_started.elapsed().as_millis() as u64,
                    chars = text.chars().count(),
                    "captured text via clipboard fallback"
                );
                return Some(Selection {
                    text,
                    html: clipboard::take_last_captured_html(),
                    is_editable,
                    deferred: false,
                    method: CaptureMethod::Clipboard,
                    pos_level: trigger.fallback_pos_level,
                    ..base
                });
            }
        }

        if trigger.kind == crate::hook::gesture::TriggerKind::DoubleClick {
            let (is_editable, editable_ms) = resolve_editable();
            if is_editable {
                tracing::debug!(
                    process = %process,
                    uia_ms,
                    editable_ms,
                    total_ms = capture_started.elapsed().as_millis() as u64,
                    "double click in editable area with no selection; offering paste"
                );
                return Some(Selection {
                    text: String::new(),
                    deferred: false,
                    method: if profile.uia_skip {
                        CaptureMethod::Clipboard
                    } else {
                        CaptureMethod::UiAutomation
                    },
                    pos_level: trigger.fallback_pos_level,
                    is_editable: true,
                    ..base
                });
            }
            tracing::debug!(
                process = %process,
                uia_ms,
                editable_ms,
                total_ms = capture_started.elapsed().as_millis() as u64,
                "double click yielded no selection on non-editable control; declined"
            );
            return None;
        }

        if triggered_by_user {
            let (is_editable, editable_ms) = resolve_editable();
            if is_editable {
                tracing::debug!(
                    process = %process,
                    uia_ms,
                    editable_ms,
                    clipboard_ms,
                    total_ms = capture_started.elapsed().as_millis() as u64,
                    "hotkey in editable area with no selection; offering paste"
                );
                return Some(Selection {
                    text: String::new(),
                    deferred: false,
                    method: if profile.uia_skip {
                        CaptureMethod::Clipboard
                    } else {
                        CaptureMethod::UiAutomation
                    },
                    pos_level: trigger.fallback_pos_level,
                    is_editable: true,
                    ..base
                });
            }
        }

        let is_drag_on_scrollbar_or_control = matches!(
            attempt.control_type,
            Some(
                uiautomation::controls::ControlType::ScrollBar
                    | uiautomation::controls::ControlType::Slider
                    | uiautomation::controls::ControlType::ProgressBar
                    | uiautomation::controls::ControlType::Thumb
                    | uiautomation::controls::ControlType::Button
                    | uiautomation::controls::ControlType::Header
                    | uiautomation::controls::ControlType::HeaderItem
                    | uiautomation::controls::ControlType::TabItem
                    | uiautomation::controls::ControlType::Separator
                    | uiautomation::controls::ControlType::Image
            )
        );

        let text_cursor = is_ibeam
            || (profile.cursor_exempt
                && (!win::is_standard_non_text_cursor(trigger.down_cursor)
                    || !win::is_standard_non_text_cursor(trigger.up_cursor)));

        let deferred_trigger_ok = text_cursor
            || triggered_by_user
            || (trigger.saw_ibeam
                && attempt.control_type == Some(uiautomation::controls::ControlType::Text));

        if profile.allow_deferred
            && !allow_synthetic_keys
            && !msaa_blocks_fallback
            && deferred_trigger_ok
            && !is_drag_on_scrollbar_or_control
        {
            let (is_editable, editable_ms) = resolve_editable();
            tracing::debug!(
                process = %process,
                triggered_by_user,
                uia_ms,
                editable_ms,
                total_ms = capture_started.elapsed().as_millis() as u64,
                is_ibeam,
                "UIA yielded no selection on I-Beam text drag, using non-invasive deferred capture"
            );
            return Some(Selection {
                text: String::new(),
                deferred: true,
                method: CaptureMethod::Clipboard,
                pos_level: trigger.fallback_pos_level,
                is_editable,
                ..base
            });
        }

        let (_, editable_ms) = cached_editable.unwrap_or((false, 0));
        tracing::debug!(
            process = %process,
            triggered_by_user,
            uia_ms,
            editable_ms,
            clipboard_ms,
            total_ms = capture_started.elapsed().as_millis() as u64,
            kind = ?trigger.kind,
            is_ibeam,
            saw_ibeam = trigger.saw_ibeam,
            text_cursor,
            drag_overshot_window,
            allow_synthetic_keys,
            allow_deferred = profile.allow_deferred,
            is_drag_on_scrollbar_or_control,
            control_type = ?attempt.control_type,
            start = ?trigger.mouse_start,
            end = ?trigger.mouse_end,
            "capture declined after all tiers"
        );
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_editability(
        &self,
        hwnd: windows::Win32::Foundation::HWND,
        trigger: &Trigger,
        trigger_hwnd: windows::Win32::Foundation::HWND,
        point_hwnd: windows::Win32::Foundation::HWND,
        process: &str,
        profile: &EffectiveWindowProfile,
        is_ibeam: bool,
        win32_probe: Option<&legacy::Win32ControlProbe>,
    ) -> (bool, bool) {
        match profile.editable {
            EditablePolicy::Never => (false, false),
            EditablePolicy::Always => (true, false),
            EditablePolicy::Win32EditOnly => (win::is_win32_edit_only(point_hwnd), false),
            EditablePolicy::ClientCursors => {
                let matched = win::same_root_window(point_hwnd, hwnd)
                    && (trigger.hwnd == 0 || win::same_root_window(trigger_hwnd, hwnd))
                    && win::cursor_matches(trigger.down_cursor, &profile.editable_cursors)
                    && win::cursor_matches(trigger.up_cursor, &profile.editable_cursors)
                    && (!profile.client_area_only
                        || win::is_client_point(point_hwnd, trigger.mouse_end));
                (matched, false)
            }
            EditablePolicy::Default | EditablePolicy::Unknown => {
                if !profile.is_browser
                    && let Some(probe) = win32_probe
                    && (probe.hwnd == point_hwnd
                        || trigger.kind == crate::hook::gesture::TriggerKind::Hold)
                {
                    return (probe.is_editable(), false);
                }
                if !profile.is_browser
                    && win::same_root_window(point_hwnd, hwnd)
                    && let Some(ed) = legacy::win32_text_control_editability(point_hwnd)
                {
                    return (ed, false);
                }
                if !profile.is_browser
                    && (win::is_window_editable(hwnd, process)
                        || win::is_point_window_editable(trigger.mouse_end, process))
                {
                    return (true, false);
                }
                if profile.uia_skip {
                    return (is_ibeam, false);
                }
                if let Some(uia) = self.uia.as_ref() {
                    match uia.point_editability(trigger.mouse_end, is_ibeam) {
                        uia::PointEditability::Editable => (true, true),
                        uia::PointEditability::ReadOnly | uia::PointEditability::Protected => {
                            (false, false)
                        }
                        uia::PointEditability::Opaque if !profile.is_browser => {
                            let (verdict, _) = legacy::probe_msaa_at_timeout(
                                trigger.mouse_end,
                                std::time::Duration::from_millis(legacy::MSAA_TIMEOUT_MS),
                            );
                            match verdict {
                                legacy::MsaaVerdict::EditableText => (true, false),
                                legacy::MsaaVerdict::ReadOnly
                                | legacy::MsaaVerdict::Protected
                                | legacy::MsaaVerdict::NonTextChrome => (false, false),
                                legacy::MsaaVerdict::Opaque => (is_ibeam, false),
                            }
                        }
                        uia::PointEditability::Opaque => (is_ibeam, false),
                    }
                } else if !profile.is_browser {
                    let (verdict, _) = legacy::probe_msaa_at_timeout(
                        trigger.mouse_end,
                        std::time::Duration::from_millis(legacy::MSAA_TIMEOUT_MS),
                    );
                    match verdict {
                        legacy::MsaaVerdict::EditableText => (true, false),
                        legacy::MsaaVerdict::ReadOnly
                        | legacy::MsaaVerdict::Protected
                        | legacy::MsaaVerdict::NonTextChrome => (false, false),
                        legacy::MsaaVerdict::Opaque => (is_ibeam, false),
                    }
                } else {
                    (is_ibeam, false)
                }
            }
        }
    }
}

/// Read the text of a deferred selection without an [`Engine`].
pub fn fetch_deferred_text(_process: &str) -> Option<String> {
    clipboard::ClipboardTier.fetch_on_demand(None, true)
}

/// Read the text of a deferred selection using rule-supplied clipboard policy.
pub fn fetch_deferred_text_with(
    staged_write_ms: Option<u32>,
    allow_ctrl_c: bool,
) -> Option<String> {
    clipboard::ClipboardTier.fetch_on_demand(staged_write_ms, allow_ctrl_c)
}

/// Read the text of a deferred selection using a rule-configured copy shortcut.
pub fn fetch_deferred_text_with_shortcut(
    staged_write_ms: Option<u32>,
    copy_shortcut: crate::manifest::CopyShortcut,
) -> Option<String> {
    let _ = clipboard::take_last_captured_html();
    clipboard::ClipboardTier.fetch_on_demand_with(staged_write_ms, copy_shortcut)
}

/// Read both plain text and optional `CF_HTML` fragment of a deferred selection.
pub fn fetch_deferred_selection_with_shortcut(
    staged_write_ms: Option<u32>,
    copy_shortcut: crate::manifest::CopyShortcut,
) -> Option<(String, Option<String>)> {
    let _ = clipboard::take_last_captured_html();
    let text = clipboard::ClipboardTier.fetch_on_demand_with(staged_write_ms, copy_shortcut)?;
    let html = clipboard::take_last_captured_html();
    Some((text, html))
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

const MIN_INTERIOR_PROBE_DISTANCE_SQ: i64 = 16 * 16;

pub(crate) fn should_probe_msaa_fallback(
    is_browser: bool,
    uia_skip: bool,
    control_type: Option<uiautomation::controls::ControlType>,
    win32_clear: bool,
) -> bool {
    !is_browser
        && !uia_skip
        && !win32_clear
        && matches!(
            control_type,
            None | Some(
                uiautomation::controls::ControlType::Edit
                    | uiautomation::controls::ControlType::Pane
                    | uiautomation::controls::ControlType::Window
                    | uiautomation::controls::ControlType::Custom
            )
        )
}

pub(crate) fn resolve_win32_selected_editability(
    policy: EditablePolicy,
    ctrl_editable: bool,
    fallback: impl FnOnce() -> bool,
) -> bool {
    match policy {
        EditablePolicy::Never => false,
        EditablePolicy::Always => true,
        EditablePolicy::Default | EditablePolicy::Unknown => ctrl_editable,
        EditablePolicy::Win32EditOnly | EditablePolicy::ClientCursors => fallback(),
    }
}

fn is_interactive_drag_start(ct: Option<uiautomation::controls::ControlType>) -> bool {
    use uiautomation::controls::ControlType;
    matches!(
        ct,
        Some(
            ControlType::ScrollBar
                | ControlType::Thumb
                | ControlType::Slider
                | ControlType::TitleBar
                | ControlType::TabItem
                | ControlType::Button
                | ControlType::SplitButton
                | ControlType::Header
                | ControlType::HeaderItem
                | ControlType::MenuItem
        )
    )
}

fn is_text_leaf_control(ct: Option<uiautomation::controls::ControlType>) -> bool {
    use uiautomation::controls::ControlType;
    matches!(ct, Some(ControlType::Text | ControlType::Edit))
}

fn allow_gated_drag_clipboard_fallback(
    start_same_root: bool,
    start_ct: Option<uiautomation::controls::ControlType>,
    saw_ibeam: bool,
    interior_text_in_same_root: bool,
) -> bool {
    start_same_root
        && !is_interactive_drag_start(start_ct)
        && (saw_ibeam || interior_text_in_same_root)
}

fn drag_interior_probe_points(start: Point, end: Point) -> [Point; 3] {
    let lerp = |num: i64, den: i64| {
        Point::new(
            (i64::from(start.x) + (i64::from(end.x) - i64::from(start.x)) * num / den) as i32,
            (i64::from(start.y) + (i64::from(end.y) - i64::from(start.y)) * num / den) as i32,
        )
    };
    [lerp(1, 2), lerp(1, 3), lerp(2, 3)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use uiautomation::controls::ControlType;

    #[test]
    fn interactive_drag_start_filters_chrome_and_scrollbars() {
        assert!(is_interactive_drag_start(Some(ControlType::ScrollBar)));
        assert!(is_interactive_drag_start(Some(ControlType::Thumb)));
        assert!(is_interactive_drag_start(Some(ControlType::Button)));
        assert!(is_interactive_drag_start(Some(ControlType::TitleBar)));
        assert!(!is_interactive_drag_start(Some(ControlType::Pane)));
        assert!(!is_interactive_drag_start(Some(ControlType::Text)));
        assert!(!is_interactive_drag_start(None));
    }

    #[test]
    fn text_leaf_control_only_matches_text_and_edit() {
        assert!(is_text_leaf_control(Some(ControlType::Text)));
        assert!(is_text_leaf_control(Some(ControlType::Edit)));
        assert!(!is_text_leaf_control(Some(ControlType::Pane)));
        assert!(!is_text_leaf_control(Some(ControlType::Button)));
        assert!(!is_text_leaf_control(Some(ControlType::ListItem)));
        assert!(!is_text_leaf_control(None));
    }

    #[test]
    fn drag_interior_probe_points_cover_half_and_thirds() {
        let pts = drag_interior_probe_points(Point::new(100, 100), Point::new(400, 700));
        assert_eq!(
            pts,
            [
                Point::new(250, 400),
                Point::new(200, 300),
                Point::new(300, 500),
            ]
        );
    }

    #[test]
    fn gated_fallback_vetoes_interactive_starts_and_cross_window_probes() {
        for interactive in [
            ControlType::ScrollBar,
            ControlType::Thumb,
            ControlType::Slider,
            ControlType::Button,
            ControlType::TitleBar,
        ] {
            assert!(!allow_gated_drag_clipboard_fallback(
                true,
                Some(interactive),
                true,
                true,
            ));
        }

        // Cross-window start must always be rejected even with saw_ibeam or interior text.
        assert!(!allow_gated_drag_clipboard_fallback(
            false,
            Some(ControlType::Pane),
            true,
            true,
        ));

        // Same-window non-interactive start requires either mid-drag I-Beam or verified same-root text.
        assert!(allow_gated_drag_clipboard_fallback(
            true,
            Some(ControlType::Pane),
            true,
            false,
        ));
        assert!(allow_gated_drag_clipboard_fallback(true, None, false, true,));
        assert!(!allow_gated_drag_clipboard_fallback(
            true,
            Some(ControlType::Pane),
            false,
            false,
        ));
    }

    #[test]
    fn msaa_fallback_guard_covers_custom_edit_password_controls() {
        assert!(should_probe_msaa_fallback(
            false,
            false,
            Some(ControlType::Edit),
            false
        ));
        assert!(should_probe_msaa_fallback(
            false,
            false,
            Some(ControlType::Pane),
            false
        ));
        assert!(!should_probe_msaa_fallback(
            false,
            false,
            Some(ControlType::Edit),
            true
        ));
        assert!(!should_probe_msaa_fallback(
            true,
            false,
            Some(ControlType::Edit),
            false
        ));
        assert!(!should_probe_msaa_fallback(
            false,
            true,
            Some(ControlType::Edit),
            false
        ));
    }

    #[test]
    fn win32_selected_editability_respects_client_cursors_and_win32_edit_only() {
        assert!(!resolve_win32_selected_editability(
            EditablePolicy::Never,
            true,
            || true
        ));
        assert!(resolve_win32_selected_editability(
            EditablePolicy::Always,
            false,
            || false
        ));
        assert!(resolve_win32_selected_editability(
            EditablePolicy::Default,
            true,
            || false
        ));
        assert!(!resolve_win32_selected_editability(
            EditablePolicy::Unknown,
            false,
            || true
        ));
        assert!(!resolve_win32_selected_editability(
            EditablePolicy::ClientCursors,
            true,
            || false
        ));
        assert!(!resolve_win32_selected_editability(
            EditablePolicy::Win32EditOnly,
            true,
            || false
        ));
    }
}
