//! Top-level application shell wiring windows, tray, shortcut, deep links,
//! selection bar overlay, startup HUD, and all 6 pages.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};

use nsh_base::{button, theme};
use nsh_core::{
    desktop::{
        Backdrop, QuitMode, Shortcut, TitleBarOptions, TitleBarStyle, WindowAttributes,
        WindowFrame, WindowFrameStyle, WindowKind, WindowLevel, WindowPointerEvents,
        WindowPosition,
    },
    element::desktop::{
        MenuItem, WindowRef, current_window, on_reopen, open_window, quit,
        register_global_shortcut, set_dock_menu, set_quit_mode, set_tray, title_bar, tray,
        unregister_all_global_shortcuts, unregister_global_shortcut, window as app_window,
    },
    prelude::*,
};

use crate::{
    backend::{AppBackend, AppSnapshot, BarPayload, ResultPayload},
    i18n::{english, t, t_owned},
    ui::{
        action_bar::{
            ActionBarState, BAR_AWAY_DISMISS_DISTANCE_DIP, BAR_AWAY_DISMISS_MS, BAR_PAD_BOTTOM,
            BAR_PAD_TOP, BAR_PAD_X, BarMetrics, BarPlace, CONFIRM_PILL_MIN_WIDTH, ExitRequest,
            ExitVariant, ResultBubbleState, SelectionBarController, aabb_distance_dip,
            collapse_overflow_actions, compute_overlay_layout_scaled, confirm_label_for,
            find_menu_action, loading_label_for, loading_pill_window_bounds, overlay_visual_aabb,
            pinned_card_session, pinned_result_bubble, result_bubble_size_for,
            selection_bar_overlay_with_session, work_area_max_bar_width,
        },
        diagnostic_log_modal::{DiagnosticLogController, diagnostic_log_modal},
        extensions::{ExtensionListParams, extensions_page},
        icons::{IconName, icon},
        installer::InstallerController,
        overview::{OverviewParams, overview_page},
        preferences::{PreferencesParams, ShortcutController, preferences_page},
        rule_subscriptions::RuleSubscriptionController,
        rules::{RulesPageParams, rules_page},
        sidebar::{PAGES, sidebar, tray_icon},
        startup_hud::{StartupHudState, startup_hud_window},
        statistics::statistics_page,
        surface::{
            WindowMaterial, effective_material, is_windows_acrylic, text_muted, text_primary,
            ui_page_transition,
        },
        theme::apply_appearance,
    },
    updater::{UpdateDriver, UpdatePhase, UpdatePriority, UpdaterController, wall_clock_ms},
};

pub struct ShellConfig {
    pub backend: Rc<dyn AppBackend>,
    pub updater_driver: Arc<dyn UpdateDriver>,
    pub initial_tab: usize,
    pub headless_mode: bool,
    pub check_ext_updates_on_startup: bool,
}

type SnapshotEnvKey = (u8, u8, String, String, u8);

fn apply_snapshot_env(snap: &AppSnapshot) {
    thread_local! {
        static LAST_ENV: RefCell<Option<SnapshotEnvKey>> = const { RefCell::new(None) };
    }
    let next_key = (
        snap.language,
        snap.appearance,
        snap.material.clone(),
        snap.accent.clone(),
        snap.ui_scale,
    );
    let changed = LAST_ENV.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if borrow.as_ref() == Some(&next_key) {
            false
        } else {
            *borrow = Some(next_key);
            true
        }
    });
    if changed {
        apply_appearance(snap.language, snap.appearance, &snap.material, &snap.accent);
        crate::ui::surface::set_ui_scale(snap.ui_scale);
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum ToolbarEvent {
    Empty,
    Hide,
    Show(ActionBarState),
    Result(Box<ResultBubbleState>),
    UiEnvelope(Box<mioclip_exec::ui::UiEnvelope>),
    InstallSnippet(String),
    OpenSettings(String),
}

fn localize_menu_entries(entries: &mut [crate::backend::MenuEntry]) {
    for entry in entries {
        entry.title = t(&entry.title).to_owned();
        if !entry.children.is_empty() {
            localize_menu_entries(&mut entry.children);
        }
    }
}

pub(crate) fn parse_toolbar_event(raw: &str) -> ToolbarEvent {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ToolbarEvent::Empty;
    }
    if trimmed == "hide" || trimmed == "null" || trimmed == "\"hide\"" {
        return ToolbarEvent::Hide;
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
        && val.get("kind").and_then(|v| v.as_str()) == Some("installSnippet")
    {
        if let Some(snip) = val.get("snippet").and_then(|v| v.as_str()) {
            return ToolbarEvent::InstallSnippet(snip.to_owned());
        }
        return ToolbarEvent::Empty;
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
        && val.get("kind").and_then(|v| v.as_str()) == Some("open-settings")
    {
        if let Some(ext_id) = val.get("extensionId").and_then(|v| v.as_str()) {
            return ToolbarEvent::OpenSettings(ext_id.to_owned());
        }
        return ToolbarEvent::Empty;
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
        && val.get("kind").and_then(|v| v.as_str()) == Some("result")
    {
        if let Ok(res) = serde_json::from_value::<ResultPayload>(val) {
            return ToolbarEvent::Result(Box::new(ResultBubbleState {
                x: res.x,
                y: res.y,
                rev: res.rev,
                place: BarPlace::parse(res.place.as_deref()),
                text: res.text,
                ok: res.ok,
                pastable: res.pastable,
                large: res.large,
                preview: res.preview,
                image_svg: res.image_svg,
                image_data_uri: res.image_data_uri,
                image_file_path: res.image_file_path,
                image_size: res
                    .image_width
                    .zip(res.image_height)
                    .map(|(w, h)| (w as f32, h as f32)),
                bubble_id: res.bubble_id,
                window: res.window,
                card: res.card,
                work_area: res.work_area,
            }));
        }
        return ToolbarEvent::Empty;
    }
    let Ok(payload) = serde_json::from_str::<BarPayload>(trimmed) else {
        return ToolbarEvent::Empty;
    };
    ToolbarEvent::Show(ActionBarState {
        x: payload.x,
        y: payload.y,
        rev: payload.rev,
        place: BarPlace::parse(payload.place.as_deref()),
        labels: payload.labels,
        work_area: payload.work_area,
    })
}

pub(crate) fn result_bubble_frame_scaled(
    state: &ResultBubbleState,
    bar_size: u8,
    ui_scale: f32,
) -> (f32, f32, f32, f32) {
    result_bubble_frame_scaled_for(state, bar_size, ui_scale, false)
}

pub(crate) fn clamp_bubble_origin(
    mut win_x: f32,
    mut win_y: f32,
    total_w: f32,
    total_h: f32,
    work_area: Option<[f32; 4]>,
) -> (f32, f32) {
    if let Some([wl, wt, wr, wb]) = work_area {
        let min_win_x = wl + 4.0 - BAR_PAD_X;
        let max_win_x = wr - 4.0 - total_w + BAR_PAD_X;
        if max_win_x >= min_win_x {
            win_x = win_x.clamp(min_win_x, max_win_x);
        }
        let min_win_y = wt + 4.0 - BAR_PAD_TOP;
        let max_win_y = wb - 4.0 - total_h + BAR_PAD_BOTTOM;
        if max_win_y >= min_win_y {
            win_y = win_y.clamp(min_win_y, max_win_y);
        }
    }
    (win_x, win_y)
}

pub(crate) fn result_bubble_frame_scaled_for(
    state: &ResultBubbleState,
    bar_size: u8,
    ui_scale: f32,
    detached: bool,
) -> (f32, f32, f32, f32) {
    let (raw_w, raw_h) = result_bubble_size_for(state, detached);
    let card_w = (raw_w * ui_scale).round();
    let card_h = (raw_h * ui_scale).round();
    let total_w = (card_w + BAR_PAD_X * 2.0).max(CONFIRM_PILL_MIN_WIDTH + BAR_PAD_X * 2.0);
    let total_h = card_h + BAR_PAD_TOP + BAR_PAD_BOTTOM;
    if state.large
        && let Some([wl, wt, wr, wb]) = state.work_area
    {
        let cx = (wl + wr) / 2.0;
        let cy = (wt + wb) / 2.0;
        return (
            (cx - total_w / 2.0).round(),
            (cy - total_h / 2.0).round(),
            total_w,
            total_h,
        );
    }
    let bar_h = BarMetrics::for_size_scaled(bar_size, ui_scale).bar_h;
    let win_x = (state.x - (total_w as f64 / 2.0)).round() as f32;
    let anchor_y = if state.place == BarPlace::Above {
        state.y - (card_h - bar_h) as f64
    } else {
        state.y
    };
    let win_y = (anchor_y - BAR_PAD_TOP as f64).round() as f32;
    let (win_x, win_y) = clamp_bubble_origin(win_x, win_y, total_w, total_h, state.work_area);
    (win_x, win_y, total_w, total_h)
}

#[cfg(test)]
pub(crate) fn result_bubble_frame_for(
    state: &ResultBubbleState,
    bar_size: u8,
) -> (f32, f32, f32, f32) {
    result_bubble_frame_scaled(state, bar_size, 1.0)
}

#[cfg(test)]
pub(crate) fn result_bubble_frame(state: &ResultBubbleState) -> (f32, f32, f32, f32) {
    result_bubble_frame_for(state, 1)
}

#[cfg(test)]
pub(crate) fn selection_bar_frame(state: &ActionBarState) -> (f32, f32, f32, f32) {
    let total_w = (crate::ui::action_bar::bar_width(&state.labels) + BAR_PAD_X * 2.0)
        .max(CONFIRM_PILL_MIN_WIDTH + BAR_PAD_X * 2.0);
    let total_h = crate::ui::action_bar::BAR_HEIGHT + BAR_PAD_TOP + BAR_PAD_BOTTOM;
    let win_x = (state.x - (total_w as f64 / 2.0)).round() as f32;
    let win_y = (state.y - BAR_PAD_TOP as f64).round() as f32;
    (win_x, win_y, total_w, total_h)
}

pub fn mioclip_shell(cfg: ShellConfig) -> impl IntoElement {
    crate::backend::iconify::ensure_icon_cache_pump();
    let backend = cfg.backend.clone();
    let initial_snap = backend.snapshot();
    apply_snapshot_env(&initial_snap);

    let headless = cfg.headless_mode;
    let launch_args = if headless {
        Vec::new()
    } else {
        backend.take_launch_args()
    };
    let silent_launch =
        !headless && initial_snap.silent_start && !launch_args.iter().any(|a| !a.trim().is_empty());

    let initial_ext_update_pref = initial_snap.check_ext_updates_on_startup;
    let tray_auto = signal(initial_snap.auto);
    let tray_hold = signal(initial_snap.hold);
    let snapshot = signal(initial_snap);
    let initial_prefs_tab = if cfg.initial_tab == 5 {
        "about"
    } else {
        "general"
    };
    let tab = signal(cfg.initial_tab.min(PAGES.len() - 1));
    let open_ext_settings = signal(None::<String>);
    let diag_log = DiagnosticLogController::new();
    let prefs_tab = signal(SharedString::from(initial_prefs_tab));
    let stats_tick = signal(0_u64);
    let store_versions: Signal<Rc<Vec<crate::backend::store::StoreVersionEntry>>> =
        signal(Rc::new(Vec::new()));
    let ext_update_count: Rc<dyn Fn() -> usize> = Rc::new(move || {
        let versions = store_versions.get();
        if versions.is_empty() {
            return 0;
        }
        snapshot.with(|s| {
            if !s.check_ext_updates_on_startup {
                return 0;
            }
            crate::backend::store::count_available_updates(
                &versions,
                &s.extensions,
                env!("CARGO_PKG_VERSION"),
            )
        })
    });
    let main_open = signal(!silent_launch);
    if !headless && os().is_desktop() {
        effect(move || {
            let open = main_open.get();
            set_macos_dock_visible(open);
        });
    }
    let main_win: Stored<Option<WindowRef>> = stored(None);
    let prev_ui_scale: Stored<u8> = stored(snapshot.with_untracked(|s| s.ui_scale));
    let global_err = signal(None::<String>);
    let needs_ax_permission = signal(backend.needs_accessibility_permission());
    let ax_poll_running = stored(false);
    let ax_owner = Owner::current();
    let start_ax_poll: Rc<dyn Fn()> = {
        let b_ax = backend.clone();
        Rc::new(move || {
            if headless
                || !untracked(|| main_open.try_get()).unwrap_or(false)
                || !untracked(|| needs_ax_permission.try_get()).unwrap_or(false)
                || ax_poll_running.try_with(|r| *r).unwrap_or(true)
            {
                return;
            }
            let _ = ax_poll_running.try_with(|r| *r = true);
            let b_poll = b_ax.clone();
            ax_owner.run(|| {
                spawn(async move {
                    loop {
                        timer(Duration::from_secs(1)).await;
                        if !untracked(|| main_open.try_get()).unwrap_or(false) {
                            let _ = ax_poll_running.try_with(|r| *r = false);
                            break;
                        }
                        if !b_poll.needs_accessibility_permission() {
                            let _ = needs_ax_permission.try_set(false);
                            let _ = ax_poll_running.try_with(|r| *r = false);
                            break;
                        }
                    }
                });
            });
        })
    };
    start_ax_poll();
    if !headless {
        let b_recheck = backend.clone();
        let start_poll_cb = Rc::clone(&start_ax_poll);
        effect(move || {
            let is_open = main_open.get();
            let _is_active = lifecycle() == nsh_core::platform::Lifecycle::Active;
            if !is_open {
                return;
            }
            let b_check = b_recheck.clone();
            let start_poll = Rc::clone(&start_poll_cb);
            spawn(async move {
                let missing = b_check.needs_accessibility_permission();
                if untracked(|| needs_ax_permission.try_get()) != Some(missing) {
                    let _ = needs_ax_permission.try_set(missing);
                }
                if missing {
                    start_poll();
                }
            });
        });
    }
    let b_ax_open = backend.clone();
    let on_open_ax_settings: Rc<dyn Fn()> = Rc::new(move || {
        let _ = b_ax_open.open_accessibility_settings();
        if !b_ax_open.needs_accessibility_permission() {
            let _ = needs_ax_permission.try_set(false);
        }
    });
    let bar_open = signal(false);

    // Resize the main window proportionally when the user switches UI scale live.
    let b_scale_trim = backend.clone();
    let scale_owner = Owner::current();
    effect(move || {
        let next_raw = snapshot.with(|s| s.ui_scale);
        let (changed, shrunk) = prev_ui_scale
            .try_with(|slot| {
                let prev = *slot;
                *slot = next_raw;
                (prev != next_raw, next_raw < prev)
            })
            .unwrap_or((false, false));
        if !changed {
            return;
        }
        let sc = mioclip_runtime::settings::UiScale::factor_for_u8(next_raw);
        let _ = main_win.try_with(|slot| {
            if let Some(wr) = slot {
                wr.set_bounds(WindowFrame {
                    x: None,
                    y: None,
                    width: Some(px((910.0 * sc).round())),
                    height: Some(px((620.0 * sc).round())),
                    animated: Some(false),
                });
            }
        });
        if shrunk && !headless {
            let b_trim = b_scale_trim.clone();
            scale_owner.run(|| {
                spawn(async move {
                    timer(Duration::from_millis(250)).await;
                    if !untracked(|| bar_open.try_get()).unwrap_or(false) {
                        b_trim.trim_memory();
                    }
                });
            });
        }
    });

    let bar_state = signal(ActionBarState::default());
    let result_state = signal(None::<ResultBubbleState>);
    let active_card_session = crate::ui::card_view::CardSessionHandle::new(
        mioclip_exec::ui::WindowId(0),
        mioclip_exec::card::ResultCardDoc::default(),
    );
    let active_card_bubble_id: Stored<u64> = stored(0);
    let last_result = signal(None::<ResultBubbleState>);
    const MAX_DETACHED_WINDOWS: usize = 8;
    struct DetachedBubbleEntry {
        pin_id: u64,
        bubble_id: u64,
        win: WindowRef,
        state_sig: Signal<ResultBubbleState>,
        card_session: Option<crate::ui::card_view::CardSessionHandle>,
        always_on_top: Signal<bool>,
        auto_dismiss: bool,
    }
    let pinned_seq: Stored<u64> = stored(0);
    let pinned_windows: Stored<Vec<DetachedBubbleEntry>> = stored(Vec::new());
    type RecallResultSlot = Rc<RefCell<Option<Rc<dyn Fn(ResultBubbleState)>>>>;
    let recall_slot: RecallResultSlot = Rc::new(RefCell::new(None));
    let open_path = signal(Vec::<usize>::new());
    let loading_pill_active = signal(false);
    let bar_ctrl = SelectionBarController::new();
    let bar_win: Stored<Option<WindowRef>> = stored(None);
    let exiting_confirm_rev: Stored<Option<u32>> = stored(None);
    let running_action_rev: Stored<Option<u32>> = stored(None);
    let guard_gen: Stored<u64> = stored(0);
    let hwnd_sync_gen: Stored<u64> = stored(0);

    // Keep the overlay window resized smoothly when hover dropdowns open/cascade/close
    // or when the toolbar collapses into the compact loading pill.
    let b_pos_overlay = backend.clone();
    effect(move || {
        let is_open = bar_open.get();
        let st = bar_state.get();
        let res = result_state.get();
        let path = open_path.get();
        let is_loading_pill = loading_pill_active.get();
        let (cur_bar_size, cur_ui_scale) = snapshot.with(|s| {
            (
                s.bar_size,
                mioclip_runtime::settings::UiScale::factor_for_u8(s.ui_scale),
            )
        });
        if !is_open || res.is_some() {
            return;
        }
        let (win_x, win_y, win_w, win_h, visual_aabb) = if is_loading_pill {
            let (wx, wy, ww, wh) = loading_pill_window_bounds(&st, cur_bar_size, cur_ui_scale);
            (
                wx,
                wy,
                ww,
                wh,
                [
                    wx + BAR_PAD_X,
                    wy + BAR_PAD_TOP,
                    wx + ww - BAR_PAD_X,
                    wy + wh - BAR_PAD_BOTTOM,
                ],
            )
        } else {
            let layout = compute_overlay_layout_scaled(&st, &path, cur_bar_size, cur_ui_scale);
            (
                layout.win_x,
                layout.win_y,
                layout.win_w,
                layout.win_h,
                overlay_visual_aabb(&layout),
            )
        };
        b_pos_overlay.set_overlay_visual_rect(Some(visual_aabb));
        let _ = bar_win.try_with(|slot| {
            if let Some(wr) = slot {
                wr.set_bounds(WindowFrame {
                    x: Some(px(win_x)),
                    y: Some(px(win_y)),
                    width: Some(px(win_w)),
                    height: Some(px(win_h)),
                    animated: Some(false),
                });
                b_pos_overlay.position_overlay(win_x, win_y, win_w, win_h);
            }
        });
    });

    let hud = StartupHudState::new();
    let owner = Owner::current();

    let updater =
        UpdaterController::new(Arc::clone(&cfg.updater_driver), wall_clock_ms, move || {
            snapshot.with(|s| UpdatePriority::from_str_value(&s.update_priority))
        });

    let backend_snap = backend.clone();
    let refresh_snapshot: Rc<dyn Fn()> = Rc::new(move || {
        let next = backend_snap.snapshot();
        apply_snapshot_env(&next);
        if untracked(|| tray_auto.try_get()) != Some(next.auto) {
            let _ = tray_auto.try_set(next.auto);
        }
        if untracked(|| tray_hold.try_get()) != Some(next.hold) {
            let _ = tray_hold.try_set(next.hold);
        }
        let _ = snapshot.try_set(next);
        if let Some(n) = untracked(|| stats_tick.try_get()) {
            let _ = stats_tick.try_set(n + 1);
        }
    });

    let idle_trim_gen: Stored<u64> = stored(0);
    let b_idle_trim = backend.clone();
    let schedule_idle_trim: Rc<dyn Fn()> = Rc::new(move || {
        if headless {
            return;
        }
        let tok = idle_trim_gen
            .try_with(|g| {
                *g = g.wrapping_add(1);
                *g
            })
            .unwrap_or(0);
        let b_trim = b_idle_trim.clone();
        owner.run(|| {
            spawn(async move {
                timer(Duration::from_millis(2500)).await;
                let still_current = idle_trim_gen.try_with(|g| *g == tok).unwrap_or(false);
                let idle = !untracked(|| bar_open.try_get()).unwrap_or(false)
                    && !untracked(|| main_open.try_get()).unwrap_or(false)
                    && pinned_windows
                        .try_with(|wins| wins.is_empty())
                        .unwrap_or(false);
                if still_current && idle {
                    b_trim.trim_memory();
                }
            });
        });
    });

    let refresh_show = refresh_snapshot.clone();
    let show_main: Rc<dyn Fn()> = Rc::new(move || {
        let _ = idle_trim_gen.try_with(|g| *g = g.wrapping_add(1));
        hud.dismiss();
        refresh_show();
        if !headless && os().is_desktop() {
            set_macos_dock_visible(true);
        }
        let _ = main_open.try_set(true);
        let _ = main_win.try_with(|slot| {
            if let Some(wr) = slot {
                wr.focus();
            }
        });
    });

    let stop_active_bar_guard: Rc<dyn Fn()> = Rc::new(move || {
        let _ = guard_gen.try_with(|g| *g += 1);
        let _ = hwnd_sync_gen.try_with(|g| *g += 1);
    });

    let close_selection_bar_immediate: Rc<dyn Fn()> = {
        let ctrl = bar_ctrl.clone();
        let stop = stop_active_bar_guard.clone();
        let trim_after_close = schedule_idle_trim.clone();
        let b_clear = backend.clone();
        Rc::new(move || {
            stop();
            let _ = exiting_confirm_rev.try_with(|r| *r = None);
            let _ = running_action_rev.try_with(|r| *r = None);
            let _ = loading_pill_active.try_set(false);
            ctrl.cancel_exit();
            let existing = bar_win.try_with(|slot| slot.take()).flatten();
            let had_open = existing.is_some() || untracked(|| bar_open.try_get()).unwrap_or(false);
            if let Some(wr) = existing {
                wr.close();
            }
            b_clear.set_overlay_visual_rect(None);
            let _ = result_state.try_set(None);
            let _ = bar_open.try_set(false);
            if had_open {
                trim_after_close();
            }
        })
    };

    let dismiss_selection_bar: Rc<dyn Fn()> = {
        let ctrl = bar_ctrl.clone();
        let stop = stop_active_bar_guard.clone();
        let close_imm = close_selection_bar_immediate.clone();
        Rc::new(move || {
            if !untracked(|| bar_open.try_get()).unwrap_or(false) {
                return;
            }
            stop();
            let cur_place = bar_state
                .try_get()
                .map(|s| s.place)
                .unwrap_or(BarPlace::Below);
            let close_done = close_imm.clone();
            ctrl.play_exit(ExitRequest {
                delay_ms: None,
                variant: ExitVariant::Dismiss,
                place: cur_place,
                confirm_text: None,
                on_done: Box::new(move || close_done()),
            });
        })
    };

    let backend_hotkey = backend.clone();
    let backend_hotkey_save = backend.clone();
    let backend_hotkey_resume = backend.clone();
    let close_hk = close_selection_bar_immediate.clone();
    let refresh_hk = refresh_snapshot.clone();
    let hk_registered = signal(None::<String>);
    let hk_pending = signal(false);
    let hk_error = signal(None::<String>);
    let hk_paused = signal(false);
    let shortcut_ctrl = ShortcutController {
        registered: hk_registered,
        pending: hk_pending,
        error: hk_error,
        bind_fn: Rc::new(
            move |spec: String,
                  enable: bool,
                  save: bool,
                  on_done: Option<Box<dyn FnOnce(bool)>>| {
                if hk_pending.get_untracked() {
                    if let Some(cb) = on_done {
                        cb(false);
                    }
                    return;
                }
                hk_error.set(None);
                let trimmed = spec.trim().to_owned();
                let key = trimmed.to_ascii_lowercase();
                let persist_shortcut = {
                    let b_save = backend_hotkey_save.clone();
                    let close = close_hk.clone();
                    let refresh = refresh_hk.clone();
                    move |val: &str, en: bool| -> Result<(), String> {
                        close();
                        let err = b_save.change("shortcut", val, en);
                        if !err.is_empty() {
                            Err(err)
                        } else {
                            refresh();
                            Ok(())
                        }
                    }
                };

                if headless {
                    if enable
                        && (trimmed.is_empty()
                            || Shortcut::parse(&trimmed, cfg!(target_os = "macos")).is_err())
                    {
                        hk_error.set(Some(t("快捷键已被占用或格式无效").to_owned()));
                        if let Some(cb) = on_done {
                            cb(false);
                        }
                        return;
                    }
                    if save && let Err(err) = persist_shortcut(&trimmed, enable) {
                        hk_error.set(Some(err));
                        if let Some(cb) = on_done {
                            cb(false);
                        }
                        return;
                    }
                    hk_registered.set(if enable && !key.is_empty() {
                        Some(key)
                    } else {
                        None
                    });
                    if let Some(cb) = on_done {
                        cb(true);
                    }
                    return;
                }

                let b = backend_hotkey.clone();
                hk_pending.set(true);
                owner.run(|| {
                    spawn(async move {
                        let old = hk_registered.get_untracked();
                        let was_paused = hk_paused.get_untracked();
                        if enable && (was_paused || old.as_deref() != Some(key.as_str())) {
                            if trimmed.is_empty()
                                || Shortcut::parse(&trimmed, cfg!(target_os = "macos")).is_err()
                            {
                                let _ = hk_error
                                    .try_set(Some(t("快捷键已被占用或格式无效").to_owned()));
                                let _ = hk_pending.try_set(false);
                                if let Some(cb) = on_done {
                                    cb(false);
                                }
                                return;
                            }
                            let key_log = key.clone();
                            let ans = owner.run(|| {
                                register_global_shortcut(&key, move || {
                                    tracing::debug!(shortcut = %key_log, "global hotkey pressed");
                                    if !b.trigger() {
                                        let _ = global_err
                                            .try_set(Some(t("快捷键尚未启用").to_owned()));
                                    }
                                })
                            });
                            if !ans.await {
                                let _ = hk_error
                                    .try_set(Some(t("快捷键已被占用或格式无效").to_owned()));
                                let _ = hk_pending.try_set(false);
                                if let Some(cb) = on_done {
                                    cb(false);
                                }
                                return;
                            }
                        }
                        if save && let Err(err) = persist_shortcut(&trimmed, enable) {
                            if enable && (was_paused || old.as_deref() != Some(key.as_str())) {
                                unregister_global_shortcut(&key);
                            }
                            let _ = hk_error.try_set(Some(err));
                            let _ = hk_pending.try_set(false);
                            if let Some(cb) = on_done {
                                cb(false);
                            }
                            return;
                        }
                        if !was_paused
                            && let Some(prev) = old
                            && (!enable || prev != key)
                        {
                            unregister_global_shortcut(&prev);
                        }
                        let _ = hk_paused.try_set(false);
                        let _ = hk_registered.try_set(if enable && !key.is_empty() {
                            Some(key)
                        } else {
                            None
                        });
                        let _ = hk_pending.try_set(false);
                        if let Some(cb) = on_done {
                            cb(true);
                        }
                    });
                });
            },
        ),
        pause_fn: Rc::new(move || {
            if !headless && let Some(prev) = hk_registered.get_untracked() {
                unregister_global_shortcut(&prev);
                hk_paused.set(true);
            }
        }),
        resume_fn: Rc::new(move || {
            if !headless && hk_paused.get_untracked() {
                hk_paused.set(false);
                if let Some(prev) = hk_registered.get_untracked() {
                    let b = backend_hotkey_resume.clone();
                    let prev_log = prev.clone();
                    owner.run(|| {
                        spawn(async move {
                            let _ = register_global_shortcut(&prev, move || {
                                tracing::debug!(shortcut = %prev_log, "global hotkey pressed");
                                if !b.trigger() {
                                    let _ =
                                        global_err.try_set(Some(t("快捷键尚未启用").to_owned()));
                                }
                            })
                            .await;
                        });
                    });
                }
            }
        }),
    };

    let backend_change = backend.clone();
    let ref_after_ch = refresh_snapshot.clone();
    let close_on_ch = close_selection_bar_immediate.clone();
    let on_change: crate::ui::ChangeCallback = Rc::new(move |key: &str, val: &str, en: bool| {
        close_on_ch();
        global_err.set(None);
        let err = backend_change.change(key, val, en);
        if !err.is_empty() {
            global_err.set(Some(err));
        } else {
            ref_after_ch();
        }
    });

    let installer = InstallerController::new(
        backend.clone(),
        {
            let r = refresh_snapshot.clone();
            move || r()
        },
        move || {
            tab.set(4);
            prefs_tab.set(SharedString::from("about"));
            updater.check_in_background(true);
        },
    );
    let sub_ctrl = RuleSubscriptionController::new(
        backend.clone(),
        {
            let r = refresh_snapshot.clone();
            move || r()
        },
        move || {
            tab.set(4);
            prefs_tab.set(SharedString::from("about"));
            updater.check_in_background(true);
        },
    );

    let route_link_or_path: Rc<dyn Fn(String)> = {
        let inst = installer.clone();
        let subs = sub_ctrl.clone();
        let show_route = show_main.clone();
        Rc::new(move |raw: String| {
            let trimmed = raw
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .trim()
                .to_owned();
            if trimmed.is_empty() {
                return;
            }
            if let Some(rest) = trimmed.strip_prefix("mioclip://") {
                if let Ok(parsed) = url::Url::parse(&trimmed) {
                    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
                    let url_param = parsed
                        .query_pairs()
                        .find(|(k, _)| k == "url" || k == "src")
                        .map(|(_, v)| v.into_owned());
                    if host.contains("rule") || host.contains("sub") {
                        tab.set(2);
                        show_route();
                        if url_param.is_some() || parsed.query().is_some() {
                            subs.probe_source("url", trimmed);
                        } else {
                            subs.open_link_prompt(None);
                        }
                        return;
                    } else if host.contains("install") || host.contains("ext") {
                        tab.set(1);
                        show_route();
                        if let Some(u) = url_param.filter(|u| !u.trim().is_empty()) {
                            inst.prepare_url(u);
                        } else {
                            inst.open_link(None);
                        }
                        return;
                    }
                }
                if !rest.is_empty() {
                    tab.set(1);
                    show_route();
                }
                return;
            }

            let (uri, match_target) = if trimmed.starts_with("file://") {
                let decoded = url::Url::parse(&trimmed)
                    .ok()
                    .and_then(|u| u.to_file_path().ok())
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| trimmed.clone());
                (trimmed.clone(), decoded)
            } else {
                let u = url::Url::from_file_path(&trimmed)
                    .map(|u| u.to_string())
                    .unwrap_or_else(|_| trimmed.clone());
                (u, trimmed.clone())
            };
            let lower = match_target
                .split('?')
                .next()
                .unwrap_or(&match_target)
                .to_ascii_lowercase();
            if lower.ends_with(".miocliprules") || lower.ends_with(".json") {
                tab.set(2);
                show_route();
                subs.handle_dropped_uris(&[uri], &[]);
            } else if lower.ends_with(".mioclipextz")
                || lower.ends_with(".popclipextz")
                || lower.ends_with(".zip")
            {
                tab.set(1);
                show_route();
                inst.handle_dropped_uris(&[uri], &[]);
            }
        })
    };

    if !headless {
        set_quit_mode(QuitMode::Explicit);

        let show_reopen = show_main.clone();
        on_reopen(move || show_reopen());

        // Reactive system tray menu (and macOS Dock menu).
        let show_t1 = show_main.clone();
        let show_t2 = show_main.clone();
        let show_d1 = show_main.clone();
        let show_d2 = show_main.clone();
        let show_click = show_main.clone();
        let ch_auto = on_change.clone();
        let ch_hold = on_change.clone();
        let ch_d_auto = on_change.clone();
        let ch_d_hold = on_change.clone();
        let close_quit = close_selection_bar_immediate.clone();
        let backend_quit = backend.clone();
        let backend_recall_eff = backend.clone();
        let recall_slot_eff = Rc::clone(&recall_slot);
        effect(move || {
            let auto = tray_auto.get();
            let hold = tray_hold.get();
            let has_last_result = last_result.with(|r| r.is_some());
            let _ = crate::i18n::language();
            let show_1 = show_t1.clone();
            let show_2 = show_t2.clone();
            let show_d1 = show_d1.clone();
            let show_d2 = show_d2.clone();
            let show_clk = show_click.clone();
            let ch_a = ch_auto.clone();
            let ch_h = ch_hold.clone();
            let ch_da = ch_d_auto.clone();
            let ch_dh = ch_d_hold.clone();
            let close_q = close_quit.clone();
            let b_q = backend_quit.clone();
            let b_recall = backend_recall_eff.clone();
            let b_dock_recall = backend_recall_eff.clone();
            let recall_slot_tray = Rc::clone(&recall_slot_eff);
            let recall_slot_dock = Rc::clone(&recall_slot_eff);
            let tray_item = tray().icon(tray_icon()).tooltip("MioClip").menu([
                MenuItem::new(t("显示主界面")).on_select(move || show_1()),
                MenuItem::new(t("打开扩展中心")).on_select(move || {
                    tab.set(1);
                    global_err.set(None);
                    show_2();
                }),
                MenuItem::new(t("显示上次结果"))
                    .disabled(!has_last_result)
                    .on_select(move || {
                        if let Some(mut res) = last_result.get_untracked() {
                            if let Some((cx, cy)) = b_recall.cursor_pos_dip() {
                                res.x = cx as f64;
                                res.y = cy as f64;
                            }
                            res.place = BarPlace::Below;
                            if let Some(cb) = recall_slot_tray.borrow().as_ref() {
                                cb(res);
                            }
                        }
                    }),
                MenuItem::separator(),
                MenuItem::new(t("划词弹出"))
                    .checked(auto)
                    .on_select(move || ch_a("auto", "", !auto)),
                MenuItem::new(t("长按粘贴"))
                    .checked(hold)
                    .on_select(move || ch_h("hold", "", !hold)),
                MenuItem::separator(),
                MenuItem::new(t("退出")).on_select(move || {
                    let _ = pinned_windows.try_with(|wins| {
                        for entry in wins.drain(..) {
                            entry.win.close();
                        }
                    });
                    close_q();
                    b_q.dismiss();
                    quit();
                }),
            ]);
            #[cfg(target_os = "macos")]
            {
                let _ = show_clk;
                set_tray(tray_item);
            }
            #[cfg(not(target_os = "macos"))]
            set_tray(tray_item.on_click(move |_| show_clk()));

            set_dock_menu(vec![
                MenuItem::new(t("显示主界面")).on_select(move || show_d1()),
                MenuItem::new(t("打开扩展中心")).on_select(move || {
                    tab.set(1);
                    global_err.set(None);
                    show_d2();
                }),
                MenuItem::new(t("显示上次结果"))
                    .disabled(!has_last_result)
                    .on_select(move || {
                        if let Some(mut res) = last_result.get_untracked() {
                            if let Some((cx, cy)) = b_dock_recall.cursor_pos_dip() {
                                res.x = cx as f64;
                                res.y = cy as f64;
                            }
                            res.place = BarPlace::Below;
                            if let Some(cb) = recall_slot_dock.borrow().as_ref() {
                                cb(res);
                            }
                        }
                    }),
                MenuItem::separator(),
                MenuItem::new(t("划词弹出"))
                    .checked(auto)
                    .on_select(move || ch_da("auto", "", !auto)),
                MenuItem::new(t("长按粘贴"))
                    .checked(hold)
                    .on_select(move || ch_dh("hold", "", !hold)),
            ]);
        });

        let (shortcut_enabled, hotkey, auto_on, hold_on) =
            snapshot.with_untracked(|s| (s.shortcut_enabled, s.hotkey.clone(), s.auto, s.hold));
        if shortcut_enabled && !hotkey.trim().is_empty() {
            shortcut_ctrl.bind(hotkey.clone(), true, false);
        }
        if silent_launch {
            let sub_text = if shortcut_enabled && !hotkey.is_empty() {
                format!("{} {}", t("划词即刻弹出，或按"), hotkey)
            } else if auto_on {
                t("选中文本即刻弹出工具条").to_owned()
            } else if hold_on {
                t("长按输入区即可弹出粘贴").to_owned()
            } else {
                t("点击托盘图标打开主界面").to_owned()
            };
            hud.show(SharedString::from(sub_text));
        }

        // Launch CLI deep-links/packages
        for arg in launch_args {
            route_link_or_path(arg);
        }

        // Listen to second instances (`SecondInstance::current` already strips argv[0])
        let route_si = route_link_or_path.clone();
        let show_si = show_main.clone();
        spawn(async move {
            loop {
                let second = next_second_instance().await;
                let non_empty: Vec<String> = second
                    .args
                    .into_iter()
                    .filter(|a| !a.trim().is_empty())
                    .collect();
                if non_empty.is_empty() {
                    show_si();
                } else {
                    for arg in non_empty {
                        route_si(arg);
                    }
                    show_si();
                }
            }
        });

        // Listen to OS URL-scheme opens (e.g. macOS Launch Services `mioclip://` Apple Events).
        let route_url = route_link_or_path.clone();
        let show_url = show_main.clone();
        spawn(async move {
            loop {
                let url = next_url_scheme_open().await;
                if !url.trim().is_empty() {
                    route_url(url);
                    show_url();
                }
            }
        });

        // Listen to OS file-open events (e.g. macOS Finder double-click / Open With).
        let route_files = route_link_or_path.clone();
        let show_files = show_main.clone();
        spawn(async move {
            loop {
                let files = next_open_files().await;
                let mut handled = false;
                for path in files {
                    let s = path.to_string_lossy().into_owned();
                    if !s.trim().is_empty() {
                        route_files(s);
                        handled = true;
                    }
                }
                if handled {
                    show_files();
                }
            }
        });

        // Detach a result bubble into its own independent movable window (optionally always on top
        // or auto-dismissed on blur/Esc when `auto_dismiss` is true).
        let open_detached_bubble: Rc<dyn Fn(ResultBubbleState, bool, bool)> = {
            let b_pin = backend.clone();
            let close_imm = close_selection_bar_immediate.clone();
            let show_pin_settings = Rc::clone(&show_main);
            let owner_pin = owner;
            Rc::new(
                move |res: ResultBubbleState, initial_on_top: bool, auto_dismiss: bool| {
                    // If this streaming bubble_id already owns a detached window, update it in place.
                    if res.bubble_id != 0 {
                        let existing = pinned_windows
                            .try_with(|wins| {
                                wins.iter().find(|e| e.bubble_id == res.bubble_id).map(|e| {
                                    (
                                        e.state_sig,
                                        e.card_session.clone(),
                                        e.always_on_top,
                                        e.win.clone(),
                                    )
                                })
                            })
                            .flatten();
                        if let Some((st_sig, sess_opt, top_sig, wr)) = existing {
                            if let (Some(sess), Some(new_card)) = (sess_opt, res.card.clone()) {
                                sess.replace_top_doc(new_card);
                            }
                            let _ = st_sig.try_set(res);
                            if !top_sig.get_untracked() {
                                wr.focus();
                            }
                            return;
                        }
                    }

                    // Only keep one unpinned transient movable popup open at a time.
                    if auto_dismiss {
                        let stale: Vec<WindowRef> = pinned_windows
                            .try_with(|wins| {
                                let mut out = Vec::new();
                                let mut i = 0;
                                while i < wins.len() {
                                    if wins[i].auto_dismiss
                                        && !wins[i].always_on_top.get_untracked()
                                    {
                                        out.push(wins.remove(i).win);
                                    } else {
                                        i += 1;
                                    }
                                }
                                out
                            })
                            .unwrap_or_default();
                        for old_win in stale {
                            old_win.close();
                        }
                    }

                    // Enforce safety cap on detached windows by recycling the oldest one.
                    let evicted: Vec<WindowRef> = pinned_windows
                        .try_with(|wins| {
                            let mut out = Vec::new();
                            while wins.len() >= MAX_DETACHED_WINDOWS {
                                out.push(wins.remove(0).win);
                            }
                            out
                        })
                        .unwrap_or_default();
                    for old_win in evicted {
                        old_win.close();
                    }

                    let pin_id = pinned_seq
                        .try_with(|s| {
                            *s += 1;
                            *s
                        })
                        .unwrap_or(1);
                    let bubble_id_for_entry = res.bubble_id;
                    let (cur_bar_size, cur_ui_scale) = snapshot.with_untracked(|s| {
                        (
                            s.bar_size,
                            mioclip_runtime::settings::UiScale::factor_for_u8(s.ui_scale),
                        )
                    });
                    let is_resizable = res.window.is_resizable();
                    let (mut wx, mut wy, mut tw, mut th) =
                        result_bubble_frame_scaled_for(&res, cur_bar_size, cur_ui_scale, true);
                    let remember_pos_key = res.window.remember_position_key().map(str::to_owned);
                    if let Some(pos_key) = remember_pos_key.as_deref()
                        && let Some(saved) =
                            b_pin.remembered_window_bounds(bubble_id_for_entry, pos_key)
                    {
                        if is_resizable {
                            let min_w =
                                res.window.min_width.unwrap_or(300) as f32 + BAR_PAD_X * 2.0;
                            let min_h = res.window.min_height.unwrap_or(200) as f32
                                + BAR_PAD_TOP
                                + BAR_PAD_BOTTOM;
                            if let Some(sw) = saved.w {
                                tw = sw.max(min_w).clamp(min_w, 1280.0);
                            }
                            if let Some(sh) = saved.h {
                                th = sh.max(min_h).clamp(min_h, 1080.0);
                            }
                        }
                        (wx, wy) = clamp_bubble_origin(
                            (saved.x - BAR_PAD_X).round(),
                            (saved.y - BAR_PAD_TOP).round(),
                            tw,
                            th,
                            res.work_area,
                        );
                    }
                    let (cw, ch) = result_bubble_size_for(&res, true);

                    // Close the transient selection bar immediately so new selections stay unobstructed.
                    close_imm();
                    b_pin.dismiss_bar_keep_stream(bubble_id_for_entry);

                    let mut pin_attrs = WindowAttributes::for_kind(WindowKind::Panel);
                    pin_attrs.transparent = Some(true);
                    pin_attrs.shadow = Some(false);
                    pin_attrs.frame = Some(WindowFrameStyle::None);
                    pin_attrs.backdrop = Some(Backdrop::None);
                    // Open detached windows at Floating first so OS foreground-lock never spawns a
                    // non-topmost window behind the active app; non-pinned detached windows drop back
                    // to Normal right after initial presentation, while transient movable popups stay
                    // floating and auto-close on blur / Esc.
                    pin_attrs.level = Some(WindowLevel::Floating);
                    pin_attrs.taskbar = Some(!initial_on_top && !auto_dismiss);
                    pin_attrs.activate = Some(!initial_on_top);
                    pin_attrs.close_on_blur = Some(auto_dismiss);
                    // Card sessions handle Escape via the 7-level priority chain (Confirm -> ViewStack pop -> close).
                    pin_attrs.close_on_escape = Some(auto_dismiss && res.card.is_none());
                    pin_attrs.focusable = Some(true);
                    pin_attrs.movable = Some(res.window.movable.unwrap_or(true));
                    pin_attrs.resizable = Some(is_resizable);
                    if is_resizable {
                        let min_w = res.window.min_width.unwrap_or(300) as f32 + BAR_PAD_X * 2.0;
                        let min_h = res.window.min_height.unwrap_or(200) as f32
                            + BAR_PAD_TOP
                            + BAR_PAD_BOTTOM;
                        pin_attrs.min_size = Some(Some(size(px(min_w), px(min_h))));
                    }

                    let state_sig_entry = owner_pin.run(|| signal(res.clone()));
                    let card_session_entry = res.card.clone().map(|card_init| {
                        owner_pin.run(|| {
                            crate::ui::card_view::CardSessionHandle::new(
                                mioclip_exec::ui::WindowId(bubble_id_for_entry),
                                card_init,
                            )
                        })
                    });
                    let card_session_for_content = card_session_entry.clone();
                    let always_on_top_sig = owner_pin.run(|| signal(initial_on_top));

                    let b_copy = b_pin.clone();
                    let b_paste = b_pin.clone();
                    let b_close_stream = b_pin.clone();
                    let b_save_pos = b_pin.clone();
                    let remember_pos_key_c = remember_pos_key.clone();
                    let show_pin_st = Rc::clone(&show_pin_settings);
                    let trim_pin_close = schedule_idle_trim.clone();
                    let opened = owner_pin.run(|| {
                    open_window(
                        app_window()
                            .id(format!("pinned-result-{pin_id}"))
                            .kind(WindowKind::Panel)
                            .title("MioClip Result")
                            .default_position(WindowPosition::At(point(px(wx), px(wy))))
                            .default_size(size(px(tw), px(th)))
                            .attributes(pin_attrs)
                            .on_open_change(move |ev| {
                                if !ev.open {
                                    if bubble_id_for_entry != 0 {
                                        b_close_stream.cancel_card_stream(bubble_id_for_entry);
                                        b_close_stream
                                            .set_card_pinned_alive(bubble_id_for_entry, false);
                                    }
                                    let became_empty = pinned_windows
                                        .try_with(|wins| {
                                            wins.retain(|e| e.pin_id != pin_id);
                                            wins.is_empty()
                                        })
                                        .unwrap_or(false);
                                    if became_empty {
                                        trim_pin_close();
                                    }
                                }
                            })
                            .content(move || {
                                if let Some(pos_key) = remember_pos_key_c.clone() {
                                    let b_sp_bounds = b_save_pos.clone();
                                    current_window().on_bounds_change(move |bounds| {
                                        b_sp_bounds.save_remembered_window_bounds(
                                            bubble_id_for_entry,
                                            &pos_key,
                                            crate::backend::RememberedWindowBounds {
                                                x: bounds.origin.x.0 + BAR_PAD_X,
                                                y: bounds.origin.y.0 + BAR_PAD_TOP,
                                                w: is_resizable.then_some(bounds.size.width.0),
                                                h: is_resizable.then_some(bounds.size.height.0),
                                            },
                                        );
                                    });
                                }
                                let feedback = signal(None::<SharedString>);
                                let fb_gen = stored(0_u64);
                                let flash = move |msg: SharedString| {
                                    let tok = fb_gen
                                        .try_with(|g| {
                                            *g += 1;
                                            *g
                                        })
                                        .unwrap_or(1);
                                    let _ = feedback.try_set(Some(msg));
                                    spawn(async move {
                                        timer(Duration::from_millis(1200)).await;
                                        if fb_gen.try_with(|g| *g == tok).unwrap_or(false) {
                                            let _ = feedback.try_set(None);
                                        }
                                    });
                                };
                                let close_self = move || {
                                    let wr = pinned_windows
                                        .try_with(|wins| {
                                            wins.iter()
                                                .find(|e| e.pin_id == pin_id)
                                                .map(|e| e.win.clone())
                                        })
                                        .flatten();
                                    if let Some(w) = wr {
                                        w.close();
                                    }
                                };
                                let toggle_top = move || {
                                    let next = !always_on_top_sig.get_untracked();
                                    let _ = always_on_top_sig.try_set(next);
                                    let wr = pinned_windows
                                        .try_with(|wins| {
                                            wins.iter()
                                                .find(|e| e.pin_id == pin_id)
                                                .map(|e| e.win.clone())
                                        })
                                        .flatten();
                                    if let Some(w) = wr {
                                        let mut attrs = WindowAttributes::default();
                                        if auto_dismiss {
                                            attrs.level = Some(WindowLevel::Floating);
                                            attrs.taskbar = Some(false);
                                            attrs.close_on_blur = Some(!next);
                                            attrs.close_on_escape = Some(!next);
                                        } else {
                                            attrs.level = Some(if next {
                                                WindowLevel::Floating
                                            } else {
                                                WindowLevel::Normal
                                            });
                                            attrs.taskbar = Some(!next);
                                            attrs.close_on_blur = Some(false);
                                            attrs.close_on_escape = Some(false);
                                        }
                                        w.set(attrs);
                                    }
                                    flash(t_owned(if next { "已置顶" } else { "已取消置顶" }));
                                };

                                let b_cp = b_copy.clone();
                                let b_ps = b_paste.clone();
                                let b_ev = b_copy.clone();
                                let b_sp = b_copy.clone();
                                let b_au = b_copy.clone();
                                let b_ur = b_copy.clone();
                                let b_st = b_copy.clone();
                                let show_st = Rc::clone(&show_pin_st);
                                let bubble_id_pin = bubble_id_for_entry;
                                let inner_el: AnyElement = if let Some(pinned_session) = card_session_for_content.clone() {
                                    let b_card_cp = b_cp.clone();
                                    let b_card_ps = b_ps.clone();
                                    let sess_for_ev = pinned_session.clone();
                                    let sess_for_ev_v = pinned_session.clone();
                                    let b_ev_v = b_ev.clone();
                                    let card_cbs = crate::ui::card_view::CardCallbacks {
                                        on_copy: Rc::new(move |txt| {
                                            if b_card_cp.copy_text(&txt) {
                                                flash(t_owned("已复制"));
                                            }
                                        }),
                                        on_paste: Rc::new(move |txt| {
                                            if b_card_ps.paste_text(&txt) {
                                                flash(t_owned("已粘贴"));
                                            }
                                        }),
                                        on_speak: Rc::new(move |txt, lang| {
                                            let _ = b_sp.speak_text(&txt, lang.as_deref());
                                        }),
                                        on_audio: Rc::new(move |url| {
                                            let _ = b_au.play_audio_url(&url);
                                        }),
                                        on_open_url: Rc::new(move |url| {
                                            let _ = b_ur.open_external_url(&url);
                                        }),
                                        on_open_settings: Rc::new(move || {
                                            if let Some(ext_id) = b_st.card_extension_id(bubble_id_pin) {
                                                tab.set(1);
                                                show_st();
                                                open_ext_settings.set(Some(ext_id));
                                            }
                                        }),
                                        on_detach: Rc::new(|| {}),
                                        on_pin: Rc::new(toggle_top),
                                        on_close: Rc::new(close_self),
                                        on_event: Rc::new(move |_ev| {
                                            let _ = &sess_for_ev;
                                            let _ = &b_ev;
                                        }),
                                        on_event_for_view: Rc::new(move |vid, view_gen, source_key, ev| {
                                            let rx = b_ev_v.dispatch_card_event(
                                                bubble_id_pin,
                                                vid,
                                                view_gen,
                                                source_key,
                                                ev,
                                            );
                                            let s_rx = sess_for_ev_v.clone();
                                            s_rx.owner().run(|| {
                                                spawn(async move {
                                                    while let Ok(msg) = rx.recv().await {
                                                        match msg {
                                                            crate::backend::CardStreamEvent::Envelope(env) => {
                                                                s_rx.apply_envelope(*env);
                                                            }
                                                            crate::backend::CardStreamEvent::Error(err) => {
                                                                flash(SharedString::from(err));
                                                            }
                                                            crate::backend::CardStreamEvent::Done => break,
                                                        }
                                                    }
                                                });
                                            });
                                        }),
                                    };
                                    pinned_card_session(
                                        state_sig_entry.get_untracked(),
                                        feedback,
                                        always_on_top_sig,
                                        toggle_top,
                                        pinned_session,
                                        card_cbs,
                                        move |payload| {
                                            let ok = match payload {
                                                crate::ui::action_bar::ResultCopyPayload::Text(txt) => {
                                                    b_cp.copy_text(&txt)
                                                }
                                                crate::ui::action_bar::ResultCopyPayload::Image {
                                                    svg,
                                                    data_uri,
                                                    file_path,
                                                    size,
                                                } => b_cp.copy_image(
                                                    svg.as_deref(),
                                                    data_uri.as_deref(),
                                                    file_path.as_deref(),
                                                    size,
                                                ),
                                            };
                                            if ok {
                                                flash(t_owned("已复制"));
                                            }
                                        },
                                        move |txt| {
                                            if b_ps.paste_text(&txt) {
                                                flash(t_owned("已粘贴"));
                                            }
                                        },
                                        close_self,
                                    )
                                    .into_element()
                                } else {
                                    dynamic(move || {
                                        let cur_res = state_sig_entry.get();
                                        let b_cp_d = b_cp.clone();
                                        let b_ps_d = b_ps.clone();
                                        pinned_result_bubble(
                                            cur_res,
                                            feedback,
                                            always_on_top_sig,
                                            toggle_top,
                                            move |payload| {
                                                let ok = match payload {
                                                    crate::ui::action_bar::ResultCopyPayload::Text(txt) => {
                                                        b_cp_d.copy_text(&txt)
                                                    }
                                                    crate::ui::action_bar::ResultCopyPayload::Image {
                                                        svg,
                                                        data_uri,
                                                        file_path,
                                                        size,
                                                    } => b_cp_d.copy_image(
                                                        svg.as_deref(),
                                                        data_uri.as_deref(),
                                                        file_path.as_deref(),
                                                        size,
                                                    ),
                                                };
                                                if ok {
                                                    flash(t_owned("已复制"));
                                                }
                                            },
                                            move |txt| {
                                                if b_ps_d.paste_text(&txt) {
                                                    flash(t_owned("已粘贴"));
                                                }
                                            },
                                            close_self,
                                        )
                                        .into_element()
                                    })
                                    .into_element()
                                };
                                let inner: AnyElement = if (cur_ui_scale - 1.0).abs() < 0.001 {
                                    inner_el
                                } else {
                                    scroll()
                                        .w(px((cw * cur_ui_scale).round()))
                                        .h(px((ch * cur_ui_scale).round()))
                                        .scrollbar(nsh_core::ScrollbarSetting::Hidden)
                                        .zoom_range(1.0, 2.0)
                                        .zoom(cur_ui_scale)
                                        .content_offset(point(px(0.0), px(0.0)))
                                        .zoomable(false)
                                        .bounces_zoom(false)
                                        .center_content(false)
                                        .child(inner_el)
                                        .into_element()
                                };
                                view()
                                    .flex_1()
                                    .items_center()
                                    .justify_center()
                                    .pl(px(crate::ui::action_bar::BAR_PAD_X))
                                    .pr(px(crate::ui::action_bar::BAR_PAD_X))
                                    .pt(px(crate::ui::action_bar::BAR_PAD_TOP))
                                    .pb(px(crate::ui::action_bar::BAR_PAD_BOTTOM))
                                    .child(inner)
                            }),
                    )
                });
                    if let Some(wr) = opened {
                        if !initial_on_top {
                            wr.focus();
                            if !auto_dismiss {
                                let wr_norm = wr.clone();
                                owner_pin.run(|| {
                                    spawn(async move {
                                        timer(Duration::from_millis(60)).await;
                                        if !always_on_top_sig.get_untracked() {
                                            let mut attrs = WindowAttributes::default();
                                            attrs.level = Some(WindowLevel::Normal);
                                            wr_norm.set(attrs);
                                        }
                                    });
                                });
                            }
                        }
                        if bubble_id_for_entry != 0 && card_session_entry.is_some() {
                            b_pin.set_card_pinned_alive(bubble_id_for_entry, true);
                        }
                        let _ = pinned_windows.try_with(|wins| {
                            wins.push(DetachedBubbleEntry {
                                pin_id,
                                bubble_id: bubble_id_for_entry,
                                win: wr,
                                state_sig: state_sig_entry,
                                card_session: card_session_entry,
                                always_on_top: always_on_top_sig,
                                auto_dismiss,
                            });
                        });
                    }
                },
            )
        };
        let pin_result_bubble: Rc<dyn Fn(ResultBubbleState)> = {
            let open_det = Rc::clone(&open_detached_bubble);
            Rc::new(move |res: ResultBubbleState| open_det(res, true, false))
        };

        // Selection bar native event pump + dynamic overlay window lifecycle
        type ToolbarHandlerSlot = Rc<RefCell<Option<Weak<dyn Fn(String)>>>>;
        let weak_slot: ToolbarHandlerSlot = Rc::new(RefCell::new(None));
        let apply_toolbar_event: Rc<dyn Fn(ToolbarEvent)> = {
            let b_show = backend.clone();
            let b_act = backend.clone();
            let ctrl_bar = bar_ctrl.clone();
            let dismiss_fn = dismiss_selection_bar.clone();
            let close_fn = close_selection_bar_immediate.clone();
            let stop_guard = stop_active_bar_guard.clone();
            let ref_act = refresh_snapshot.clone();
            let weak_for_tasks = Rc::clone(&weak_slot);
            let show_main_ev = Rc::clone(&show_main);
            let installer_ev = installer.clone();
            let pin_fn = Rc::clone(&pin_result_bubble);
            let detach_fn = Rc::clone(&open_detached_bubble);

            Rc::new(move |ev: ToolbarEvent| {
                let (
                    win_x,
                    win_y,
                    total_w,
                    total_h,
                    next_place,
                    err_rev,
                    replay_enter,
                    visual_aabb,
                ) = match ev {
                    ToolbarEvent::Empty => return,
                    ToolbarEvent::InstallSnippet(snippet) => {
                        let _ = open_path.try_set(Vec::new());
                        dismiss_fn();
                        tab.set(1);
                        show_main_ev();
                        installer_ev.prepare_snippet(snippet);
                        return;
                    }
                    ToolbarEvent::OpenSettings(ext_id) => {
                        let _ = open_path.try_set(Vec::new());
                        dismiss_fn();
                        tab.set(1);
                        open_ext_settings.set(Some(ext_id));
                        show_main_ev();
                        return;
                    }
                    ToolbarEvent::Hide => {
                        if untracked(|| bar_open.try_get()).unwrap_or(false) {
                            let cur_rev = bar_state.get_untracked().rev;
                            let exiting_same = exiting_confirm_rev
                                .try_with(|r| *r == Some(cur_rev))
                                .unwrap_or(false);
                            if exiting_same {
                                return;
                            }
                        }
                        let _ = running_action_rev.try_with(|r| *r = None);
                        ctrl_bar.clear_pending();
                        let _ = open_path.try_set(Vec::new());
                        dismiss_fn();
                        return;
                    }
                    ToolbarEvent::Show(mut next_st) => {
                        for label in &mut next_st.labels {
                            label.title = t(&label.title).to_owned();
                            localize_menu_entries(&mut label.submenu);
                        }
                        let _ = exiting_confirm_rev.try_with(|r| *r = None);
                        let _ = running_action_rev.try_with(|r| *r = None);
                        let (cur_bar_size, cur_bar_max_items, cur_ui_scale) = snapshot
                            .with_untracked(|s| {
                                (
                                    s.bar_size,
                                    s.bar_max_items,
                                    mioclip_runtime::settings::UiScale::factor_for_u8(s.ui_scale),
                                )
                            });
                        let metrics = BarMetrics::for_size_scaled(cur_bar_size, cur_ui_scale);
                        let max_w = work_area_max_bar_width(next_st.work_area);
                        next_st.labels = collapse_overflow_actions(
                            &next_st.labels,
                            cur_bar_max_items,
                            max_w,
                            metrics,
                        );
                        let layout = compute_overlay_layout_scaled(
                            &next_st,
                            &[],
                            cur_bar_size,
                            cur_ui_scale,
                        );
                        let pl = next_st.place;

                        ctrl_bar.cancel_exit();
                        let _ = result_state.try_set(None);
                        bar_state.set(next_st);
                        let _ = open_path.try_set(Vec::new());
                        bar_open.set(true);
                        (
                            layout.win_x,
                            layout.win_y,
                            layout.win_w,
                            layout.win_h,
                            pl,
                            None,
                            true,
                            overlay_visual_aabb(&layout),
                        )
                    }
                    ToolbarEvent::UiEnvelope(env) => {
                        let bubble_id = env.window_id.0;
                        let cur_id = active_card_bubble_id.try_with(|v| *v).unwrap_or(0);
                        if cur_id == bubble_id && bubble_id != 0 {
                            active_card_session.apply_envelope((*env).clone());
                        }
                        if bubble_id != 0 {
                            let target_sess = pinned_windows
                                .try_with(|wins| {
                                    wins.iter()
                                        .find(|e| e.bubble_id == bubble_id)
                                        .and_then(|e| e.card_session.clone())
                                })
                                .flatten();
                            if let Some(sess) = target_sess {
                                sess.apply_envelope(*env);
                            }
                        }
                        return;
                    }
                    ToolbarEvent::Result(res_box) => {
                        let res = *res_box;
                        let _ = exiting_confirm_rev.try_with(|r| *r = None);
                        let _ = running_action_rev.try_with(|r| *r = None);
                        let _ = open_path.try_set(Vec::new());
                        if res.ok
                            && (!res.text.trim().is_empty()
                                || res.image_svg.is_some()
                                || res.image_data_uri.is_some()
                                || res.image_file_path.is_some()
                                || res.card.is_some())
                        {
                            let _ = last_result.try_set(Some(res.clone()));
                        }
                        let owned_by_detached = res.bubble_id != 0
                            && pinned_windows
                                .try_with(|wins| wins.iter().any(|e| e.bubble_id == res.bubble_id))
                                .unwrap_or(false);
                        if res.ok && (res.window.uses_panel_window() || owned_by_detached) {
                            detach_fn(
                                res.clone(),
                                res.window.is_always_on_top(),
                                res.window.is_close_on_blur(),
                            );
                            return;
                        }
                        if let Some(card_doc) = &res.card {
                            let _ = active_card_bubble_id.try_with(|v| *v = res.bubble_id);
                            active_card_session.reset_for_window(
                                mioclip_exec::ui::WindowId(res.bubble_id),
                                card_doc.clone(),
                            );
                        } else {
                            let _ = active_card_bubble_id.try_with(|v| *v = 0);
                        }
                        let already_showing_result =
                            result_state.with_untracked(|cur| cur.is_some());
                        let (cur_bar_size, cur_ui_scale) = snapshot.with_untracked(|s| {
                            (
                                s.bar_size,
                                mioclip_runtime::settings::UiScale::factor_for_u8(s.ui_scale),
                            )
                        });
                        let (wx, wy, tw, th) =
                            result_bubble_frame_scaled(&res, cur_bar_size, cur_ui_scale);
                        let pl = res.place;
                        let res_rev = res.rev;
                        let is_err = !res.ok;

                        ctrl_bar.cancel_exit();
                        ctrl_bar.clear_pending();
                        bar_state.update(|st| {
                            st.rev = res_rev;
                            st.place = pl;
                        });
                        let _ = result_state.try_set(Some(res));
                        bar_open.set(true);
                        (
                            wx,
                            wy,
                            tw,
                            th,
                            pl,
                            is_err.then_some(res_rev),
                            !already_showing_result || is_err,
                            [
                                wx + BAR_PAD_X,
                                wy + BAR_PAD_TOP,
                                wx + tw - BAR_PAD_X,
                                wy + th - BAR_PAD_BOTTOM,
                            ],
                        )
                    }
                };

                b_show.set_overlay_visual_rect(Some(visual_aabb));
                let existing = bar_win.try_with(|slot| slot.clone()).flatten();
                if let Some(wr) = existing {
                    wr.set_bounds(WindowFrame {
                        x: Some(px(win_x)),
                        y: Some(px(win_y)),
                        width: Some(px(total_w)),
                        height: Some(px(total_h)),
                        animated: Some(false),
                    });
                    b_show.position_overlay(win_x, win_y, total_w, total_h);
                    if replay_enter {
                        ctrl_bar.play_enter(next_place);
                    }
                } else {
                    let mut bar_attrs = WindowAttributes::for_kind(WindowKind::Overlay);
                    bar_attrs.transparent = Some(true);
                    bar_attrs.shadow = Some(false);
                    bar_attrs.focusable = Some(false);
                    bar_attrs.activate = Some(false);
                    bar_attrs.taskbar = Some(false);
                    bar_attrs.resizable = Some(false);
                    bar_attrs.frame = Some(WindowFrameStyle::None);
                    bar_attrs.backdrop = Some(Backdrop::None);
                    bar_attrs.level = Some(WindowLevel::Floating);
                    // On macOS (`nsh-platform-macos 0.11.0`), `WindowPointerEvents::BoxNone` on a
                    // non-activating `WindowKind::Overlay` (`NshPanel`) registers global/local
                    // `NSEventMask::MouseMoved` monitors (`box_none.rs`) that dynamically toggle
                    // `NSWindow.setIgnoresMouseEvents(!takes)`. That toggling stalls/throttles
                    // AppKit `NSTrackingArea` mouseMoved delivery across the overlay, causing
                    // severe hover-highlight and tooltip-switch lag (verified via A/B tests:
                    // inactive `WindowKind::Normal` is smooth, lag persisted with tooltips off,
                    // and switching to `Auto` alone—without `setAcceptsMouseMovedEvents(true)`—
                    // immediately restored smooth hover; upstream `longbridge/nsh#7360` also noted
                    // `WindowKind::Overlay` + `BoxNone` was unverified).
                    //
                    // With `transparent = true` (`isOpaque = false`, `clearColor`), macOS
                    // WindowServer natively passes clicks/hovers through fully transparent pixels
                    // (`alpha < 0.05`), so the `BAR_PAD_*` margins stay click-through under `Auto`.
                    // Note: do NOT omit `pointer_events` here—`WindowAttributes::for_kind(Overlay)`
                    // defaults to `WindowPointerEvents::None` (completely unclickable).
                    // Keep `BoxNone` on Windows/Linux where transparent margin pass-through relies
                    // on NSH's hit-testing.
                    #[cfg(target_os = "macos")]
                    {
                        bar_attrs.pointer_events = Some(WindowPointerEvents::Auto);
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        bar_attrs.pointer_events = Some(WindowPointerEvents::BoxNone);
                    }

                    let stop_oc = stop_guard.clone();
                    let b_oc = b_show.clone();
                    let b_click = b_act.clone();
                    let ctrl_content = ctrl_bar.clone();
                    let ctrl_done = ctrl_bar.clone();
                    let close_act = close_fn.clone();
                    let stop_act = stop_guard.clone();
                    let ref_in = ref_act.clone();
                    let owner_act = owner;
                    let pin_for_win = Rc::clone(&pin_fn);
                    let detach_for_win = Rc::clone(&detach_fn);
                    let show_ov_for_win = Rc::clone(&show_main_ev);
                    let dismiss_ov_for_win = Rc::clone(&dismiss_fn);

                    let active_sess_win = active_card_session.clone();
                    let opened = owner.run(|| {
                        open_window(
                            app_window()
                                .id("selection")
                                .kind(WindowKind::Overlay)
                                .title("MioClip Actions")
                                .default_position(WindowPosition::At(point(px(win_x), px(win_y))))
                                .default_size(size(px(total_w), px(total_h)))
                                .attributes(bar_attrs)
                                .on_open_change(move |ev| {
                                    if !ev.open {
                                        let _ = bar_win.try_with(|slot| *slot = None);
                                        b_oc.set_overlay_visual_rect(None);
                                        let _ = bar_open.try_set(false);
                                        stop_oc();
                                    }
                                })
                                .content(move || {
                                    let b_click_in = b_click.clone();
                                    let close_in = close_act.clone();
                                    let stop_in = stop_act.clone();
                                    let ref_inner = ref_in.clone();
                                    let ctrl_done_in = ctrl_done.clone();
                                    let owner_click = owner_act;
                                    let b_cancel = b_click.clone();
                                    let ctrl_cancel = ctrl_done.clone();
                                    let close_cancel = close_in.clone();
                                    let stop_cancel = stop_in.clone();
                                    let b_res_copy = b_click.clone();
                                    let ctrl_res_copy = ctrl_done.clone();
                                    let close_res_copy = close_in.clone();
                                    let stop_res_copy = stop_in.clone();
                                    let b_res_paste = b_click.clone();
                                    let ctrl_res_paste = ctrl_done.clone();
                                    let close_res_paste = close_in.clone();
                                    let stop_res_paste = stop_in.clone();
                                    let b_res_close = b_click.clone();
                                    let close_res_dim = close_in.clone();
                                    let ctrl_res_dim = ctrl_done.clone();
                                    let stop_res_dim = stop_in.clone();
                                    let pin_cb = Rc::clone(&pin_for_win);
                                    let detach_ov = Rc::clone(&detach_for_win);
                                    let pin_ov = Rc::clone(&pin_cb);
                                    let b_ov_close = b_click.clone();
                                    let close_ov = close_in.clone();
                                    let stop_ov = stop_in.clone();
                                    let b_ov_cp = b_click.clone();
                                    let b_ov_ps = b_click.clone();
                                    let b_ov_sp = b_click.clone();
                                    let b_ov_au = b_click.clone();
                                    let b_ov_ur = b_click.clone();
                                    let b_ov_st = b_click.clone();
                                    let b_ov_ev = b_click.clone();
                                    let show_ov_st = Rc::clone(&show_ov_for_win);
                                    let close_ov_st = close_in.clone();
                                    let dismiss_ov_st = Rc::clone(&dismiss_ov_for_win);
                                    let active_sess_det = active_sess_win.clone();
                                    let active_sess_pin = active_sess_win.clone();
                                    let active_sess_ev = active_sess_win.clone();
                                    let active_sess_ov = active_sess_win.clone();
                                    let b_ov_ev_v = b_ov_ev.clone();
                                    let ov_card_cbs = crate::ui::card_view::CardCallbacks {
                                        on_copy: Rc::new(move |txt| {
                                            let _ = b_ov_cp.copy_text(&txt);
                                        }),
                                        on_paste: Rc::new(move |txt| {
                                            let _ = b_ov_ps.paste_text(&txt);
                                        }),
                                        on_speak: Rc::new(move |txt, lang| {
                                            let _ = b_ov_sp.speak_text(&txt, lang.as_deref());
                                        }),
                                        on_audio: Rc::new(move |url| {
                                            let _ = b_ov_au.play_audio_url(&url);
                                        }),
                                        on_open_url: Rc::new(move |url| {
                                            let _ = b_ov_ur.open_external_url(&url);
                                        }),
                                        on_open_settings: Rc::new(move || {
                                            let bid = result_state
                                                .get_untracked()
                                                .map(|r| r.bubble_id)
                                                .unwrap_or(0);
                                            if bid != 0
                                                && let Some(ext_id) = b_ov_st.card_extension_id(bid)
                                            {
                                                close_ov_st();
                                                dismiss_ov_st();
                                                tab.set(1);
                                                show_ov_st();
                                                open_ext_settings.set(Some(ext_id));
                                            }
                                        }),
                                        on_detach: Rc::new(move || {
                                            if let Some(mut snap) = result_state.get_untracked() {
                                                snap.card = Some(active_sess_det.top_doc_snapshot());
                                                detach_ov(snap, false, false);
                                            }
                                        }),
                                        on_pin: Rc::new(move || {
                                            if let Some(mut snap) = result_state.get_untracked() {
                                                snap.card = Some(active_sess_pin.top_doc_snapshot());
                                                pin_ov(snap);
                                            }
                                        }),
                                        on_close: Rc::new(move || {
                                            b_ov_close.dismiss();
                                            stop_ov();
                                            close_ov();
                                        }),
                                        on_event: Rc::new(|_| {}),
                                        on_event_for_view: Rc::new({
                                            let b_ev_v = b_ov_ev_v.clone();
                                            let sess_v = active_sess_ev.clone();
                                            move |vid, view_gen, source_key, ev| {
                                                let bid = result_state
                                                    .get_untracked()
                                                    .map(|r| r.bubble_id)
                                                    .unwrap_or(0);
                                                if bid == 0 {
                                                    return;
                                                }
                                                let rx = b_ev_v.dispatch_card_event(
                                                    bid,
                                                    vid,
                                                    view_gen,
                                                    source_key,
                                                    ev,
                                                );
                                                let s_rx = sess_v.clone();
                                                s_rx.owner().run(|| {
                                                    spawn(async move {
                                                        while let Ok(msg) = rx.recv().await {
                                                            let cur_bid = active_card_bubble_id
                                                                .try_with(|v| *v)
                                                                .unwrap_or(0);
                                                            if cur_bid != bid {
                                                                break;
                                                            }
                                                            match msg {
                                                                crate::backend::CardStreamEvent::Envelope(env) => {
                                                                    s_rx.apply_envelope(*env);
                                                                }
                                                                crate::backend::CardStreamEvent::Error(_) => {}
                                                                crate::backend::CardStreamEvent::Done => break,
                                                            }
                                                        }
                                                    });
                                                });
                                            }
                                        }),
                                    };
                                    selection_bar_overlay_with_session(
                                        bar_state,
                                        result_state,
                                        Some(active_sess_ov),
                                        Some(ov_card_cbs),
                                        open_path,
                                        loading_pill_active,
                                        ctrl_content.clone(),
                                        move || snapshot.with(|s| s.click_feedback),
                                        move || snapshot.with(|s| s.tooltip_speed),
                                        move || snapshot.with(|s| s.bar_size),
                                        move || {
                                            mioclip_runtime::settings::UiScale::factor_for_u8(
                                                snapshot.with(|s| s.ui_scale),
                                            )
                                        },
                                        move |action_id: u32| {
                                            let cur = bar_state.get_untracked();
                                            let found = find_menu_action(&cur, action_id);
                                            let is_deferred_wait =
                                                found.as_ref().is_some_and(|(_, _, dw)| *dw);
                                            let fake_offer = found.as_ref().map(|(t, ic, dw)| {
                                                crate::backend::ActionOffer {
                                                    title: t.clone(),
                                                    icon: ic.clone(),
                                                    separator: false,
                                                    deferred_wait: *dw,
                                                    has_submenu: false,
                                                    primary_action: false,
                                                    submenu: Vec::new(),
                                                }
                                            });
                                            if !is_deferred_wait {
                                                let outcome = b_click_in.run(cur.rev, action_id);
                                                if untracked(|| main_open.try_get())
                                                    .unwrap_or(false)
                                                {
                                                    ref_inner();
                                                } else if let Some(n) =
                                                    untracked(|| stats_tick.try_get())
                                                {
                                                    let _ = stats_tick.try_set(n + 1);
                                                }
                                                if outcome == "done" {
                                                    if snapshot.with_untracked(|s| s.click_feedback)
                                                        == 1
                                                    {
                                                        let _ = exiting_confirm_rev
                                                            .try_with(|r| *r = Some(cur.rev));
                                                        stop_in();
                                                        let confirm_txt =
                                                            confirm_label_for(fake_offer.as_ref());
                                                        let close_done = close_in.clone();
                                                        ctrl_done_in.play_exit(ExitRequest {
                                                            delay_ms: None,
                                                            variant: ExitVariant::Confirm,
                                                            place: cur.place,
                                                            confirm_text: Some(confirm_txt),
                                                            on_done: Box::new(move || {
                                                                close_done();
                                                            }),
                                                        });
                                                    } else {
                                                        close_in();
                                                    }
                                                } else if outcome == "stay" {
                                                    ref_inner();
                                                } else {
                                                    close_in();
                                                }
                                                return;
                                            }

                                            let spin_idx =
                                                if (action_id as usize) < cur.labels.len() {
                                                    action_id as usize
                                                } else {
                                                    open_path
                                                        .get_untracked()
                                                        .first()
                                                        .copied()
                                                        .unwrap_or(0)
                                                };
                                            let loading_lbl = loading_label_for(
                                                cur.labels
                                                    .get(action_id as usize)
                                                    .or(fake_offer.as_ref()),
                                            );
                                            ctrl_done_in.begin_pending(spin_idx, loading_lbl);
                                            let _ =
                                                running_action_rev.try_with(|r| *r = Some(cur.rev));
                                            stop_in();

                                            let b_wd = b_click_in.clone();
                                            let ctrl_wd = ctrl_done_in.clone();
                                            let close_wd = close_in.clone();
                                            let wd_rev = cur.rev;
                                            let wd_place = cur.place;
                                            owner_click.run(|| {
                                                spawn(async move {
                                                    timer(Duration::from_secs(185)).await;
                                                    let still_running = running_action_rev
                                                        .try_with(|r| *r == Some(wd_rev))
                                                        .unwrap_or(false)
                                                        && untracked(|| bar_open.try_get())
                                                            .unwrap_or(false)
                                                        && untracked(|| bar_state.try_get())
                                                            .is_some_and(|s| s.rev == wd_rev)
                                                        && untracked(|| result_state.try_get())
                                                            .flatten()
                                                            .is_none();
                                                    if still_running {
                                                        let _ = running_action_rev
                                                            .try_with(|r| *r = None);
                                                        b_wd.cancel_running();
                                                        ctrl_wd.clear_pending();
                                                        let close_done = close_wd.clone();
                                                        ctrl_wd.play_exit(ExitRequest {
                                                            delay_ms: None,
                                                            variant: ExitVariant::Dismiss,
                                                            place: wd_place,
                                                            confirm_text: None,
                                                            on_done: Box::new(move || {
                                                                close_done();
                                                            }),
                                                        });
                                                    }
                                                });
                                            });

                                            let b_async = b_click_in.clone();
                                            let ctrl_async = ctrl_done_in.clone();
                                            let close_async = close_in.clone();
                                            let ref_async = ref_inner.clone();
                                            owner_click.run(|| {
                                                spawn(async move {
                                                    let outcome =
                                                        b_async.run_async(cur.rev, action_id).await;
                                                    let _ = running_action_rev.try_with(|r| {
                                                        if *r == Some(cur.rev) {
                                                            *r = None;
                                                        }
                                                    });
                                                    if untracked(|| main_open.try_get())
                                                        .unwrap_or(false)
                                                    {
                                                        ref_async();
                                                    } else if let Some(n) =
                                                        untracked(|| stats_tick.try_get())
                                                    {
                                                        let _ = stats_tick.try_set(n + 1);
                                                    }
                                                    let still_active =
                                                        untracked(|| bar_open.try_get())
                                                            .unwrap_or(false)
                                                            && untracked(|| bar_state.try_get())
                                                                .is_some_and(|s| s.rev == cur.rev);
                                                    if !still_active {
                                                        return;
                                                    }
                                                    if outcome == "cancelled" {
                                                        let exiting_same = exiting_confirm_rev
                                                            .try_with(|r| *r == Some(cur.rev))
                                                            .unwrap_or(false);
                                                        if untracked(|| result_state.try_get())
                                                            .flatten()
                                                            .is_none()
                                                            && !exiting_same
                                                        {
                                                            ctrl_async.clear_pending();
                                                            let close_done = close_async.clone();
                                                            ctrl_async.play_exit(ExitRequest {
                                                                delay_ms: None,
                                                                variant: ExitVariant::Dismiss,
                                                                place: cur.place,
                                                                confirm_text: None,
                                                                on_done: Box::new(move || {
                                                                    close_done();
                                                                }),
                                                            });
                                                        }
                                                        return;
                                                    }
                                                    ctrl_async.clear_pending();
                                                    if outcome == "feedback" {
                                                        return;
                                                    }
                                                    if outcome == "done" {
                                                        if snapshot
                                                            .with_untracked(|s| s.click_feedback)
                                                            == 1
                                                        {
                                                            let _ = exiting_confirm_rev
                                                                .try_with(|r| *r = Some(cur.rev));
                                                            let confirm_txt = confirm_label_for(
                                                                fake_offer.as_ref(),
                                                            );
                                                            let close_done = close_async.clone();
                                                            ctrl_async.play_exit(ExitRequest {
                                                                delay_ms: None,
                                                                variant: ExitVariant::Confirm,
                                                                place: cur.place,
                                                                confirm_text: Some(confirm_txt),
                                                                on_done: Box::new(move || {
                                                                    close_done();
                                                                }),
                                                            });
                                                        } else {
                                                            close_async();
                                                        }
                                                    } else if outcome == "stay" {
                                                        let _ = exiting_confirm_rev
                                                            .try_with(|r| *r = None);
                                                        ref_async();
                                                    } else {
                                                        ctrl_async.play_exit(ExitRequest {
                                                            delay_ms: None,
                                                            variant: ExitVariant::Dismiss,
                                                            place: cur.place,
                                                            confirm_text: None,
                                                            on_done: Box::new(move || {
                                                                close_async();
                                                            }),
                                                        });
                                                    }
                                                });
                                            });
                                        },
                                        move || {
                                            let cur = bar_state.get_untracked();
                                            let _ = running_action_rev.try_with(|r| *r = None);
                                            let _ = exiting_confirm_rev
                                                .try_with(|r| *r = Some(cur.rev));
                                            b_cancel.cancel_running();
                                            stop_cancel();
                                            ctrl_cancel.clear_pending();
                                            let msg =
                                                if english() { "Cancelled" } else { "已取消" };
                                            let close_done = close_cancel.clone();
                                            ctrl_cancel.play_exit(ExitRequest {
                                                delay_ms: None,
                                                variant: ExitVariant::Confirm,
                                                place: cur.place,
                                                confirm_text: Some(msg.to_owned()),
                                                on_done: Box::new(move || close_done()),
                                            });
                                        },
                                        move |payload| {
                                            match payload {
                                                crate::ui::action_bar::ResultCopyPayload::Text(
                                                    txt,
                                                ) => {
                                                    let _ = b_res_copy.copy_text(&txt);
                                                }
                                                crate::ui::action_bar::ResultCopyPayload::Image {
                                                    svg,
                                                    data_uri,
                                                    file_path,
                                                    size,
                                                } => {
                                                    let _ = b_res_copy.copy_image(
                                                        svg.as_deref(),
                                                        data_uri.as_deref(),
                                                        file_path.as_deref(),
                                                        size,
                                                    );
                                                }
                                            }
                                            b_res_copy.cancel_running();
                                            let res_cur = result_state.get_untracked();
                                            let rev_now = res_cur
                                                .as_ref()
                                                .map(|r| r.rev)
                                                .unwrap_or_else(|| bar_state.get_untracked().rev);
                                            let place_now = res_cur
                                                .as_ref()
                                                .map(|r| r.place)
                                                .unwrap_or(BarPlace::Below);
                                            let _ = exiting_confirm_rev
                                                .try_with(|r| *r = Some(rev_now));
                                            stop_res_copy();
                                            let _ = result_state.try_set(None);
                                            let msg =
                                                if english() { "Copied" } else { "已复制" };
                                            let close_done = close_res_copy.clone();
                                            ctrl_res_copy.play_exit(ExitRequest {
                                                delay_ms: None,
                                                variant: ExitVariant::Confirm,
                                                place: place_now,
                                                confirm_text: Some(msg.to_owned()),
                                                on_done: Box::new(move || close_done()),
                                            });
                                        },
                                        move |txt| {
                                            let _ = b_res_paste.paste_text(&txt);
                                            let res_cur = result_state.get_untracked();
                                            let rev_now = res_cur
                                                .as_ref()
                                                .map(|r| r.rev)
                                                .unwrap_or_else(|| bar_state.get_untracked().rev);
                                            let place_now = res_cur
                                                .as_ref()
                                                .map(|r| r.place)
                                                .unwrap_or(BarPlace::Below);
                                            let _ = exiting_confirm_rev
                                                .try_with(|r| *r = Some(rev_now));
                                            stop_res_paste();
                                            let _ = result_state.try_set(None);
                                            let msg =
                                                if english() { "Pasted" } else { "已粘贴" };
                                            let close_done = close_res_paste.clone();
                                            ctrl_res_paste.play_exit(ExitRequest {
                                                delay_ms: None,
                                                variant: ExitVariant::Confirm,
                                                place: place_now,
                                                confirm_text: Some(msg.to_owned()),
                                                on_done: Box::new(move || close_done()),
                                            });
                                        },
                                        move |res_to_pin| {
                                            pin_cb(res_to_pin);
                                        },
                                        move || {
                                            b_res_close.dismiss();
                                            stop_res_dim();
                                            let place_now = result_state
                                                .get_untracked()
                                                .map(|r| r.place)
                                                .unwrap_or(BarPlace::Below);
                                            let close_done = close_res_dim.clone();
                                            ctrl_res_dim.play_exit(ExitRequest {
                                                delay_ms: None,
                                                variant: ExitVariant::Dismiss,
                                                place: place_now,
                                                confirm_text: None,
                                                on_done: Box::new(move || close_done()),
                                            });
                                        },
                                    )
                                }),
                        )
                    });
                    let _ = bar_win.try_with(|slot| *slot = opened);
                    b_show.position_overlay(win_x, win_y, total_w, total_h);
                }

                if untracked(|| main_open.try_get()).unwrap_or(false) {
                    ref_act();
                } else if let Some(n) = untracked(|| stats_tick.try_get()) {
                    let _ = stats_tick.try_set(n + 1);
                }

                // Schedule bar HWND registration polls (16ms, 50ms) and foreground guard (100ms).
                let sync_tok = hwnd_sync_gen
                    .try_with(|g| {
                        *g += 1;
                        *g
                    })
                    .unwrap_or(0);
                let guard_tok = guard_gen
                    .try_with(|g| {
                        *g += 1;
                        *g
                    })
                    .unwrap_or(0);

                let b_sync = b_show.clone();
                let weak_sync = Rc::clone(&weak_for_tasks);
                owner.run(|| {
                    spawn(async move {
                        timer(Duration::from_millis(16)).await;
                        if !hwnd_sync_gen.try_with(|g| *g == sync_tok).unwrap_or(false)
                            || !untracked(|| bar_open.try_get()).unwrap_or(false)
                        {
                            return;
                        }
                        let raw = b_sync.poll();
                        if !raw.is_empty()
                            && let Some(h) = weak_sync.borrow().as_ref().and_then(|w| w.upgrade())
                        {
                            h(raw);
                            return;
                        }
                        timer(Duration::from_millis(34)).await;
                        if !hwnd_sync_gen.try_with(|g| *g == sync_tok).unwrap_or(false)
                            || !untracked(|| bar_open.try_get()).unwrap_or(false)
                        {
                            return;
                        }
                        let raw = b_sync.poll();
                        if !raw.is_empty()
                            && let Some(h) = weak_sync.borrow().as_ref().and_then(|w| w.upgrade())
                        {
                            h(raw);
                        }
                    });
                });

                let b_guard = b_show.clone();
                let weak_guard = Rc::clone(&weak_for_tasks);
                let dismiss_guard = dismiss_fn.clone();
                owner.run(|| {
                    spawn(async move {
                        let initial_cursor = b_guard.cursor_pos_dip();
                        let mut armed = false;
                        let mut far_since: Option<std::time::Instant> = None;
                        loop {
                            timer(Duration::from_millis(100)).await;
                            if !guard_gen.try_with(|g| *g == guard_tok).unwrap_or(false)
                                || !untracked(|| bar_open.try_get()).unwrap_or(false)
                            {
                                break;
                            }
                            let raw = b_guard.poll();
                            if !raw.is_empty()
                                && let Some(h) =
                                    weak_guard.borrow().as_ref().and_then(|w| w.upgrade())
                            {
                                h(raw);
                                continue;
                            }
                            // Auto-dismiss when cursor stays beyond the DPI-scaled distance
                            // from the visual AABB (pill + open submenus) for 500ms.
                            if untracked(|| result_state.try_get()).flatten().is_some()
                                || exiting_confirm_rev
                                    .try_with(|r| r.is_some())
                                    .unwrap_or(false)
                                || running_action_rev
                                    .try_with(|r| r.is_some())
                                    .unwrap_or(false)
                            {
                                far_since = None;
                                continue;
                            }
                            if let Some((cx, cy)) = b_guard.cursor_pos_dip() {
                                let st = bar_state.get_untracked();
                                let path = open_path.get_untracked();
                                let (cur_bar_size, cur_ui_scale) = snapshot.with_untracked(|s| {
                                    (
                                        s.bar_size,
                                        mioclip_runtime::settings::UiScale::factor_for_u8(
                                            s.ui_scale,
                                        ),
                                    )
                                });
                                let aabb = overlay_visual_aabb(&compute_overlay_layout_scaled(
                                    &st,
                                    &path,
                                    cur_bar_size,
                                    cur_ui_scale,
                                ));
                                if aabb_distance_dip(cx, cy, aabb) <= BAR_AWAY_DISMISS_DISTANCE_DIP
                                {
                                    armed = true;
                                    far_since = None;
                                } else {
                                    if !armed
                                        && let Some((ix, iy)) = initial_cursor
                                        && (cx - ix).hypot(cy - iy) >= 8.0
                                    {
                                        armed = true;
                                    }
                                    if armed {
                                        let started =
                                            *far_since.get_or_insert_with(std::time::Instant::now);
                                        if started.elapsed()
                                            >= Duration::from_millis(BAR_AWAY_DISMISS_MS)
                                        {
                                            let _ = open_path.try_set(Vec::new());
                                            b_guard.dismiss();
                                            dismiss_guard();
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    });
                });

                if let Some(err_rev) = err_rev {
                    let b_err = b_show.clone();
                    let dismiss_err = dismiss_fn.clone();
                    owner.run(|| {
                        spawn(async move {
                            timer(Duration::from_millis(2800)).await;
                            let still = untracked(|| bar_open.try_get()).unwrap_or(false)
                                && untracked(|| result_state.try_get())
                                    .flatten()
                                    .is_some_and(|r| r.rev == err_rev);
                            if still {
                                b_err.dismiss();
                                dismiss_err();
                            }
                        });
                    });
                }
            })
        };
        {
            let apply_for_recall = Rc::clone(&apply_toolbar_event);
            *recall_slot.borrow_mut() = Some(Rc::new(move |res| {
                apply_for_recall(ToolbarEvent::Result(Box::new(res)));
            }));
        }
        let handle_toolbar_event: Rc<dyn Fn(String)> = {
            let apply_ev = Rc::clone(&apply_toolbar_event);
            Rc::new(move |raw: String| apply_ev(parse_toolbar_event(&raw)))
        };
        *weak_slot.borrow_mut() = Some(Rc::downgrade(&handle_toolbar_event));

        let b_pump = backend.clone();
        let handle_pump = handle_toolbar_event.clone();
        let apply_env_pump = Rc::clone(&apply_toolbar_event);
        spawn(async move {
            let initial = b_pump.poll();
            if !initial.is_empty() {
                handle_pump(initial);
            }
            while let Some(env) = b_pump.take_next_ui_envelope() {
                apply_env_pump(ToolbarEvent::UiEnvelope(Box::new(env)));
            }
            while let Ok(raw) = b_pump.wait_event().await {
                if !raw.is_empty() {
                    handle_pump(raw);
                }
                while let Some(env) = b_pump.take_next_ui_envelope() {
                    apply_env_pump(ToolbarEvent::UiEnvelope(Box::new(env)));
                }
            }
            drop(handle_pump);
        });

        let close_cleanup = close_selection_bar_immediate.clone();
        let b_cleanup = backend.clone();
        cleanup(move || {
            updater.dispose();
            unregister_all_global_shortcuts();
            close_cleanup();
            b_cleanup.dismiss();
            set_tray(None);
            set_dock_menu(None);
        });

        // Initial background update check & startup rule subscription sync
        let upd_boot = updater;
        let b_sync_boot = backend.clone();
        let b_ext_check = backend.clone();
        let b_boot_trim = backend.clone();
        let ref_sync_boot = refresh_snapshot.clone();
        let check_ext_boot = cfg.check_ext_updates_on_startup && initial_ext_update_pref;
        spawn(async move {
            timer(Duration::from_millis(1200)).await;
            upd_boot.check_in_background(false);
            if let Ok(done) = b_sync_boot
                .sync_subscriptions("@startup".to_owned(), false)
                .await
                && done.changed
            {
                ref_sync_boot();
            }
            if check_ext_boot && let Ok(cat) = b_ext_check.fetch_store_catalog(false).await {
                let entries: Vec<crate::backend::store::StoreVersionEntry> = cat
                    .extensions
                    .iter()
                    .map(crate::backend::store::StoreVersionEntry::from_item)
                    .collect();
                let _ = store_versions.try_set(Rc::new(entries));
            }
            timer(Duration::from_millis(1500)).await;
            if !untracked(|| bar_open.try_get()).unwrap_or(false) {
                b_boot_trim.trim_memory();
            }
        });
    } else if cfg.check_ext_updates_on_startup && initial_ext_update_pref {
        let b_ext_check = backend.clone();
        spawn(async move {
            if let Ok(cat) = b_ext_check.fetch_store_catalog(false).await {
                let entries: Vec<crate::backend::store::StoreVersionEntry> = cat
                    .extensions
                    .iter()
                    .map(crate::backend::store::StoreVersionEntry::from_item)
                    .collect();
                let _ = store_versions.try_set(Rc::new(entries));
            }
        });
    }

    let inst_drop = installer.clone();
    let sub_drop = sub_ctrl.clone();
    let build_main_content = {
        let backend_c = backend.clone();
        let on_change_c = on_change.clone();
        let refresh_c = refresh_snapshot.clone();
        let apply_hk_c = shortcut_ctrl.clone();
        let inst_c = installer.clone();
        let sub_c = sub_ctrl.clone();
        let ext_upd_c = ext_update_count.clone();

        move || {
            if !headless {
                let wr = current_window();
                let _ = main_win.try_with(|slot| *slot = Some(wr.clone()));
                let refresh_focus = refresh_c.clone();
                let backend_focus = backend_c.clone();
                let owner_focus = owner;
                wr.on_focus_change(move |focused| {
                    if focused {
                        let refresh_inner = refresh_focus.clone();
                        let b_sub = backend_focus.clone();
                        owner_focus.run(|| {
                            spawn(async move {
                                refresh_inner();
                                updater.check_in_background(false);
                                if let Ok(done) =
                                    b_sub.sync_subscriptions(String::new(), false).await
                                    && done.changed
                                {
                                    refresh_inner();
                                }
                            });
                        });
                    }
                });
                cleanup(move || {
                    let _ = main_win.try_with(|slot| *slot = None);
                });
            }

            let has_update: Rc<dyn Fn() -> bool> = Rc::new(move || {
                matches!(
                    updater.phase.get(),
                    UpdatePhase::Available | UpdatePhase::Downloading | UpdatePhase::Ready
                )
            });
            let hu_sb = has_update.clone();
            let ext_upd_sb = ext_upd_c.clone();
            let sb = sidebar(
                move || hu_sb(),
                move || ext_upd_sb() > 0,
                tab,
                move || snapshot.with(|s| s.auto),
                move || snapshot.with(|s| s.hold),
                move || {
                    snapshot.with(|s| {
                        s.extensions
                            .iter()
                            .filter(|e| e.enabled && e.error.is_none() && !e.separator)
                            .count()
                    })
                },
                move || {
                    snapshot.with(|s| {
                        let sub_active: usize = s
                            .subscriptions
                            .iter()
                            .filter(|sub| sub.enabled)
                            .map(|sub| sub.active_count)
                            .sum();
                        s.active_rule_count
                            .unwrap_or(sub_active + s.apps.len() + s.sites.len())
                    })
                },
                move |idx| {
                    global_err.set(None);
                    tab.set(idx);
                },
                {
                    let ch = on_change_c.clone();
                    move |k, v| ch(k, "", v)
                },
            );

            let inst_dialogs = inst_c.clone();
            let sub_dialogs = sub_c.clone();
            let page_body = view()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(
                    view()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .window_drag(true)
                        .style_with(move |s| {
                            if headless {
                                s.h(px(44.0)).pl(px(16.0)).pr(px(16.0))
                            } else {
                                let tb = title_bar();
                                let h = tb.top.0.max(44.0);
                                let pad = (tb.right.0 + 14.0).max(152.0);
                                s.h(px(h)).pl(px(pad)).pr(px(pad))
                            }
                        })
                        .child(
                            text(move || t_owned(PAGES[tab.get().min(PAGES.len() - 1)]))
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_primary),
                        ),
                )
                .child(ui_page_transition(
                    move || tab.get(),
                    scroll()
                        .test_id("main-scroll")
                        .flex_1()
                        .min_h(px(0.0))
                        .child(
                            view()
                                .p(px(14.0))
                                .pb(px(24.0))
                                .gap(px(12.0))
                                .child(when(
                                    move || global_err.get().is_some(),
                                    move || {
                                        text(move || global_err.get().unwrap_or_default())
                                            .text_size(px(13.0))
                                            .text_color(move || theme().destructive)
                                    },
                                ))
                                .child(accessibility_permission_banner(
                                    needs_ax_permission,
                                    on_open_ax_settings.clone(),
                                ))
                                .child(when(move || tab.get() == 0, {
                                    move || {
                                        overview_page(OverviewParams {
                                            get_snapshot: move || snapshot.get(),
                                            on_open_extensions: Rc::new(move || tab.set(1)),
                                            on_open_stats: Rc::new(move || tab.set(3)),
                                            on_preview_action: Rc::new(|_| {}),
                                        })
                                    }
                                }))
                                .child(when(move || tab.get() == 1, {
                                    let bc = backend_c.clone();
                                    let chc = on_change_c.clone();
                                    let rfc = refresh_c.clone();
                                    let ic = inst_c.clone();
                                    let ext_upd_ext = ext_upd_c.clone();
                                    move || {
                                        extensions_page(ExtensionListParams {
                                            backend: bc.clone(),
                                            installer: ic.clone(),
                                            on_change: chc.clone(),
                                            on_refresh_snapshot: rfc.clone(),
                                            get_extensions: move || {
                                                snapshot.with(|s| s.extensions.clone())
                                            },
                                            get_store_sources: Rc::new(move || {
                                                snapshot.with(|s| s.store_sources.clone())
                                            }),
                                            open_settings_id: open_ext_settings,
                                            ext_update_count: ext_upd_ext.clone(),
                                        })
                                    }
                                }))
                                .child(when(move || tab.get() == 2, {
                                    let bc = backend_c.clone();
                                    let chc = on_change_c.clone();
                                    let sc = sub_c.clone();
                                    move || {
                                        rules_page(RulesPageParams {
                                            backend: bc.clone(),
                                            sub_ctrl: sc.clone(),
                                            on_change: chc.clone(),
                                            get_subs: move || {
                                                snapshot.with(|s| s.subscriptions.clone())
                                            },
                                            get_apps: move || snapshot.with(|s| s.apps.clone()),
                                            get_sites: move || snapshot.with(|s| s.sites.clone()),
                                        })
                                    }
                                }))
                                .child(when(move || tab.get() == 3, {
                                    let bc = backend_c.clone();
                                    move || {
                                        statistics_page(
                                            bc.clone(),
                                            move || snapshot.get(),
                                            stats_tick,
                                        )
                                    }
                                }))
                                .child(when(move || tab.get() == 4, {
                                    let bc = backend_c.clone();
                                    let rfc = refresh_c.clone();
                                    let chc = on_change_c.clone();
                                    let hkc = apply_hk_c.clone();
                                    let hu_prefs = has_update.clone();
                                    move || {
                                        preferences_page(PreferencesParams {
                                            backend: bc.clone(),
                                            on_refresh_snapshot: rfc.clone(),
                                            get_snapshot: move || snapshot.get(),
                                            on_change: chc.clone(),
                                            shortcut: hkc.clone(),
                                            allow_login_item: !headless,
                                            active_tab: prefs_tab,
                                            updater,
                                            has_update: hu_prefs.clone(),
                                            diag_log,
                                        })
                                    }
                                })),
                        ),
                ))
                .child(inst_dialogs.dialogs())
                .child(sub_dialogs.dialogs())
                .child(diagnostic_log_modal(
                    diag_log,
                    backend_c.clone(),
                    move || snapshot.with(|s| s.extensions.clone()),
                    move || snapshot.with(|s| s.verbose_diag_log),
                    on_change_c.clone(),
                ));

            let ch_root_key = on_change_c.clone();
            let root_view = view()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex_row()
                .on_key_down(move |ev: &nsh_core::keyboard::KeyEvent| {
                    #[cfg(target_os = "macos")]
                    let primary_only = ev.modifiers.cmd && !ev.modifiers.ctrl && !ev.modifiers.alt;
                    #[cfg(not(target_os = "macos"))]
                    let primary_only = ev.modifiers.ctrl && !ev.modifiers.alt && !ev.modifiers.cmd;
                    if tab.get_untracked() != 1
                        || open_ext_settings.get_untracked().is_some()
                        || diag_log.open.get_untracked()
                        || !primary_only
                    {
                        return;
                    }
                    let is_z = ev.key.as_ref().eq_ignore_ascii_case("z")
                        || ev.code.as_ref().eq_ignore_ascii_case("KeyZ");
                    let is_y = ev.key.as_ref().eq_ignore_ascii_case("y")
                        || ev.code.as_ref().eq_ignore_ascii_case("KeyY");
                    if (is_z && ev.modifiers.shift) || (is_y && !ev.modifiers.shift) {
                        if snapshot.with_untracked(|s| s.can_redo_layout) {
                            ch_root_key("redoLayout", "", true);
                        }
                    } else if is_z
                        && !ev.modifiers.shift
                        && snapshot.with_untracked(|s| s.can_undo_layout)
                    {
                        ch_root_key("undoLayout", "", true);
                    }
                })
                .bg(move || {
                    let eff =
                        effective_material(snapshot.with(|s| WindowMaterial::parse(&s.material)));
                    if eff == WindowMaterial::None {
                        theme().background
                    } else if is_windows_acrylic(eff) {
                        AdaptiveColor::new(rgb(0xF4F5F7).opacity(0.48), rgb(0x1A1A1E).opacity(0.48))
                    } else {
                        AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.0), rgb(0x000000).opacity(0.0))
                    }
                })
                .on_file_drop({
                    let idr = inst_drop.clone();
                    let sdr = sub_drop.clone();
                    move |ev: &FileDropEvent| {
                        let has_rules = ev.uris.iter().chain(ev.links.iter()).any(|u| {
                            let c = u.split('?').next().unwrap_or(u).to_ascii_lowercase();
                            c.ends_with(".miocliprules") || c.ends_with(".json")
                        });
                        if has_rules {
                            tab.set(2);
                            sdr.handle_dropped_uris(&ev.uris, &ev.links);
                        } else {
                            tab.set(1);
                            idr.handle_dropped_uris(&ev.uris, &ev.links);
                        }
                    }
                })
                .child(sb)
                .child(page_body);

            let zoom_ref = element_ref();
            let zoom_ref_eff = zoom_ref;
            let zoom_ref_scroll = zoom_ref;
            let zoom_owner = Owner::current();
            let prev_zoom_scale: Stored<f32> = stored(1.0);
            effect(move || {
                let sc = crate::ui::surface::ui_scale();
                let should_apply = prev_zoom_scale
                    .try_with(|slot| {
                        let prev = *slot;
                        *slot = sc;
                        sc > 1.001 || (prev - sc).abs() > 0.001
                    })
                    .unwrap_or(sc > 1.001);
                if !should_apply {
                    return;
                }
                zoom_ref_eff.zoom_to(sc, Some(point(px(0.0), px(0.0))), false);
                zoom_ref_eff.scroll_to(point(px(0.0), px(0.0)), false);
                let zr_tick = zoom_ref_eff;
                zoom_owner.run(|| {
                    spawn(async move {
                        timer(Duration::from_millis(30)).await;
                        zr_tick.zoom_to(sc, Some(point(px(0.0), px(0.0))), false);
                        zr_tick.scroll_to(point(px(0.0), px(0.0)), false);
                    });
                });
            });

            scroll()
                .element_ref(&zoom_ref)
                .w_full()
                .h_full()
                .scrollbar(nsh_core::ScrollbarSetting::Hidden)
                .zoom_range(1.0, 2.0)
                .zoom(crate::ui::surface::ui_scale)
                .content_offset(point(px(0.0), px(0.0)))
                .zoomable(false)
                .bounces_zoom(false)
                .center_content(false)
                .on_scroll(move |ev: &nsh_core::element::ScrollEvent| {
                    if ev.offset.x.0.abs() > 0.5 || ev.offset.y.0.abs() > 0.5 {
                        zoom_ref_scroll.scroll_to(point(px(0.0), px(0.0)), false);
                    }
                })
                .child(
                    view()
                        .style_with(|s| {
                            let sc = crate::ui::surface::ui_scale();
                            s.w(relative(1.0 / sc)).h(relative(1.0 / sc))
                        })
                        .child(root_view),
                )
        }
    };

    if headless {
        return build_main_content().into_element();
    }

    let b_trim = backend.clone();
    let b_open_ch = backend;
    let init_scale =
        mioclip_runtime::settings::UiScale::factor_for_u8(snapshot.with_untracked(|s| s.ui_scale));
    let main_window_el = app_window()
        .id("main")
        .kind(WindowKind::Normal)
        .title("MioClip")
        .default_size(size(
            px((910.0 * init_scale).round()),
            px((620.0 * init_scale).round()),
        ))
        .default_position(WindowPosition::Center)
        .open(move || main_open.get())
        .attributes(move || {
            let (mat, sc) = snapshot.with(|s| {
                (
                    WindowMaterial::parse(&s.material),
                    mioclip_runtime::settings::UiScale::factor_for_u8(s.ui_scale),
                )
            });
            let mut attrs = WindowAttributes::for_kind(WindowKind::Normal);
            attrs.close_on_press = Some(false);
            attrs.min_size = Some(Some(size(px(760.0), px(500.0))));
            attrs.backdrop = Some(effective_material(mat).to_backdrop());
            let mut tb = TitleBarOptions::default();
            tb.style = TitleBarStyle::Hidden;
            tb.height = Some(px((42.0 * sc).round()));
            attrs.title_bar = Some(tb);
            attrs
        })
        .on_open_change(move |ev| {
            let _ = main_open.try_set(ev.open);
            if !ev.open {
                b_open_ch.trim_memory();
            }
        })
        .on_close_press(move |_| {
            main_open.set(false);
            b_trim.trim_memory();
        })
        .content(build_main_content);

    let hud_el = startup_hud_window(hud, move || {
        show_main();
    });

    view().child(main_window_el).child(hud_el).into_element()
}

/// Persistent macOS warning banner shown while Accessibility permission is missing.
fn accessibility_permission_banner(
    visible: Signal<bool>,
    on_open_settings: Rc<dyn Fn()>,
) -> impl IntoElement {
    when(
        move || visible.get(),
        move || {
            let on_open = Rc::clone(&on_open_settings);
            view()
                .test_id("ax-permission-banner")
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .px(px(14.0))
                .py(px(11.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(move || {
                    theme()
                        .color("warning")
                        .unwrap_or_else(|| theme().primary)
                        .opacity(0.30)
                })
                .bg(move || {
                    theme()
                        .color("warning")
                        .unwrap_or_else(|| theme().primary)
                        .opacity(0.09)
                })
                .child(
                    view()
                        .w(px(32.0))
                        .h(px(32.0))
                        .rounded(px(8.0))
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .bg(move || {
                            theme()
                                .color("warning")
                                .unwrap_or_else(|| theme().primary)
                                .opacity(0.14)
                        })
                        .child(icon(IconName::ShieldAlert, 16.0, 2.0, move || {
                            theme().color("warning").unwrap_or_else(|| theme().primary)
                        })),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(
                            text(move || t_owned("需要辅助功能权限才能划词"))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_primary),
                        )
                        .child(
                            text(move || {
                                t_owned(
                                    "授权后即可在任意应用中选中文字弹出工具条，开启后会自动生效。",
                                )
                            })
                            .text_size(px(12.0))
                            .text_color(text_muted),
                        ),
                )
                .child(
                    button()
                        .test_id("ax-permission-open-btn")
                        .accessibility_label(move || Some(t_owned("前往授权")))
                        .flex_shrink_0()
                        .h(px(30.0))
                        .px(px(12.0))
                        .rounded(px(8.0))
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .bg(move || theme().primary)
                        .hover(|s| s.opacity(0.90))
                        .active(|s| s.opacity(0.80))
                        .focus_visible(|s| s.border_1().border_color(move || theme().ring))
                        .on_press(move || on_open())
                        .child(
                            text(move || t_owned("前往授权"))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().primary_foreground),
                        )
                        .child(icon(IconName::ExternalLink, 12.5, 2.0, move || {
                            theme().primary_foreground
                        })),
                )
        },
    )
}

/// Toggle macOS Dock icon / running dot visibility when hiding to or reopening
/// from the menu bar status item. No-op off macOS or under `Prohibited` policy.
fn set_macos_dock_visible(visible: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        fn apply(mtm: objc2::MainThreadMarker, visible: bool) -> bool {
            use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

            let app = NSApplication::sharedApplication(mtm);
            let current = app.activationPolicy();
            if current == NSApplicationActivationPolicy::Prohibited {
                return false;
            }
            let target = if visible {
                NSApplicationActivationPolicy::Regular
            } else {
                NSApplicationActivationPolicy::Accessory
            };
            let ok = if current != target {
                app.setActivationPolicy(target)
            } else {
                true
            };
            if visible {
                #[allow(deprecated)]
                app.activateIgnoringOtherApps(true);
            }
            ok
        }

        if let Some(mtm) = objc2::MainThreadMarker::new() {
            return apply(mtm, visible);
        }
        dispatch2::DispatchQueue::main().exec_async(move || {
            if let Some(mtm) = objc2::MainThreadMarker::new() {
                let _ = apply(mtm, visible);
            }
        });
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = visible;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_toolbar_event_handles_empty_and_hide() {
        assert_eq!(parse_toolbar_event(""), ToolbarEvent::Empty);
        assert_eq!(parse_toolbar_event("   \n"), ToolbarEvent::Empty);
        assert_eq!(parse_toolbar_event("not json"), ToolbarEvent::Empty);
        assert_eq!(parse_toolbar_event("hide"), ToolbarEvent::Hide);
        assert_eq!(parse_toolbar_event("null"), ToolbarEvent::Hide);
        assert_eq!(parse_toolbar_event("\"hide\""), ToolbarEvent::Hide);
    }

    #[test]
    fn parse_toolbar_event_parses_show_payload_and_frame() {
        let raw = r#"{"x":320.0,"y":180.0,"place":"above","rev":7,"labels":[{"title":"Copy","icon":"copy","separator":false}]}"#;
        let ToolbarEvent::Show(state) = parse_toolbar_event(raw) else {
            panic!("expected ToolbarEvent::Show");
        };
        assert_eq!(state.x, 320.0);
        assert_eq!(state.y, 180.0);
        assert_eq!(state.rev, 7);
        assert_eq!(state.place, BarPlace::Above);
        assert_eq!(state.labels.len(), 1);
        assert_eq!(state.labels[0].title, "Copy");

        let (win_x, win_y, total_w, total_h) = selection_bar_frame(&state);
        assert!(total_w >= CONFIRM_PILL_MIN_WIDTH + BAR_PAD_X * 2.0);
        assert_eq!(
            total_h,
            crate::ui::action_bar::BAR_HEIGHT + BAR_PAD_TOP + BAR_PAD_BOTTOM
        );
        assert_eq!(win_x, (320.0 - f64::from(total_w) / 2.0).round() as f32);
        assert_eq!(win_y, (180.0 - f64::from(BAR_PAD_TOP)).round() as f32);
    }

    #[test]
    fn parse_toolbar_event_parses_result_payload() {
        let raw = r#"{"kind":"result","x":300.0,"y":120.0,"place":"above","rev":9,"text":"wén běn","ok":true,"pastable":false}"#;
        let ToolbarEvent::Result(res) = parse_toolbar_event(raw) else {
            panic!("expected ToolbarEvent::Result");
        };
        assert_eq!(res.rev, 9);
        assert_eq!(res.text, "wén běn");
        assert!(res.ok);
        assert_eq!(res.place, BarPlace::Above);
    }

    #[test]
    fn parse_toolbar_event_handles_install_snippet_and_centers_large_type() {
        let raw_snip =
            r##"{"kind":"installSnippet","snippet":"# popclip\nname: X\nurl: https://a.com"}"##;
        let ToolbarEvent::InstallSnippet(snip) = parse_toolbar_event(raw_snip) else {
            panic!("expected InstallSnippet");
        };
        assert!(snip.contains("name: X"));

        let raw_large = r#"{"kind":"result","x":100.0,"y":100.0,"place":"below","rev":11,"text":"408","ok":true,"pastable":false,"large":true,"preview":true,"workArea":[0.0,0.0,1920.0,1080.0]}"#;
        let ToolbarEvent::Result(res) = parse_toolbar_event(raw_large) else {
            panic!("expected Result");
        };
        assert!(res.large);
        assert!(res.preview);
        assert_eq!(res.work_area, Some([0.0, 0.0, 1920.0, 1080.0]));

        let (wx, wy, tw, th) = result_bubble_frame(&res);
        assert_eq!((wx + tw / 2.0).round(), 960.0);
        assert_eq!((wy + th / 2.0).round(), 540.0);

        let raw_settings = r#"{"kind":"open-settings","extensionId":"com.demo.ext"}"#;
        assert_eq!(
            parse_toolbar_event(raw_settings),
            ToolbarEvent::OpenSettings("com.demo.ext".into())
        );
    }

    #[test]
    fn clamp_bubble_origin_keeps_window_inside_work_area() {
        let wa = Some([0.0, 0.0, 1920.0, 1080.0]);
        let (ix, iy) =
            clamp_bubble_origin(400.0 - BAR_PAD_X, 300.0 - BAR_PAD_TOP, 440.0, 320.0, wa);
        assert_eq!((ix + BAR_PAD_X).round(), 400.0);
        assert_eq!((iy + BAR_PAD_TOP).round(), 300.0);

        let (ox, oy) = clamp_bubble_origin(5000.0, -500.0, 440.0, 320.0, wa);
        assert!(ox + 440.0 - BAR_PAD_X <= 1920.0);
        assert!(oy + BAR_PAD_TOP >= 0.0);
    }
}
