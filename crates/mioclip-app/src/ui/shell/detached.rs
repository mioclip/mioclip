//! Independent movable/pinned result bubble window management.

use super::*;

pub(super) const MAX_DETACHED_WINDOWS: usize = 8;

pub(super) struct DetachedBubbleEntry {
    pub pin_id: u64,
    pub bubble_id: u64,
    pub win: WindowRef,
    pub state_sig: Signal<ResultBubbleState>,
    pub card_session: Option<crate::ui::ui_engine::CardSessionHandle>,
    pub always_on_top: Signal<bool>,
    pub auto_dismiss: bool,
}

pub(super) struct DetachedBubbleCtx {
    pub backend: Rc<dyn AppBackend>,
    pub snapshot: Signal<AppSnapshot>,
    pub tab: Signal<usize>,
    pub open_ext_settings: Signal<Option<String>>,
    pub pinned_seq: Stored<u64>,
    pub pinned_windows: Stored<Vec<DetachedBubbleEntry>>,
    pub active_card_bubble_id: Stored<u64>,
    pub owner: Owner,
    pub schedule_idle_trim: Rc<dyn Fn()>,
    pub show_main: Rc<dyn Fn()>,
    pub close_selection_bar_immediate: Rc<dyn Fn()>,
}

pub(super) fn build_open_detached_bubble(
    ctx: DetachedBubbleCtx,
) -> Rc<dyn Fn(ResultBubbleState, bool, bool)> {
    let DetachedBubbleCtx {
        backend,
        snapshot,
        tab,
        open_ext_settings,
        pinned_seq,
        pinned_windows,
        active_card_bubble_id,
        owner,
        schedule_idle_trim,
        show_main,
        close_selection_bar_immediate,
    } = ctx;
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
                                if wins[i].auto_dismiss && !wins[i].always_on_top.get_untracked() {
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
                        let min_w = (res.window.min_width.unwrap_or(300) as f32 * cur_ui_scale)
                            .round()
                            + BAR_PAD_X * 2.0;
                        let min_h = (res.window.min_height.unwrap_or(200) as f32 * cur_ui_scale)
                            .round()
                            + BAR_PAD_TOP
                            + BAR_PAD_BOTTOM;
                        if let Some(sw) = saved.w {
                            tw = sw.max(min_w).clamp(min_w, 1280.0);
                        }
                        if let Some(sh) = saved.h {
                            th = sh.max(min_h).clamp(min_h, 1080.0);
                        }
                    }
                    #[cfg(windows)]
                    let target_work_area = crate::backend::screens::ScreenLayout::current()
                        .work_area_for_logical_point((saved.x, saved.y))
                        .or(res.work_area);
                    #[cfg(target_os = "macos")]
                    let target_work_area = mioclip_core::win::monitor_work_area(
                        (saved.x.round() as i32, saved.y.round() as i32),
                        1.0,
                    )
                    .or(res.work_area);
                    #[cfg(not(any(windows, target_os = "macos")))]
                    let target_work_area = res.work_area;
                    (wx, wy) = clamp_bubble_origin(
                        (saved.x - BAR_PAD_X).round(),
                        (saved.y - BAR_PAD_TOP).round(),
                        tw,
                        th,
                        target_work_area,
                    );
                }
                let (cw, ch) = result_bubble_size_for(&res, true);

                // Detach ownership before closing the transient selection bar so
                // `close_selection_bar_immediate` does not cancel the stream being detached.
                if bubble_id_for_entry != 0 {
                    let _ = active_card_bubble_id.try_with(|v| {
                        if *v == bubble_id_for_entry {
                            *v = 0;
                        }
                    });
                }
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
                #[cfg(target_os = "macos")]
                {
                    pin_attrs.workspaces = Some(nsh_core::desktop::Workspaces::All);
                }
                if is_resizable {
                    let min_w = (res.window.min_width.unwrap_or(300) as f32 * cur_ui_scale).round()
                        + BAR_PAD_X * 2.0;
                    let min_h = (res.window.min_height.unwrap_or(200) as f32 * cur_ui_scale)
                        .round()
                        + BAR_PAD_TOP
                        + BAR_PAD_BOTTOM;
                    pin_attrs.min_size = Some(Some(size(px(min_w), px(min_h))));
                }

                let state_sig_entry = owner_pin.run(|| signal(res.clone()));
                let card_session_entry = res.card.clone().map(|card_init| {
                    owner_pin.run(|| {
                        crate::ui::ui_engine::CardSessionHandle::new(
                            mioclip_exec::ui::WindowId(bubble_id_for_entry),
                            card_init,
                        )
                    })
                });
                let card_session_for_content = card_session_entry.clone();
                let has_card_for_top = card_session_for_content.is_some();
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
                                            attrs.close_on_escape =
                                                Some(!next && !has_card_for_top);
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
                                    let card_cbs = crate::ui::ui_engine::CardCallbacks {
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
                                } else if is_resizable {
                                    let zoom_ref = element_ref();
                                    let zoom_ref_scroll = zoom_ref;
                                    scroll()
                                        .element_ref(&zoom_ref)
                                        .w_full()
                                        .h_full()
                                        .scrollbar(nsh_core::ScrollbarSetting::Hidden)
                                        .zoom_range(1.0, 2.0)
                                        .zoom(cur_ui_scale)
                                        .content_offset(point(px(0.0), px(0.0)))
                                        .zoomable(false)
                                        .bounces_zoom(false)
                                        .center_content(false)
                                        .on_scroll(move |ev: &nsh_core::element::ScrollEvent| {
                                            if ev.offset.x.0.abs() > 0.5
                                                || ev.offset.y.0.abs() > 0.5
                                            {
                                                zoom_ref_scroll
                                                    .scroll_to(point(px(0.0), px(0.0)), false);
                                            }
                                        })
                                        .child(
                                            view()
                                                .w(relative(1.0 / cur_ui_scale))
                                                .h(relative(1.0 / cur_ui_scale))
                                                .child(inner_el),
                                        )
                                        .into_element()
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
    open_detached_bubble
}
