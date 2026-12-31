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
    element::{
        desktop::{
            MenuItem, WindowRef, current_window, on_reopen, open_window, quit,
            register_global_shortcut, set_dock_menu, set_quit_mode, set_tray, title_bar, tray,
            unregister_all_global_shortcuts, unregister_global_shortcut, window as app_window,
        },
        file_dialog,
    },
    prelude::*,
};

use crate::{
    backend::{AppBackend, AppSnapshot, BarPayload, ResultPayload},
    i18n::{t, t_owned},
    ui::{
        action_bar::{
            ActionBarState, BAR_AWAY_DISMISS_DISTANCE_DIP, BAR_AWAY_DISMISS_MS, BAR_PAD_BOTTOM,
            BAR_PAD_TOP, BAR_PAD_X, BarMetrics, BarPlace, CONFIRM_PILL_MIN_WIDTH, ExitRequest,
            ExitVariant, ResultBubbleState, SelectionBarController, aabb_distance_dip,
            collapse_overflow_actions, compute_overlay_layout_scaled,
            compute_overlay_layout_with_submenu, confirm_label_for, find_menu_action,
            loading_label_for, loading_pill_window_bounds, overlay_visual_aabb,
            pinned_result_bubble, pinned_ui_session, result_bubble_size_for,
            selection_bar_overlay_with_session, work_area_max_bar_width,
        },
        diagnostic_log_modal::{DiagnosticLogController, diagnostic_log_modal},
        extensions::{ExtensionListParams, extensions_page},
        icons::{IconName, icon},
        installer::InstallerController,
        onboarding::{OnboardingParams, onboarding_view},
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

mod detached;
mod events;
mod overlay;
#[cfg(test)]
mod tests;

use detached::{DetachedBubbleCtx, DetachedBubbleEntry, build_open_detached_bubble};
pub use events::*;
use events::{apply_snapshot_env, localize_menu_entries};
use overlay::{OverlayEventCtx, ToolbarHandlerSlot, build_apply_toolbar_event};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct StartupPresentation {
    pub open_main: bool,
    pub open_onboarding: bool,
    pub show_boot_hud: bool,
    pub pending_silent_mode_after_onboarding: u8,
}

pub(super) fn resolve_startup_presentation(
    headless: bool,
    has_launch_args: bool,
    silent_start: u8,
    needs_onboarding: bool,
) -> StartupPresentation {
    let silent_mode = if !headless && !has_launch_args && silent_start <= 2 {
        silent_start
    } else {
        0
    };
    StartupPresentation {
        open_main: silent_mode == 0 && !needs_onboarding,
        open_onboarding: needs_onboarding,
        show_boot_hud: silent_mode == 1 && !needs_onboarding,
        pending_silent_mode_after_onboarding: if needs_onboarding { silent_mode } else { 0 },
    }
}

pub fn mioclip_shell(cfg: ShellConfig) -> impl IntoElement {
    crate::backend::iconify::ensure_icon_cache_pump();
    crate::backend::app_icon::ensure_app_icon_cache_pump();
    let backend = cfg.backend.clone();
    let initial_snap = backend.snapshot();
    apply_snapshot_env(&initial_snap);
    effect(move || {
        mioclip_exec::set_context_theme(dark());
    });

    let headless = cfg.headless_mode;
    let launch_args = if headless {
        Vec::new()
    } else {
        backend.take_launch_args()
    };
    let needs_onboarding =
        initial_snap.onboarding_version < mioclip_runtime::settings::CURRENT_ONBOARDING_VERSION;
    let startup = resolve_startup_presentation(
        headless,
        launch_args.iter().any(|a| !a.trim().is_empty()),
        initial_snap.silent_start,
        needs_onboarding,
    );
    let pending_silent_mode = Rc::new(std::cell::Cell::new(
        startup.pending_silent_mode_after_onboarding,
    ));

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
    let main_open = signal(startup.open_main);
    let onboarding_open = signal(startup.open_onboarding);
    if !headless && os().is_desktop() {
        effect(move || {
            let open = main_open.get() || onboarding_open.get();
            set_macos_dock_visible(open);
        });
    }
    let main_win: Stored<Option<WindowRef>> = stored(None);
    let onboarding_win: Stored<Option<WindowRef>> = stored(None);
    let prev_ui_scale: Stored<u8> = stored(snapshot.with_untracked(|s| s.ui_scale));
    let global_err = signal(None::<String>);
    let needs_ax_permission = signal(backend.needs_accessibility_permission());
    let ax_poll_running = stored(false);
    let ax_owner = Owner::current();
    let start_ax_poll: Rc<dyn Fn()> = {
        let b_ax = backend.clone();
        Rc::new(move || {
            if headless
                || (!untracked(|| main_open.try_get()).unwrap_or(false)
                    && !untracked(|| onboarding_open.try_get()).unwrap_or(false))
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
                        if !untracked(|| main_open.try_get()).unwrap_or(false)
                            && !untracked(|| onboarding_open.try_get()).unwrap_or(false)
                        {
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
            let is_open = main_open.get() || onboarding_open.get();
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
    let active_card_session = crate::ui::ui_engine::UiSessionHandle::new(
        mioclip_exec::ui::WindowId(0),
        mioclip_exec::ui::UiDoc::default(),
    );
    let active_ui_bubble_id: Stored<u64> = stored(0);
    let last_result = signal(None::<ResultBubbleState>);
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
        let (cur_bar_size, cur_ui_scale, cur_vertical_submenu) = snapshot.with(|s| {
            (
                if st.is_tools_bar {
                    s.tools_bar_size
                } else {
                    s.bar_size
                },
                mioclip_runtime::settings::UiScale::factor_for_u8(s.ui_scale),
                s.submenu_layout == 1,
            )
        });
        if !is_open
            || res.is_some()
            || exiting_confirm_rev
                .try_with(|r| r.is_some())
                .unwrap_or(false)
        {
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
            let layout = compute_overlay_layout_with_submenu(
                &st,
                &path,
                cur_bar_size,
                cur_ui_scale,
                cur_vertical_submenu,
            );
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
    let show_silent_hud: Rc<dyn Fn()> = Rc::new(move || {
        let (shortcut_enabled, hotkey, auto_on, hold_on) =
            snapshot.with_untracked(|s| (s.shortcut_enabled, s.hotkey.clone(), s.auto, s.hold));
        let sub_text = if shortcut_enabled && !hotkey.is_empty() {
            #[cfg(target_os = "macos")]
            let display_hotkey = hotkey
                .split('+')
                .map(|part| match part.trim() {
                    "Win" | "Cmd" | "Command" => "⌘",
                    "Alt" | "Opt" | "Option" => "⌥",
                    "Ctrl" | "Control" => "⌃",
                    "Shift" => "⇧",
                    other => other,
                })
                .collect::<Vec<_>>()
                .join("+");
            #[cfg(not(target_os = "macos"))]
            let display_hotkey = hotkey.clone();
            format!("{} {}", t("Select text or press"), display_hotkey)
        } else if auto_on {
            t("Select text anywhere to show actions")
        } else if hold_on {
            t("Hold in any text field to paste")
        } else {
            t("Click the tray icon to open MioClip")
        };
        hud.show(SharedString::from(sub_text));
    });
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
        if untracked(|| onboarding_open.try_get()).unwrap_or(false) {
            let _ = onboarding_win.try_with(|slot| {
                if let Some(wr) = slot {
                    wr.focus();
                }
            });
            return;
        }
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
            #[cfg(target_os = "linux")]
            let (had_open, existing) = (
                untracked(|| bar_open.try_get()).unwrap_or(false),
                bar_win.try_with(|slot| slot.clone()).flatten(),
            );
            #[cfg(not(target_os = "linux"))]
            let (had_open, existing) = {
                let existing = bar_win.try_with(|slot| slot.take()).flatten();
                (
                    existing.is_some() || untracked(|| bar_open.try_get()).unwrap_or(false),
                    existing,
                )
            };
            let had_result = untracked(|| result_state.try_get()).flatten().is_some();
            if let Some(wr) = existing {
                #[cfg(target_os = "linux")]
                {
                    let _ = open_path.try_set(Vec::new());
                    wr.hide();
                }
                #[cfg(not(target_os = "linux"))]
                wr.close();
            }
            b_clear.set_overlay_visual_rect(None);
            let old_bid = active_ui_bubble_id.try_with(std::mem::take).unwrap_or(0);
            if old_bid != 0 {
                b_clear.cancel_ui_stream(old_bid);
            }
            let _ = result_state.try_set(None);
            let _ = bar_open.try_set(false);
            // Only trim the working set after closing a heavy result card/bubble, not
            // after closing the lightweight selection action bar: keeping the bar's
            // small hot working set warm avoids 100-200ms page-fault stalls after idle
            // while Main Window / Result Card closes still reclaim heavy UI pages.
            if had_open && had_result {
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

    type ShortcutTriggerFn = Rc<dyn Fn(&dyn AppBackend)>;

    #[allow(clippy::too_many_arguments)]
    fn make_shortcut_controller(
        setting_key: &'static str,
        log_label: &'static str,
        headless: bool,
        owner: Owner,
        backend: Rc<dyn AppBackend>,
        close_bar: Rc<dyn Fn()>,
        refresh_snapshot: Rc<dyn Fn()>,
        on_trigger: ShortcutTriggerFn,
    ) -> ShortcutController {
        let registered = signal(None::<String>);
        let pending = signal(false);
        let error = signal(None::<String>);
        let paused = signal(false);
        let backend_save = backend.clone();
        let backend_reg = backend.clone();
        let backend_res = backend;
        let on_trigger_reg = on_trigger.clone();
        let on_trigger_res = on_trigger;

        ShortcutController {
            registered,
            pending,
            error,
            bind_fn: Rc::new(
                move |spec: String,
                      enable: bool,
                      save: bool,
                      on_done: Option<Box<dyn FnOnce(bool)>>| {
                    if pending.get_untracked() {
                        if let Some(cb) = on_done {
                            cb(false);
                        }
                        return;
                    }
                    error.set(None);
                    let trimmed = spec.trim().to_owned();
                    let key = trimmed.to_ascii_lowercase();
                    let persist = {
                        let b_save = backend_save.clone();
                        let close = close_bar.clone();
                        let refresh = refresh_snapshot.clone();
                        move |val: &str, en: bool| -> Result<(), String> {
                            close();
                            let err = b_save.change(setting_key, val, en);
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
                            error.set(Some(t("Shortcut unavailable or invalid")));
                            if let Some(cb) = on_done {
                                cb(false);
                            }
                            return;
                        }
                        if save && let Err(err) = persist(&trimmed, enable) {
                            error.set(Some(err));
                            if let Some(cb) = on_done {
                                cb(false);
                            }
                            return;
                        }
                        registered.set(if enable && !key.is_empty() {
                            Some(key)
                        } else {
                            None
                        });
                        if let Some(cb) = on_done {
                            cb(true);
                        }
                        return;
                    }

                    let b = backend_reg.clone();
                    let trigger_cb = on_trigger_reg.clone();
                    pending.set(true);
                    owner.run(|| {
                        spawn(async move {
                            let old = registered.get_untracked();
                            let was_paused = paused.get_untracked();
                            if enable && (was_paused || old.as_deref() != Some(key.as_str())) {
                                if trimmed.is_empty()
                                    || Shortcut::parse(&trimmed, cfg!(target_os = "macos")).is_err()
                                {
                                    tracing::warn!(
                                        shortcut = %trimmed,
                                        label = log_label,
                                        "invalid global shortcut"
                                    );
                                    let _ =
                                        error.try_set(Some(t("Shortcut unavailable or invalid")));
                                    let _ = pending.try_set(false);
                                    if let Some(cb) = on_done {
                                        cb(false);
                                    }
                                    return;
                                }
                                let key_log = key.clone();
                                let ans = owner.run(|| {
                                    register_global_shortcut(&key, move || {
                                        tracing::debug!(shortcut = %key_log, "{log_label}");
                                        trigger_cb(b.as_ref());
                                    })
                                });
                                if !ans.await {
                                    tracing::warn!(
                                        shortcut = %key,
                                        label = log_label,
                                        "failed to register global shortcut"
                                    );
                                    let _ =
                                        error.try_set(Some(t("Shortcut unavailable or invalid")));
                                    let _ = pending.try_set(false);
                                    if let Some(cb) = on_done {
                                        cb(false);
                                    }
                                    return;
                                }
                            }
                            if save && let Err(err) = persist(&trimmed, enable) {
                                tracing::warn!(
                                    shortcut = %trimmed,
                                    label = log_label,
                                    error = %err,
                                    "failed to persist global shortcut"
                                );
                                if enable && (was_paused || old.as_deref() != Some(key.as_str())) {
                                    unregister_global_shortcut(&key);
                                }
                                let _ = error.try_set(Some(err));
                                let _ = pending.try_set(false);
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
                            let _ = paused.try_set(false);
                            let _ = registered.try_set(if enable && !key.is_empty() {
                                Some(key)
                            } else {
                                None
                            });
                            let _ = pending.try_set(false);
                            if let Some(cb) = on_done {
                                cb(true);
                            }
                        });
                    });
                },
            ),
            pause_fn: Rc::new(move || {
                if !headless && let Some(prev) = registered.get_untracked() {
                    unregister_global_shortcut(&prev);
                    paused.set(true);
                }
            }),
            resume_fn: Rc::new(move || {
                if !headless && paused.get_untracked() {
                    paused.set(false);
                    if let Some(prev) = registered.get_untracked() {
                        let b = backend_res.clone();
                        let trigger_cb = on_trigger_res.clone();
                        let prev_log = prev.clone();
                        owner.run(|| {
                            spawn(async move {
                                let ok = register_global_shortcut(&prev, move || {
                                    tracing::debug!(shortcut = %prev_log, "{log_label}");
                                    trigger_cb(b.as_ref());
                                })
                                .await;
                                if !ok {
                                    tracing::warn!(
                                        shortcut = %prev,
                                        label = log_label,
                                        "failed to re-register global shortcut on resume"
                                    );
                                }
                            });
                        });
                    }
                }
            }),
        }
    }

    let shortcut_ctrl = make_shortcut_controller(
        "shortcut",
        "global hotkey pressed",
        headless,
        owner,
        backend.clone(),
        close_selection_bar_immediate.clone(),
        refresh_snapshot.clone(),
        Rc::new(move |b| {
            if !b.trigger() {
                let _ = global_err.try_set(Some(t("Shortcut inactive")));
            }
        }),
    );

    let tools_shortcut_ctrl = make_shortcut_controller(
        "toolsShortcut",
        "tools bar hotkey pressed",
        headless,
        owner,
        backend.clone(),
        close_selection_bar_immediate.clone(),
        refresh_snapshot.clone(),
        Rc::new(|b| {
            let _ = b.trigger_tools_bar();
        }),
    );

    let clipboard_shortcut_ctrl = make_shortcut_controller(
        "clipboardShortcut",
        "clipboard bar hotkey pressed",
        headless,
        owner,
        backend.clone(),
        close_selection_bar_immediate.clone(),
        refresh_snapshot.clone(),
        Rc::new(|b| {
            let _ = b.trigger_clipboard_bar();
        }),
    );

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
                MenuItem::new(t("Open MioClip")).on_select(move || show_1()),
                MenuItem::new(t("Open Extensions")).on_select(move || {
                    tab.set(1);
                    global_err.set(None);
                    show_2();
                }),
                MenuItem::new(t("Show Last Result"))
                    .disabled(!has_last_result)
                    .on_select(move || {
                        if let Some(mut res) = last_result.get_untracked() {
                            if let Some((cx, cy)) = b_recall.cursor_pos_dip() {
                                res.x = cx as f64;
                                res.y = cy as f64;
                                res.work_area = b_recall.cursor_work_area_dip().or(res.work_area);
                            }
                            res.place = BarPlace::Below;
                            if let Some(cb) = recall_slot_tray.borrow().as_ref() {
                                cb(res);
                            }
                        }
                    }),
                MenuItem::separator(),
                MenuItem::new(t("Selection"))
                    .checked(auto)
                    .on_select(move || ch_a("auto", "", !auto)),
                MenuItem::new(t("Long press"))
                    .checked(hold)
                    .on_select(move || ch_h("hold", "", !hold)),
                MenuItem::separator(),
                MenuItem::new(t("Quit")).on_select(move || {
                    let _ = pinned_windows.try_with(|wins| {
                        for entry in wins.drain(..) {
                            entry.win.close();
                        }
                    });
                    close_q();
                    b_q.dismiss();
                    crate::backend::stats::flush_pending();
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
                MenuItem::new(t("Open MioClip")).on_select(move || show_d1()),
                MenuItem::new(t("Open Extensions")).on_select(move || {
                    tab.set(1);
                    global_err.set(None);
                    show_d2();
                }),
                MenuItem::new(t("Show Last Result"))
                    .disabled(!has_last_result)
                    .on_select(move || {
                        if let Some(mut res) = last_result.get_untracked() {
                            if let Some((cx, cy)) = b_dock_recall.cursor_pos_dip() {
                                res.x = cx as f64;
                                res.y = cy as f64;
                                res.work_area =
                                    b_dock_recall.cursor_work_area_dip().or(res.work_area);
                            }
                            res.place = BarPlace::Below;
                            if let Some(cb) = recall_slot_dock.borrow().as_ref() {
                                cb(res);
                            }
                        }
                    }),
                MenuItem::separator(),
                MenuItem::new(t("Selection"))
                    .checked(auto)
                    .on_select(move || ch_da("auto", "", !auto)),
                MenuItem::new(t("Long press"))
                    .checked(hold)
                    .on_select(move || ch_dh("hold", "", !hold)),
            ]);
        });

        let (
            shortcut_enabled,
            hotkey,
            tools_shortcut_enabled,
            tools_hk,
            clipboard_shortcut_enabled,
            cb_hk,
            auto_on,
            hold_on,
        ) = snapshot.with_untracked(|s| {
            (
                s.shortcut_enabled,
                s.hotkey.clone(),
                s.tools_shortcut_enabled,
                s.tools_hotkey.clone(),
                s.clipboard_shortcut_enabled,
                s.clipboard_hotkey.clone(),
                s.auto,
                s.hold,
            )
        });
        if shortcut_enabled && !hotkey.trim().is_empty() {
            shortcut_ctrl.bind(hotkey.clone(), true, false);
        }
        if tools_shortcut_enabled && !tools_hk.trim().is_empty() {
            tools_shortcut_ctrl.bind(tools_hk.clone(), true, false);
        }
        if clipboard_shortcut_enabled && !cb_hk.trim().is_empty() {
            clipboard_shortcut_ctrl.bind(cb_hk.clone(), true, false);
        }
        let show_silent_hud_boot = Rc::clone(&show_silent_hud);
        let _ = (shortcut_enabled, hotkey, auto_on, hold_on);
        if startup.show_boot_hud {
            show_silent_hud_boot();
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

        let open_detached_bubble = build_open_detached_bubble(DetachedBubbleCtx {
            backend: backend.clone(),
            snapshot,
            tab,
            open_ext_settings,
            pinned_seq,
            pinned_windows,
            active_ui_bubble_id,
            owner,
            schedule_idle_trim: schedule_idle_trim.clone(),
            show_main: Rc::clone(&show_main),
            close_selection_bar_immediate: close_selection_bar_immediate.clone(),
        });

        // Bridge `mioclip.dialog.*` calls from JS worker threads to NSH's main-thread file_dialog().
        let (dlg_tx, dlg_rx) = async_channel::bounded::<(
            mioclip_exec::dialog::FileDialogRequest,
            mioclip_exec::dialog::FileDialogDone,
        )>(4);
        mioclip_exec::dialog::set_file_dialog_handler(Arc::new(move |req, done| {
            if let Err(err) = dlg_tx.try_send((req, done)) {
                let (_, cb) = err.into_inner();
                cb(mioclip_exec::dialog::FileDialogResponse::err(
                    "File dialog queue is busy or closed",
                ));
            }
        }));
        cleanup(|| {
            mioclip_exec::dialog::clear_file_dialog_handler();
        });
        spawn(async move {
            use mioclip_exec::dialog::{FileDialogKind, FileDialogResponse};
            while let Ok((req, done)) = dlg_rx.recv().await {
                // Temporarily lower floating detached windows and pause `close_on_blur`
                // so the OS dialog stays in front and never dismisses the caller panel.
                let shielded_ids: Vec<u64> = pinned_windows
                    .try_with(|wins| {
                        let mut ids = Vec::with_capacity(wins.len());
                        for e in wins.iter() {
                            let mut attrs = WindowAttributes::default();
                            attrs.level = Some(WindowLevel::Normal);
                            attrs.close_on_blur = Some(false);
                            e.win.set(attrs);
                            ids.push(e.pin_id);
                        }
                        ids
                    })
                    .unwrap_or_default();

                let dlg = build_nsh_file_dialog(&req);
                let resp = match (req.kind, req.multiple) {
                    (FileDialogKind::OpenFile, false) => match dlg.open_file().await {
                        Ok(Some(p)) => {
                            FileDialogResponse::ok(vec![p.to_string_lossy().into_owned()])
                        }
                        Ok(None) => FileDialogResponse::ok(Vec::new()),
                        Err(e) => FileDialogResponse::err(e),
                    },
                    (FileDialogKind::OpenFile, true) => match dlg.open_files().await {
                        Ok(paths) => FileDialogResponse::ok(
                            paths
                                .into_iter()
                                .map(|p| p.to_string_lossy().into_owned())
                                .collect(),
                        ),
                        Err(e) => FileDialogResponse::err(e),
                    },
                    (FileDialogKind::OpenFolder, false) => match dlg.open_folder().await {
                        Ok(Some(p)) => {
                            FileDialogResponse::ok(vec![p.to_string_lossy().into_owned()])
                        }
                        Ok(None) => FileDialogResponse::ok(Vec::new()),
                        Err(e) => FileDialogResponse::err(e),
                    },
                    (FileDialogKind::OpenFolder, true) => match dlg.open_folders().await {
                        Ok(paths) => FileDialogResponse::ok(
                            paths
                                .into_iter()
                                .map(|p| p.to_string_lossy().into_owned())
                                .collect(),
                        ),
                        Err(e) => FileDialogResponse::err(e),
                    },
                    (FileDialogKind::SaveFile, _) => match dlg.save_file().await {
                        Ok(Some(p)) => {
                            FileDialogResponse::ok(vec![p.to_string_lossy().into_owned()])
                        }
                        Ok(None) => FileDialogResponse::ok(Vec::new()),
                        Err(e) => FileDialogResponse::err(e),
                    },
                };

                if !shielded_ids.is_empty() {
                    let _ = pinned_windows.try_with(|wins| {
                        for e in wins.iter() {
                            if !shielded_ids.contains(&e.pin_id) {
                                continue;
                            }
                            let top = e.always_on_top.get_untracked();
                            let mut attrs = WindowAttributes::default();
                            attrs.level = Some(if top || e.auto_dismiss {
                                WindowLevel::Floating
                            } else {
                                WindowLevel::Normal
                            });
                            attrs.close_on_blur = Some(e.auto_dismiss && !top);
                            e.win.set(attrs);
                        }
                    });
                }

                done(resp);
            }
        });
        let pin_result_bubble: Rc<dyn Fn(ResultBubbleState)> = {
            let open_det = Rc::clone(&open_detached_bubble);
            Rc::new(move |res: ResultBubbleState| open_det(res, true, false))
        };

        // Selection bar native event pump + dynamic overlay window lifecycle
        let weak_slot: ToolbarHandlerSlot = Rc::new(RefCell::new(None));
        let apply_toolbar_event = build_apply_toolbar_event(OverlayEventCtx {
            backend: backend.clone(),
            snapshot,
            tab,
            open_ext_settings,
            stats_tick,
            main_open,
            bar_open,
            bar_state,
            result_state,
            active_card_session: active_card_session.clone(),
            active_ui_bubble_id,
            last_result,
            pinned_windows,
            open_path,
            loading_pill_active,
            bar_ctrl: bar_ctrl.clone(),
            bar_win,
            exiting_confirm_rev,
            running_action_rev,
            guard_gen,
            hwnd_sync_gen,
            owner,
            refresh_snapshot: refresh_snapshot.clone(),
            show_main: Rc::clone(&show_main),
            stop_active_bar_guard: stop_active_bar_guard.clone(),
            close_selection_bar_immediate: close_selection_bar_immediate.clone(),
            dismiss_selection_bar: dismiss_selection_bar.clone(),
            installer: installer.clone(),
            weak_slot: Rc::clone(&weak_slot),
            pin_result_bubble: Rc::clone(&pin_result_bubble),
            open_detached_bubble: Rc::clone(&open_detached_bubble),
        });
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
        let b_notify_dispatch = backend.clone();
        let owner_notify = owner;
        let dispatch_host_notifies = move |b: &Rc<dyn AppBackend>| {
            while let Some((ext_id, payload)) = b.take_next_host_notify() {
                let targets: Vec<(u64, crate::ui::ui_engine::UiSessionHandle, Signal<bool>)> =
                    pinned_windows
                        .try_with(|wins| {
                            wins.iter()
                                .filter(|e| e.extension_id.as_deref() == Some(ext_id.as_str()))
                                .filter_map(|e| {
                                    e.ui_session
                                        .clone()
                                        .map(|sess| (e.bubble_id, sess, e.always_on_top))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                for (bid, sess, top_sig) in targets {
                    let vid = sess.top_view_id();
                    let view_gen = sess.view_generation(vid);
                    let ev = mioclip_exec::ui::UiEventPayload {
                        event: "hostNotify".to_owned(),
                        component: "host".to_owned(),
                        id: "host".to_owned(),
                        action: Some("hostNotify".to_owned()),
                        payload: Some(payload.clone()),
                        value: None,
                        values: sess.form_values_snapshot(vid),
                        state: sess.view_state_snapshot(vid),
                        text: String::new(),
                        window_pinned: untracked(|| top_sig.try_get()).unwrap_or(false),
                    };
                    let rx = b_notify_dispatch.dispatch_ui_event(
                        bid,
                        vid,
                        view_gen,
                        Some("host:notify".to_owned()),
                        ev,
                    );
                    let s_rx = sess.clone();
                    owner_notify.run(|| {
                        spawn(async move {
                            while let Ok(msg) = rx.recv().await {
                                match msg {
                                    crate::backend::UiStreamEvent::Envelope(env) => {
                                        s_rx.apply_envelope(*env);
                                    }
                                    crate::backend::UiStreamEvent::Error(_) => {}
                                    crate::backend::UiStreamEvent::Done => break,
                                }
                            }
                        });
                    });
                }
            }
        };
        let b_notify_loop = backend.clone();
        spawn(async move {
            let initial = b_pump.poll();
            if !initial.is_empty() {
                handle_pump(initial);
            }
            while let Some(env) = b_pump.take_next_ui_envelope() {
                apply_env_pump(ToolbarEvent::UiEnvelope(Box::new(env)));
            }
            dispatch_host_notifies(&b_notify_loop);
            while let Ok(raw) = b_pump.wait_event().await {
                if !raw.is_empty() {
                    handle_pump(raw);
                }
                while let Some(env) = b_pump.take_next_ui_envelope() {
                    apply_env_pump(ToolbarEvent::UiEnvelope(Box::new(env)));
                }
                dispatch_host_notifies(&b_notify_loop);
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
    let trigger_extension_command: Rc<dyn Fn(String, String, String)> = {
        let b_st = backend.clone();
        let trim_st = schedule_idle_trim.clone();
        Rc::new(move |ext_id: String, cmd_id: String, mode: String| {
            if mode != "silent" {
                let existing = pinned_windows
                    .try_with(|wins| {
                        if let Some(pos) = wins.iter().position(|e| {
                            e.extension_id.as_deref() == Some(ext_id.as_str())
                                && e.command_id.as_deref() == Some(cmd_id.as_str())
                        }) {
                            let entry = wins.remove(pos);
                            Some((entry.win, wins.is_empty()))
                        } else {
                            None
                        }
                    })
                    .flatten();
                if let Some((wr, became_empty)) = existing {
                    wr.close();
                    if became_empty {
                        trim_st();
                    }
                    return;
                }
            }
            let hwnd = b_st.foreground_hwnd();
            let _ = b_st.run_extension_command(&ext_id, &cmd_id, hwnd);
        })
    };
    if !headless {
        let reg_ext_hotkeys: Stored<std::collections::HashMap<String, String>> =
            stored(std::collections::HashMap::new());
        let trigger_hk_src = trigger_extension_command.clone();
        effect(move || {
            let (raw_hotkeys, extensions) =
                snapshot.with(|s| (s.command_hotkeys.clone(), s.extensions.clone()));
            let mut desired: std::collections::HashMap<String, (String, String, String, String)> =
                std::collections::HashMap::new();
            for (raw_key, spec) in raw_hotkeys {
                let trimmed = spec.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Some((ext_id, cmd_id)) =
                    mioclip_runtime::settings::parse_command_hotkey_key(&raw_key)
                else {
                    continue;
                };
                let Some(ext) = extensions.iter().find(|e| e.enabled && e.id == ext_id) else {
                    continue;
                };
                let Some(cmd) = ext.commands.iter().find(|c| c.id == cmd_id && c.enabled) else {
                    continue;
                };
                let canon_key = mioclip_runtime::settings::command_hotkey_key(ext_id, cmd_id);
                desired.insert(
                    canon_key,
                    (
                        ext_id.to_owned(),
                        cmd_id.to_owned(),
                        cmd.mode.clone(),
                        trimmed.to_owned(),
                    ),
                );
            }
            let (to_unreg, to_reg) = reg_ext_hotkeys
                .try_with(|cur| {
                    let mut rem = Vec::new();
                    let mut add = Vec::new();
                    for (k, spec) in cur.iter() {
                        if desired.get(k).map(|d| d.3.as_str()) != Some(spec.as_str()) {
                            rem.push((k.clone(), spec.clone()));
                        }
                    }
                    for (k, (ext_id, cmd_id, mode, spec)) in desired.iter() {
                        if cur.get(k).map(String::as_str) != Some(spec.as_str()) {
                            add.push((
                                k.clone(),
                                ext_id.clone(),
                                cmd_id.clone(),
                                mode.clone(),
                                spec.clone(),
                            ));
                        }
                    }
                    (rem, add)
                })
                .unwrap_or_default();
            for (k, spec) in to_unreg {
                unregister_global_shortcut(&spec.to_ascii_lowercase());
                let _ = reg_ext_hotkeys.try_with(|cur| {
                    cur.remove(&k);
                });
            }
            for (k, ext_id, cmd_id, mode, spec) in to_reg {
                let key = spec.to_ascii_lowercase();
                if Shortcut::parse(&spec, cfg!(target_os = "macos")).is_err() {
                    continue;
                }
                let trigger_cb = trigger_hk_src.clone();
                let ext_press = ext_id.clone();
                let cmd_press = cmd_id.clone();
                let mode_press = mode.clone();
                let k_ok = k.clone();
                let spec_ok = spec.clone();
                let owner_hk = owner;
                owner_hk.run(|| {
                    spawn(async move {
                        let ok = register_global_shortcut(&key, move || {
                            trigger_cb(ext_press.clone(), cmd_press.clone(), mode_press.clone());
                        })
                        .await;
                        if ok {
                            let _ = reg_ext_hotkeys.try_with(|cur| {
                                cur.insert(k_ok, spec_ok);
                            });
                        } else {
                            tracing::warn!(command = %k_ok, shortcut = %spec_ok, "failed to register extension command hotkey");
                        }
                    });
                });
            }
        });
    }
    let build_main_content = {
        let backend_c = backend.clone();
        let on_change_c = on_change.clone();
        let refresh_c = refresh_snapshot.clone();
        let apply_hk_c = shortcut_ctrl.clone();
        let apply_tools_hk_c = tools_shortcut_ctrl.clone();
        let apply_cb_hk_c = clipboard_shortcut_ctrl.clone();
        let inst_c = installer.clone();
        let sub_c = sub_ctrl.clone();
        let ext_upd_c = ext_update_count.clone();
        let run_command_c = trigger_extension_command.clone();
        let on_open_ax_c = Rc::clone(&on_open_ax_settings);
        let pending_mode_main = Rc::clone(&pending_silent_mode);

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
                                    on_open_ax_c.clone(),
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
                                    let run_command_ext = run_command_c.clone();
                                    move || {
                                        extensions_page(ExtensionListParams {
                                            backend: bc.clone(),
                                            installer: ic.clone(),
                                            on_change: chc.clone(),
                                            on_refresh_snapshot: rfc.clone(),
                                            get_extensions: move || {
                                                snapshot.with(|s| s.extensions.clone())
                                            },
                                            get_tools_items: Rc::new(move || {
                                                snapshot.with(|s| s.tools_items.clone())
                                            }),
                                            get_store_sources: Rc::new(move || {
                                                snapshot.with(|s| s.store_sources.clone())
                                            }),
                                            open_settings_id: open_ext_settings,
                                            ext_update_count: ext_upd_ext.clone(),
                                            on_run_command: run_command_ext.clone(),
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
                                            get_tools_rules: move || {
                                                snapshot.with(|s| s.tools_rules.clone())
                                            },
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
                                    let thkc = apply_tools_hk_c.clone();
                                    let cbhkc = apply_cb_hk_c.clone();
                                    let hu_prefs = has_update.clone();
                                    let pending_mode_prefs = Rc::clone(&pending_mode_main);
                                    move || {
                                        let b_replay = bc.clone();
                                        let pending_mode_replay = Rc::clone(&pending_mode_prefs);
                                        let on_replay_onboarding: Rc<dyn Fn()> =
                                            Rc::new(move || {
                                                pending_mode_replay.set(0);
                                                b_replay.reset_tutorial_session();
                                                b_replay.set_tutorial_stage(
                                                    crate::backend::TutorialStage::Welcome,
                                                );
                                                onboarding_open.set(true);
                                            });
                                        preferences_page(PreferencesParams {
                                            backend: bc.clone(),
                                            on_refresh_snapshot: rfc.clone(),
                                            get_snapshot: move || snapshot.get(),
                                            on_change: chc.clone(),
                                            shortcut: hkc.clone(),
                                            tools_shortcut: thkc.clone(),
                                            clipboard_shortcut: cbhkc.clone(),
                                            allow_login_item: !headless,
                                            active_tab: prefs_tab,
                                            updater,
                                            has_update: hu_prefs.clone(),
                                            diag_log,
                                            on_replay_onboarding,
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

    let include_perm_step =
        cfg!(target_os = "macos") && untracked(|| needs_ax_permission.try_get()).unwrap_or(false);
    let b_onb_finish = backend.clone();
    let rf_onb_finish = refresh_snapshot.clone();
    let show_main_onb = Rc::clone(&show_main);
    let pending_mode_finish = Rc::clone(&pending_silent_mode);
    let show_silent_hud_finish = Rc::clone(&show_silent_hud);
    let finish_onboarding: Rc<dyn Fn()> = Rc::new(move || {
        b_onb_finish.set_tutorial_stage(crate::backend::TutorialStage::Off);
        b_onb_finish.change(
            "onboardingVersion",
            &mioclip_runtime::settings::CURRENT_ONBOARDING_VERSION.to_string(),
            true,
        );
        rf_onb_finish();
        onboarding_open.set(false);
        let post_silent_mode = pending_mode_finish.replace(0);
        if post_silent_mode == 1 {
            show_silent_hud_finish();
        } else if post_silent_mode == 0 && !headless {
            show_main_onb();
        }
    });
    let onb_params = OnboardingParams {
        backend: backend.clone(),
        open: onboarding_open,
        include_permission: include_perm_step,
        headless,
        needs_ax_permission,
        on_open_ax_settings: Rc::clone(&on_open_ax_settings),
        on_complete: Rc::clone(&finish_onboarding),
        on_skip: Rc::clone(&finish_onboarding),
    };

    if headless {
        return view()
            .relative()
            .w_full()
            .h_full()
            .child(when(
                move || !onboarding_open.get(),
                move || build_main_content().into_element(),
            ))
            .child(when(move || onboarding_open.get(), {
                let p = onb_params.clone();
                move || onboarding_view(p.clone()).into_element()
            }))
            .into_element();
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

    let finish_onb_close = Rc::clone(&finish_onboarding);
    let onboarding_window_el = app_window()
        .id("onboarding")
        .kind(WindowKind::Normal)
        .title("MioClip")
        .default_size(size(px(620.0), px(548.0)))
        .default_position(WindowPosition::Center)
        .open(move || onboarding_open.get())
        .attributes(move || {
            let mat = snapshot.with(|s| WindowMaterial::parse(&s.material));
            let mut attrs = WindowAttributes::for_kind(WindowKind::Normal);
            attrs.close_on_press = Some(false);
            attrs.resizable = Some(false);
            attrs.minimizable = Some(false);
            attrs.backdrop = Some(effective_material(mat).to_backdrop());
            let mut tb = TitleBarOptions::default();
            tb.style = TitleBarStyle::Hidden;
            tb.height = Some(px(38.0));
            attrs.title_bar = Some(tb);
            attrs
        })
        .on_close_press(move |_| {
            finish_onb_close();
        })
        .content(move || {
            let wr = current_window();
            let _ = onboarding_win.try_with(|slot| *slot = Some(wr));
            cleanup(move || {
                let _ = onboarding_win.try_with(|slot| *slot = None);
            });
            let p = onb_params.clone();
            view().w_full().h_full().child(when(
                move || onboarding_open.get(),
                move || onboarding_view(p.clone()).into_element(),
            ))
        });

    let hud_el = startup_hud_window(hud, move || {
        show_main();
    });

    view()
        .child(main_window_el)
        .child(onboarding_window_el)
        .child(hud_el)
        .into_element()
}

pub(crate) fn build_nsh_file_dialog(
    req: &mioclip_exec::dialog::FileDialogRequest,
) -> nsh_core::file_dialog::FileDialog {
    let mut dlg = file_dialog();
    if let Some(title) = req.title.as_deref() {
        dlg = dlg.title(title);
    }
    if let Some(label) = req.button_label.as_deref() {
        dlg = dlg.button_label(label);
    }
    if let Some(dir) = req.directory.as_deref() {
        dlg = dlg.directory(dir);
    }
    if req.kind == mioclip_exec::dialog::FileDialogKind::SaveFile
        && let Some(name) = req.file_name.as_deref()
    {
        dlg = dlg.file_name(name);
    }
    if req.kind != mioclip_exec::dialog::FileDialogKind::OpenFolder {
        for f in &req.filters {
            dlg = dlg.filter(nsh_core::file_dialog::FileFilter::new(
                f.name.clone(),
                f.extensions.clone(),
            ));
        }
    }
    dlg
}
