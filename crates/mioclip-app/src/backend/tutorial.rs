//! In-memory virtual sandbox driving the interactive onboarding wizard without
//! mutating the user's real settings, rules, installed extensions, or clipboard.

use std::sync::{LazyLock, Mutex};

use mioclip_core::{Place, Selection, hook::MouseHook};
use serde_json::json;

use super::{EVENT_WAITER, Model, PopupAnchor, monitor_scale, monitor_work_area};

const DEFAULT_SAMPLE_TEXT: &str = "Hello MioClip!";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TutorialStage {
    #[default]
    Off,
    Welcome,
    Permission,
    Select,
    Paste,
    Tools,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TutorialProgress {
    pub stage: TutorialStage,
    pub select_shown: bool,
    pub select_copied: bool,
    pub paste_shown: bool,
    pub paste_applied: bool,
    pub pasted_text: String,
    pub tools_shown: bool,
    pub tools_used: bool,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum TutorialRunOutcome {
    Done,
    ShowResult {
        text: String,
        anchor: Option<PopupAnchor>,
    },
}

struct TutorialSandbox {
    stage: TutorialStage,
    progress: TutorialProgress,
    selected_text: String,
    virtual_clipboard: String,
    active_rev: Option<u32>,
}

impl Default for TutorialSandbox {
    fn default() -> Self {
        Self {
            stage: TutorialStage::Off,
            progress: TutorialProgress::default(),
            selected_text: DEFAULT_SAMPLE_TEXT.to_owned(),
            virtual_clipboard: DEFAULT_SAMPLE_TEXT.to_owned(),
            active_rev: None,
        }
    }
}

static SANDBOX: LazyLock<Mutex<TutorialSandbox>> =
    LazyLock::new(|| Mutex::new(TutorialSandbox::default()));

fn lock_sandbox() -> std::sync::MutexGuard<'static, TutorialSandbox> {
    SANDBOX.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn stage() -> TutorialStage {
    lock_sandbox().stage
}

pub fn is_active() -> bool {
    stage() != TutorialStage::Off
}

pub fn progress() -> TutorialProgress {
    lock_sandbox().progress.clone()
}

pub fn reset_session() {
    let mut sb = lock_sandbox();
    let rev = sb.progress.revision.wrapping_add(1);
    sb.selected_text = DEFAULT_SAMPLE_TEXT.to_owned();
    sb.virtual_clipboard = DEFAULT_SAMPLE_TEXT.to_owned();
    sb.active_rev = None;
    sb.progress = TutorialProgress {
        stage: sb.stage,
        revision: rev,
        ..Default::default()
    };
}

pub fn set_stage(next: TutorialStage) {
    {
        let mut sb = lock_sandbox();
        sb.stage = next;
        sb.progress.stage = next;
        sb.active_rev = None;
        sb.progress.revision = sb.progress.revision.wrapping_add(1);
    }
    mioclip_core::set_tutorial_allow_own_window(matches!(
        next,
        TutorialStage::Select | TutorialStage::Paste
    ));
}

fn label_json(title: &str, icon: &str) -> serde_json::Value {
    json!({
        "title": title,
        "icon": icon,
        "separator": false,
        "deferredWait": false,
        "hasSubmenu": false,
        "primaryAction": false,
        "submenu": [],
    })
}

fn compute_selection_anchor(
    m: &Model,
    s: &Selection,
) -> (f64, f64, &'static str, Option<[f32; 4]>) {
    let scale_pt = if s.pos_level == mioclip_core::PosLevel::SelFull {
        (s.end_bottom.x, s.end_bottom.y)
    } else {
        (s.mouse_end.x, s.mouse_end.y)
    };
    #[cfg(windows)]
    let screen_layout = super::screens::ScreenLayout::current();
    #[cfg(windows)]
    let scale_screen = screen_layout.screen_for_point(scale_pt);
    #[cfg(windows)]
    let scale = scale_screen
        .map(|sc| f64::from(sc.scale))
        .unwrap_or_else(|| monitor_scale(scale_pt, s.hwnd));
    #[cfg(not(windows))]
    let scale = monitor_scale(scale_pt, s.hwnd);

    let anchor = s
        .anchor_with(m.prefs.bar_offset, scale)
        .unwrap_or_else(|| mioclip_core::Anchor::at(s.mouse_end, Place::Below));
    #[cfg(windows)]
    let anchor_screen = screen_layout
        .screen_for_point((anchor.x, anchor.avoid_bottom))
        .or(scale_screen);
    #[cfg(windows)]
    let work_area = anchor_screen
        .map(|sc| sc.work_logical)
        .or_else(|| monitor_work_area((anchor.x, anchor.avoid_bottom), scale));
    #[cfg(not(windows))]
    let work_area = monitor_work_area((anchor.x, anchor.avoid_bottom), scale);

    let bar_h = f64::from(m.prefs.bar_size.height_px() * m.prefs.ui_scale.factor());
    #[cfg(windows)]
    let to_logical_x = |x_px: i32| -> f64 {
        anchor_screen.map_or(x_px as f64 / scale, |sc| sc.phys_x_to_logical(x_px))
    };
    #[cfg(not(windows))]
    let to_logical_x = |x_px: i32| -> f64 { x_px as f64 / scale };
    #[cfg(windows)]
    let to_logical_y = |y_px: i32| -> f64 {
        anchor_screen.map_or(y_px as f64 / scale, |sc| sc.phys_y_to_logical(y_px))
    };
    #[cfg(not(windows))]
    let to_logical_y = |y_px: i32| -> f64 { y_px as f64 / scale };

    let above_y = to_logical_y(anchor.avoid_top) - bar_h;
    let below_y = to_logical_y(anchor.avoid_bottom);
    let fits_above = match work_area {
        Some([_, wt, _, _]) => above_y >= f64::from(wt) + 4.0,
        None => above_y >= 4.0,
    };
    let fits_below = match work_area {
        Some([_, _, _, wb]) => below_y + bar_h <= f64::from(wb) - 4.0,
        None => true,
    };
    let placed_above = match anchor.place {
        Place::Above => fits_above || !fits_below,
        Place::Below => !fits_below && fits_above,
    };
    let mut y = if placed_above { above_y } else { below_y };
    if let Some([_, wt, _, wb]) = work_area {
        let min_y = f64::from(wt) + 4.0;
        let max_y = (f64::from(wb) - (bar_h + 4.0)).max(min_y);
        y = y.clamp(min_y, max_y);
    }
    let anchor_x = to_logical_x(anchor.x) + m.prefs.bar_offset_x as f64;
    let place_str = if placed_above { "above" } else { "below" };
    (anchor_x, y, place_str, work_area)
}

/// Intercepts selection/hold events while the onboarding wizard is active.
/// Always consumes delivery while `stage() != Off` so real rules/actions are untouched.
pub(super) fn try_deliver_selection(m: &mut Model, s: &Selection) -> bool {
    let cur_stage = stage();
    if cur_stage == TutorialStage::Off {
        return false;
    }

    let _ = m.is_english();
    let labels = match cur_stage {
        TutorialStage::Select if !s.is_hold() => {
            if s.text.trim().is_empty() && !s.deferred {
                return true;
            }
            let mut sb = lock_sandbox();
            let cleaned = s.text.trim();
            if !cleaned.is_empty() {
                sb.selected_text = cleaned.to_owned();
            }
            sb.progress.select_shown = true;
            sb.progress.revision = sb.progress.revision.wrapping_add(1);
            vec![
                label_json(&crate::i18n::t("Copy"), "copy"),
                label_json(&crate::i18n::t("Uppercase"), "type"),
            ]
        }
        TutorialStage::Paste => {
            let is_double_click =
                s.trigger_kind == Some(mioclip_core::hook::gesture::TriggerKind::DoubleClick);
            if !s.is_editable && !s.is_hold() && !is_double_click {
                return true;
            }
            let mut sb = lock_sandbox();
            sb.progress.paste_shown = true;
            sb.progress.revision = sb.progress.revision.wrapping_add(1);
            vec![label_json(&crate::i18n::t("Paste"), "paste")]
        }
        _ => return true,
    };

    let (anchor_x, y, place_str, work_area) = compute_selection_anchor(m, s);
    let rev = m.revision.wrapping_add(1);
    crate::backend::model::clear_and_cancel(&mut m.active_cancel);
    m.revision = rev;
    m.is_tools_bar = false;
    m.buttons.clear();
    m.button_roots.clear();
    m.current_labels = labels.clone();
    m.source = s.hwnd;
    m.last_anchor = Some((anchor_x, y, place_str, s.hwnd, work_area));
    m.event = json!({
        "x": anchor_x,
        "y": y,
        "place": place_str,
        "labels": labels,
        "rev": rev,
        "workArea": work_area,
    })
    .to_string();
    lock_sandbox().active_rev = Some(rev);
    MouseHook::set_bar_active(true);
    m.shared
        .record_external_bar_shown(mioclip_core::tools_trigger::MIDDLE_HOLD_DISMISS_WHEEL_GRACE_MS);
    EVENT_WAITER.notify();
    true
}

/// Shows the lightweight virtual demo Tools Bar during `TutorialStage::Tools`.
pub(super) fn try_deliver_tools_bar(
    m: &mut Model,
    x: f64,
    y: f64,
    work_area: Option<[f32; 4]>,
) -> bool {
    if stage() != TutorialStage::Tools {
        return false;
    }
    let _ = m.is_english();
    let labels = vec![
        label_json(&crate::i18n::t("Quick Greet"), "sparkles"),
        label_json(&crate::i18n::t("Current Time"), "clock"),
        label_json(&crate::i18n::t("Quick Tip"), "lightbulb"),
    ];
    let bar_h = f64::from(m.prefs.tools_bar_size.height_px() * m.prefs.ui_scale.factor());
    let (adj_y, place_str) = match work_area {
        Some([_, wt, _, wb]) => {
            if y - bar_h - 10.0 >= f64::from(wt) + 4.0 {
                (y - bar_h - 10.0, "above")
            } else {
                (
                    (y + 18.0).min((f64::from(wb) - bar_h - 4.0).max(f64::from(wt) + 4.0)),
                    "below",
                )
            }
        }
        None => ((y - bar_h - 10.0).max(4.0), "above"),
    };

    let rev = m.revision.wrapping_add(1);
    crate::backend::model::clear_and_cancel(&mut m.active_cancel);
    m.revision = rev;
    m.is_tools_bar = true;
    m.buttons.clear();
    m.button_roots.clear();
    m.current_labels = labels.clone();
    m.source = 0;
    m.last_anchor = Some((x, adj_y, place_str, 0, work_area));
    m.event = json!({
        "x": x,
        "y": adj_y,
        "place": place_str,
        "labels": labels,
        "rev": rev,
        "isToolsBar": true,
        "workArea": work_area,
    })
    .to_string();
    {
        let mut sb = lock_sandbox();
        sb.active_rev = Some(rev);
        sb.progress.tools_shown = true;
        sb.progress.revision = sb.progress.revision.wrapping_add(1);
    }
    MouseHook::set_bar_active(true);
    m.shared
        .record_external_bar_shown(mioclip_core::tools_trigger::MIDDLE_HOLD_DISMISS_WHEEL_GRACE_MS);
    EVENT_WAITER.notify();
    true
}

/// Handles clicks on the virtual onboarding bar buttons without invoking real extensions.
pub(super) fn try_handle_run(
    revision: u32,
    index: u32,
    anchor: Option<PopupAnchor>,
    english: bool,
) -> Option<TutorialRunOutcome> {
    let mut sb = lock_sandbox();
    if sb.stage == TutorialStage::Off || sb.active_rev != Some(revision) {
        return None;
    }
    match (sb.stage, index) {
        (TutorialStage::Select, 0) => {
            let txt = if sb.selected_text.trim().is_empty() {
                DEFAULT_SAMPLE_TEXT.to_owned()
            } else {
                sb.selected_text.clone()
            };
            sb.virtual_clipboard = txt;
            sb.progress.select_copied = true;
            sb.progress.revision = sb.progress.revision.wrapping_add(1);
            sb.active_rev = None;
            Some(TutorialRunOutcome::Done)
        }
        (TutorialStage::Select, 1) => {
            let txt = sb.selected_text.to_uppercase();
            sb.progress.revision = sb.progress.revision.wrapping_add(1);
            Some(TutorialRunOutcome::ShowResult { text: txt, anchor })
        }
        (TutorialStage::Paste, 0) => {
            let txt = if sb.virtual_clipboard.trim().is_empty() {
                DEFAULT_SAMPLE_TEXT.to_owned()
            } else {
                sb.virtual_clipboard.clone()
            };
            sb.progress.paste_applied = true;
            sb.progress.pasted_text = txt;
            sb.progress.revision = sb.progress.revision.wrapping_add(1);
            sb.active_rev = None;
            Some(TutorialRunOutcome::Done)
        }
        (TutorialStage::Tools, 0) => {
            sb.progress.tools_used = true;
            sb.progress.revision = sb.progress.revision.wrapping_add(1);
            Some(TutorialRunOutcome::ShowResult {
                text: if english {
                    "Demo command succeeded! Press your shortcut or hold middle-click anytime."
                } else {
                    "示例命令运行成功！随时按快捷键或长按中键即可呼出工具条。"
                }
                .to_owned(),
                anchor,
            })
        }
        (TutorialStage::Tools, 1) => {
            let now = crate::backend::stats::LocalNow::now();
            let minute = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| (d.as_secs() / 60) % 60)
                .unwrap_or(0);
            sb.progress.tools_used = true;
            sb.progress.revision = sb.progress.revision.wrapping_add(1);
            Some(TutorialRunOutcome::ShowResult {
                text: if english {
                    format!("Current time: {:02}:{:02}", now.hour, minute)
                } else {
                    format!("当前时间：{:02}:{:02}", now.hour, minute)
                },
                anchor,
            })
        }
        (TutorialStage::Tools, 2) => {
            sb.progress.tools_used = true;
            sb.progress.revision = sb.progress.revision.wrapping_add(1);
            Some(TutorialRunOutcome::ShowResult {
                text: if english {
                    "Tip: Bind a shortcut in Settings -> Shortcuts & triggers for trackpad use."
                } else {
                    "小技巧：触控板用户可在「偏好设置 → 快捷键与触发」里绑定工具条快捷键。"
                }
                .to_owned(),
                anchor,
            })
        }
        _ => Some(TutorialRunOutcome::Done),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tutorial_sandbox_copy_paste_and_tools_flow_work_without_side_effects() {
        let _guard = crate::backend::tests::MODEL_TEST_GUARD
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset_session();
        set_stage(TutorialStage::Select);
        assert!(mioclip_core::tutorial_allow_own_window());

        {
            let mut sb = lock_sandbox();
            sb.selected_text = "hello mioclip".into();
            sb.active_rev = Some(10);
        }
        assert_eq!(
            try_handle_run(10, 0, None, false),
            Some(TutorialRunOutcome::Done)
        );
        assert!(progress().select_copied);

        set_stage(TutorialStage::Paste);
        lock_sandbox().active_rev = Some(11);
        assert_eq!(
            try_handle_run(11, 0, None, false),
            Some(TutorialRunOutcome::Done)
        );
        let p = progress();
        assert!(p.paste_applied);
        assert_eq!(p.pasted_text, "hello mioclip");

        set_stage(TutorialStage::Tools);
        assert!(!mioclip_core::tutorial_allow_own_window());
        lock_sandbox().active_rev = Some(12);
        let res = try_handle_run(12, 0, None, false);
        assert!(matches!(res, Some(TutorialRunOutcome::ShowResult { .. })));
        assert!(progress().tools_used);

        set_stage(TutorialStage::Off);
        assert!(!is_active());
        assert_eq!(try_handle_run(12, 0, None, false), None);
        reset_session();
    }

    #[test]
    fn tutorial_paste_stage_accepts_double_click() {
        let _guard = crate::backend::tests::MODEL_TEST_GUARD
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        reset_session();
        set_stage(TutorialStage::Paste);

        let mut model = crate::backend::MODEL
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let sel = Selection {
            text: String::new(),
            deferred: true,
            is_editable: false,
            trigger_kind: Some(mioclip_core::hook::gesture::TriggerKind::DoubleClick),
            ..Default::default()
        };
        assert!(try_deliver_selection(&mut model, &sel));
        assert!(progress().paste_shown);
        assert_eq!(model.current_labels.len(), 1);
        let actual_title = model.current_labels[0]["title"].as_str().unwrap_or("");
        assert!(
            ["Paste", "粘贴", "貼上", "Einfügen", "ペースト"].contains(&actual_title),
            "unexpected tutorial paste label: {actual_title:?}"
        );
        model.dismiss();
        drop(model);

        set_stage(TutorialStage::Off);
        reset_session();
    }
}
