//! Floating selection bar overlay window lifecycle and toolbar event dispatch.

use super::*;

pub(super) type ToolbarHandlerSlot = Rc<RefCell<Option<Weak<dyn Fn(String)>>>>;

pub(super) struct OverlayEventCtx {
    pub backend: Rc<dyn AppBackend>,
    pub snapshot: Signal<AppSnapshot>,
    pub tab: Signal<usize>,
    pub open_ext_settings: Signal<Option<String>>,
    pub stats_tick: Signal<u64>,
    pub main_open: Signal<bool>,
    pub bar_open: Signal<bool>,
    pub bar_state: Signal<ActionBarState>,
    pub result_state: Signal<Option<ResultBubbleState>>,
    pub active_card_session: crate::ui::ui_engine::UiSessionHandle,
    pub active_ui_bubble_id: Stored<u64>,
    pub last_result: Signal<Option<ResultBubbleState>>,
    pub pinned_windows: Stored<Vec<DetachedBubbleEntry>>,
    pub open_path: Signal<Vec<usize>>,
    pub loading_pill_active: Signal<bool>,
    pub bar_ctrl: SelectionBarController,
    pub bar_win: Stored<Option<WindowRef>>,
    pub exiting_confirm_rev: Stored<Option<u32>>,
    pub running_action_rev: Stored<Option<u32>>,
    pub guard_gen: Stored<u64>,
    pub hwnd_sync_gen: Stored<u64>,
    pub owner: Owner,
    pub refresh_snapshot: Rc<dyn Fn()>,
    pub show_main: Rc<dyn Fn()>,
    pub stop_active_bar_guard: Rc<dyn Fn()>,
    pub close_selection_bar_immediate: Rc<dyn Fn()>,
    pub dismiss_selection_bar: Rc<dyn Fn()>,
    pub installer: InstallerController,
    pub weak_slot: ToolbarHandlerSlot,
    pub pin_result_bubble: Rc<dyn Fn(ResultBubbleState)>,
    pub open_detached_bubble: Rc<dyn Fn(ResultBubbleState, bool, bool)>,
}

pub(super) fn build_apply_toolbar_event(ctx: OverlayEventCtx) -> Rc<dyn Fn(ToolbarEvent)> {
    let OverlayEventCtx {
        backend,
        snapshot,
        tab,
        open_ext_settings,
        stats_tick,
        main_open,
        bar_open,
        bar_state,
        result_state,
        active_card_session,
        active_ui_bubble_id,
        last_result,
        pinned_windows,
        open_path,
        loading_pill_active,
        bar_ctrl,
        bar_win,
        exiting_confirm_rev,
        running_action_rev,
        guard_gen,
        hwnd_sync_gen,
        owner,
        refresh_snapshot,
        show_main,
        stop_active_bar_guard,
        close_selection_bar_immediate,
        dismiss_selection_bar,
        installer,
        weak_slot,
        pin_result_bubble,
        open_detached_bubble,
    } = ctx;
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
            #[cfg(target_os = "linux")]
            let was_open = untracked(|| bar_open.try_get()).unwrap_or(false);
            let (win_x, win_y, total_w, total_h, next_place, err_rev, replay_enter, visual_aabb) =
                match ev {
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
                        ctrl_bar.clear_initial_pill();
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
                    ToolbarEvent::Pill(pill) => {
                        ctrl_bar.clear_initial_pill();
                        let old_bid = active_ui_bubble_id.try_with(std::mem::take).unwrap_or(0);
                        if old_bid != 0 {
                            b_act.cancel_ui_stream(old_bid);
                        }
                        let _ = open_path.try_set(Vec::new());
                        let _ = result_state.try_set(None);
                        let st = ActionBarState {
                            x: pill.x,
                            y: pill.y,
                            rev: pill.rev,
                            place: pill.place,
                            labels: Vec::new(),
                            is_tools_bar: false,
                            work_area: pill.work_area,
                        };
                        let (cur_bar_size, cur_ui_scale) = snapshot.with_untracked(|s| {
                            (
                                s.bar_size,
                                mioclip_runtime::settings::UiScale::factor_for_u8(s.ui_scale),
                            )
                        });
                        let (mut win_x, win_y, mut win_w, win_h) =
                            loading_pill_window_bounds(&st, cur_bar_size, cur_ui_scale);
                        if !pill.loading && pill.text.chars().count() > 6 {
                            let min_confirm_w = (260.0 * cur_ui_scale).ceil();
                            if win_w < min_confirm_w {
                                win_w = min_confirm_w;
                                win_x = (st.x - f64::from(win_w) * 0.5).round() as f32;
                                if let Some([wl, _wt, wr, _wb]) = st.work_area {
                                    win_x = win_x.clamp(wl, (wr - win_w).max(wl));
                                }
                            }
                        }
                        let visual_aabb = [
                            win_x + BAR_PAD_X,
                            win_y + BAR_PAD_TOP,
                            win_x + win_w - BAR_PAD_X,
                            win_y + win_h - BAR_PAD_BOTTOM,
                        ];
                        bar_state.set(st);
                        bar_open.set(true);
                        if pill.loading {
                            let _ = exiting_confirm_rev.try_with(|r| *r = None);
                            let _ = running_action_rev.try_with(|r| *r = Some(pill.rev));
                            let _ = loading_pill_active.try_set(true);

                            let wd_rev = pill.rev;
                            let wd_place = pill.place;
                            let b_wd = b_act.clone();
                            let ctrl_wd = ctrl_bar.clone();
                            let close_wd = close_fn.clone();
                            owner.run(|| {
                                spawn(async move {
                                    timer(Duration::from_secs(30)).await;
                                    let still_running = running_action_rev
                                        .try_with(|r| *r == Some(wd_rev))
                                        .unwrap_or(false)
                                        && untracked(|| bar_open.try_get()).unwrap_or(false)
                                        && untracked(|| bar_state.try_get())
                                            .is_some_and(|s| s.rev == wd_rev);
                                    if still_running {
                                        let _ = running_action_rev.try_with(|r| *r = None);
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

                            let existing = bar_win.try_with(|slot| slot.clone()).flatten();
                            if let Some(wr) = existing {
                                b_show.set_overlay_visual_rect(Some(visual_aabb));
                                wr.set_bounds(WindowFrame {
                                    x: Some(px(win_x)),
                                    y: Some(px(win_y)),
                                    width: Some(px(win_w)),
                                    height: Some(px(win_h)),
                                    animated: Some(false),
                                });
                                #[cfg(target_os = "linux")]
                                if !was_open {
                                    b_show.prepare_overlay_show(win_x, win_y, win_w, win_h);
                                    wr.show();
                                }
                                b_show.position_overlay(win_x, win_y, win_w, win_h);
                                ctrl_bar.show_loading_pill(pill.text);
                                return;
                            }
                            ctrl_bar.set_initial_pill(crate::ui::action_bar::InitialPill::Loading(
                                pill.text,
                            ));
                            (
                                win_x,
                                win_y,
                                win_w,
                                win_h,
                                pill.place,
                                None,
                                false,
                                visual_aabb,
                            )
                        } else {
                            let _ = running_action_rev.try_with(|r| *r = None);
                            let _ = exiting_confirm_rev.try_with(|r| *r = Some(pill.rev));
                            let _ = loading_pill_active.try_set(false);
                            let close_done = close_fn.clone();
                            let req = ExitRequest {
                                delay_ms: Some(u64::from(pill.duration_ms.unwrap_or(1400))),
                                variant: ExitVariant::Confirm,
                                place: pill.place,
                                confirm_text: Some(pill.text),
                                on_done: Box::new(move || {
                                    close_done();
                                }),
                            };
                            let existing = bar_win.try_with(|slot| slot.clone()).flatten();
                            if let Some(wr) = existing {
                                b_show.set_overlay_visual_rect(Some(visual_aabb));
                                wr.set_bounds(WindowFrame {
                                    x: Some(px(win_x)),
                                    y: Some(px(win_y)),
                                    width: Some(px(win_w)),
                                    height: Some(px(win_h)),
                                    animated: Some(false),
                                });
                                #[cfg(target_os = "linux")]
                                if !was_open {
                                    b_show.prepare_overlay_show(win_x, win_y, win_w, win_h);
                                    wr.show();
                                }
                                b_show.position_overlay(win_x, win_y, win_w, win_h);
                                ctrl_bar.play_exit(req);
                                return;
                            }
                            ctrl_bar
                                .set_initial_pill(crate::ui::action_bar::InitialPill::Confirm(req));
                            (
                                win_x,
                                win_y,
                                win_w,
                                win_h,
                                pill.place,
                                None,
                                false,
                                visual_aabb,
                            )
                        }
                    }
                    ToolbarEvent::Show(mut next_st) => {
                        ctrl_bar.clear_initial_pill();
                        for label in &mut next_st.labels {
                            label.title = t(&label.title);
                            localize_menu_entries(&mut label.submenu);
                        }
                        let _ = exiting_confirm_rev.try_with(|r| *r = None);
                        let _ = running_action_rev.try_with(|r| *r = None);
                        let (cur_bar_size, cur_bar_max_items, cur_ui_scale) = snapshot
                            .with_untracked(|s| {
                                (
                                    if next_st.is_tools_bar {
                                        s.tools_bar_size
                                    } else {
                                        s.bar_size
                                    },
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
                        let old_bid = active_ui_bubble_id.try_with(std::mem::take).unwrap_or(0);
                        if old_bid != 0 {
                            b_act.cancel_ui_stream(old_bid);
                        }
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
                        let cur_id = active_ui_bubble_id.try_with(|v| *v).unwrap_or(0);
                        if cur_id == bubble_id && bubble_id != 0 {
                            active_card_session.apply_envelope((*env).clone());
                        }
                        if bubble_id != 0 {
                            let target_sess = pinned_windows
                                .try_with(|wins| {
                                    wins.iter()
                                        .find(|e| e.bubble_id == bubble_id)
                                        .and_then(|e| e.ui_session.clone())
                                })
                                .flatten();
                            if let Some(sess) = target_sess {
                                sess.apply_envelope(*env);
                            }
                        }
                        return;
                    }
                    ToolbarEvent::Result(res_box) => {
                        ctrl_bar.clear_initial_pill();
                        let res = *res_box;
                        let _ = exiting_confirm_rev.try_with(|r| *r = None);
                        let _ = running_action_rev.try_with(|r| *r = None);
                        let _ = open_path.try_set(Vec::new());
                        if res.ok
                            && (!res.text.trim().is_empty()
                                || res.image_svg.is_some()
                                || res.image_data_uri.is_some()
                                || res.image_file_path.is_some()
                                || res.ui_doc.is_some())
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
                        let prev_bid = active_ui_bubble_id.try_with(|v| *v).unwrap_or(0);
                        if let Some(card_doc) = &res.ui_doc {
                            if prev_bid == res.bubble_id && prev_bid != 0 {
                                active_card_session.replace_top_doc(card_doc.clone());
                            } else {
                                if prev_bid != 0 {
                                    b_act.cancel_ui_stream(prev_bid);
                                }
                                let _ = active_ui_bubble_id.try_with(|v| *v = res.bubble_id);
                                active_card_session.reset_for_window(
                                    mioclip_exec::ui::WindowId(res.bubble_id),
                                    card_doc.clone(),
                                );
                            }
                        } else {
                            if prev_bid != 0 {
                                b_act.cancel_ui_stream(prev_bid);
                            }
                            let _ = active_ui_bubble_id.try_with(|v| *v = 0);
                        }
                        let already_showing_result =
                            result_state.with_untracked(|cur| cur.is_some());
                        let is_tools_bar = bar_state.with_untracked(|st| st.is_tools_bar);
                        let (cur_bar_size, cur_ui_scale) = snapshot.with_untracked(|s| {
                            (
                                if is_tools_bar {
                                    s.tools_bar_size
                                } else {
                                    s.bar_size
                                },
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
                #[cfg(target_os = "linux")]
                if !was_open {
                    b_show.prepare_overlay_show(win_x, win_y, total_w, total_h);
                    wr.show();
                }
                b_show.position_overlay(win_x, win_y, total_w, total_h);
                if replay_enter {
                    ctrl_bar.play_enter(next_place);
                }
            } else {
                let mut bar_attrs = WindowAttributes::for_kind(WindowKind::Overlay);
                // Keep explicit title inside `bar_attrs` because `.attributes(bar_attrs)`
                // merges `WindowAttributes::for_kind(Overlay)`'s `title: Some("")` over `.title(...)`.
                bar_attrs.title = Some("MioClip Actions".to_owned());
                bar_attrs.transparent = Some(true);
                bar_attrs.shadow = Some(false);
                bar_attrs.focusable = Some(false);
                bar_attrs.activate = Some(false);
                bar_attrs.taskbar = Some(false);
                bar_attrs.resizable = Some(false);
                bar_attrs.frame = Some(WindowFrameStyle::None);
                bar_attrs.backdrop = Some(Backdrop::None);
                bar_attrs.level = Some(WindowLevel::Floating);
                // `nsh-platform-linux::window::update_header` attaches a `gtk::HeaderBar`
                // (enabling GTK CSD) whenever `!minimizable || !maximizable` and `title_bar`
                // is `None`, even when `frame = WindowFrameStyle::None`.
                #[cfg(target_os = "linux")]
                {
                    bar_attrs.minimizable = Some(true);
                    bar_attrs.maximizable = Some(true);
                }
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
                                    let ov_card_cbs = crate::ui::ui_engine::UiCallbacks {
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
                                                && let Some(ext_id) = b_ov_st.ui_extension_id(bid)
                                            {
                                                b_ov_st.dismiss();
                                                close_ov_st();
                                                dismiss_ov_st();
                                                tab.set(1);
                                                show_ov_st();
                                                open_ext_settings.set(Some(ext_id));
                                            }
                                        }),
                                        on_detach: Rc::new(move || {
                                            if let Some(mut snap) = result_state.get_untracked() {
                                                snap.ui_doc = Some(active_sess_det.top_doc_snapshot());
                                                detach_ov(snap, false, false);
                                            }
                                        }),
                                        on_pin: Rc::new(move || {
                                            if let Some(mut snap) = result_state.get_untracked() {
                                                snap.ui_doc = Some(active_sess_pin.top_doc_snapshot());
                                                pin_ov(snap);
                                            }
                                        }),
                                        on_close: Rc::new(move || {
                                            if b_ov_close.dismiss_overlay_card() {
                                                stop_ov();
                                                close_ov();
                                            }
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
                                                let rx = b_ev_v.dispatch_ui_event(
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
                                                            let cur_bid = active_ui_bubble_id
                                                                .try_with(|v| *v)
                                                                .unwrap_or(0);
                                                            if cur_bid != bid {
                                                                break;
                                                            }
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
                                        move || snapshot.with(|s| s.submenu_layout),
                                        move || {
                                            let is_tools = bar_state.with(|st| st.is_tools_bar);
                                            snapshot.with(|s| {
                                                if is_tools {
                                                    s.tools_bar_size
                                                } else {
                                                    s.bar_size
                                                }
                                            })
                                        },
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
                                                    } else if outcome == "close" {
                                                        close_async();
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
                                            let msg = crate::i18n::t("Cancelled");
                                            let close_done = close_cancel.clone();
                                            ctrl_cancel.play_exit(ExitRequest {
                                                delay_ms: None,
                                                variant: ExitVariant::Confirm,
                                                place: cur.place,
                                                confirm_text: Some(msg),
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
                                            let msg = crate::i18n::t("Copied");
                                            let close_done = close_res_copy.clone();
                                            ctrl_res_copy.play_exit(ExitRequest {
                                                delay_ms: None,
                                                variant: ExitVariant::Confirm,
                                                place: place_now,
                                                confirm_text: Some(msg),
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
                                            let msg = crate::i18n::t("Pasted");
                                            let close_done = close_res_paste.clone();
                                            ctrl_res_paste.play_exit(ExitRequest {
                                                delay_ms: None,
                                                variant: ExitVariant::Confirm,
                                                place: place_now,
                                                confirm_text: Some(msg),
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
                    struct CachedAabb {
                        rev: u32,
                        path: Vec<usize>,
                        bar_size: u8,
                        scale_bits: u32,
                        vertical_submenu: bool,
                        rect: [f32; 4],
                    }
                    let mut cached_aabb: Option<CachedAabb> = None;
                    loop {
                        timer(Duration::from_millis(100)).await;
                        if !guard_gen.try_with(|g| *g == guard_tok).unwrap_or(false)
                            || !untracked(|| bar_open.try_get()).unwrap_or(false)
                        {
                            break;
                        }
                        let raw = b_guard.poll();
                        if !raw.is_empty()
                            && let Some(h) = weak_guard.borrow().as_ref().and_then(|w| w.upgrade())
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
                            let (cur_rev, is_tools_bar) =
                                bar_state.with_untracked(|s| (s.rev, s.is_tools_bar));
                            let (cur_bar_size, cur_ui_scale, cur_vertical_submenu) = snapshot
                                .with_untracked(|s| {
                                    (
                                        if is_tools_bar {
                                            s.tools_bar_size
                                        } else {
                                            s.bar_size
                                        },
                                        mioclip_runtime::settings::UiScale::factor_for_u8(
                                            s.ui_scale,
                                        ),
                                        s.submenu_layout == 1,
                                    )
                                });
                            let scale_bits = cur_ui_scale.to_bits();
                            let aabb = if let Some(ref c) = cached_aabb
                                && c.rev == cur_rev
                                && c.bar_size == cur_bar_size
                                && c.scale_bits == scale_bits
                                && c.vertical_submenu == cur_vertical_submenu
                                && open_path.with_untracked(|p| p.as_slice() == c.path.as_slice())
                            {
                                c.rect
                            } else {
                                let st = bar_state.get_untracked();
                                let path = open_path.get_untracked();
                                let rect =
                                    overlay_visual_aabb(&compute_overlay_layout_with_submenu(
                                        &st,
                                        &path,
                                        cur_bar_size,
                                        cur_ui_scale,
                                        cur_vertical_submenu,
                                    ));
                                cached_aabb = Some(CachedAabb {
                                    rev: cur_rev,
                                    path,
                                    bar_size: cur_bar_size,
                                    scale_bits,
                                    vertical_submenu: cur_vertical_submenu,
                                    rect,
                                });
                                rect
                            };
                            if aabb_distance_dip(cx, cy, aabb) <= BAR_AWAY_DISMISS_DISTANCE_DIP {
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
                                        tracing::debug!(
                                            cx,
                                            cy,
                                            ?aabb,
                                            "guard auto-dismissing bar: cursor stayed away"
                                        );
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
    apply_toolbar_event
}
