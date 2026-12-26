//! Floating action bar buttons, spinner, loading/confirm pills, and preview toolbar.

use super::*;

pub fn loading_pill(
    label: impl IntoReactive<SharedString>,
    on_cancel: impl Fn() + 'static,
    anim: Option<&Motion>,
) -> View {
    let cancel_tip: SharedString = if english() { "Cancel" } else { "取消" }.into();
    let mut v = view()
        .test_id("loading-pill")
        .h(px(35.0))
        .pl(px(12.0))
        .pr(px(8.0))
        .rounded_full()
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.97),
            rgb(0x242426).opacity(0.96),
        ))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.08),
            rgb(0xFFFFFF).opacity(0.14),
        ))
        .shadow_xl()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(7.0))
        .child(action_spinner())
        .child(
            text(label)
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(-0.13))
                .text_color(text_primary)
                .max_w(px(140.0))
                .truncate(),
        )
        .child(
            button()
                .test_id("loading-pill-cancel")
                .accessibility_label(cancel_tip.clone())
                .tooltip(button_tooltip_with_delay(cancel_tip, 350.0))
                .w(px(20.0))
                .h(px(20.0))
                .flex_shrink_0()
                .rounded_full()
                .items_center()
                .justify_center()
                .hover(|s| {
                    s.bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.08),
                        rgb(0xFFFFFF).opacity(0.14),
                    ))
                })
                .on_press(on_cancel)
                .child(icon(IconName::X, 10.0, 2.2, || theme().muted_foreground)),
        );
    if let Some(m) = anim {
        v = v.bind_motion(m);
    }
    v
}

pub fn confirmation_pill(label: impl IntoReactive<SharedString>, anim: Option<&Motion>) -> View {
    let mut v = view()
        .h(px(35.0))
        .px(px(12.0))
        .rounded_full()
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.97),
            rgb(0x242426).opacity(0.96),
        ))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.08),
            rgb(0xFFFFFF).opacity(0.14),
        ))
        .shadow_xl()
        .flex_row()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            view()
                .w(px(18.0))
                .h(px(18.0))
                .rounded_full()
                .bg(AdaptiveColor::rgb(0x34C759, 0x30D158))
                .items_center()
                .justify_center()
                .child(icon(IconName::Check, 11.5, 3.0, rgb(0xFFFFFF))),
        )
        .child(
            text(label)
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(-0.13))
                .text_color(text_primary),
        );
    if let Some(m) = anim {
        v = v.bind_motion(m);
    }
    v
}

pub(super) const RESULT_MAX_DISPLAY_CHARS: usize = 800;
pub(super) const RESULT_MAX_DISPLAY_LINES: usize = 16;
pub(super) const PREVIEW_MAX_DISPLAY_CHARS: usize = 2400;
pub(super) const PREVIEW_MAX_DISPLAY_LINES: usize = 18;

pub fn action_spinner() -> CanvasView {
    let angle: AnimatedValue = animated_value(0.0);
    let alive = stored(true);
    let owner = Owner::current();

    if !reduce_motion() {
        owner.run(|| {
            spawn(async move {
                while alive.try_with(|v| *v).unwrap_or(false) {
                    angle.set(0.0);
                    if !angle
                        .timing(std::f32::consts::TAU, 750.0, Easing::Linear)
                        .await
                    {
                        break;
                    }
                }
            });
        });
    }
    cleanup(move || {
        let _ = alive.try_with(|v| *v = false);
    });

    canvas(move || {
        let head = color(theme().primary);
        let track = head.opacity(0.22);
        Painter::new()
            .line_width(2.0)
            .line_cap(LineCap::Round)
            .stroke_color(track)
            .begin_path()
            .arc(8.0, 8.0, 5.8, Radians(0.0), Radians(std::f32::consts::TAU))
            .stroke()
            .stroke_color(head)
            .translate(8.0, 8.0)
            .rotate(&angle)
            .begin_path()
            .arc(
                0.0,
                0.0,
                5.8,
                Radians(-std::f32::consts::FRAC_PI_2),
                Radians(-std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * 0.32),
            )
            .stroke()
    })
    .size(px(16.0))
}

pub type PendingActionState = (Signal<Option<usize>>, Signal<Option<usize>>);

#[allow(clippy::too_many_arguments)]
pub fn action_button(
    index: usize,
    action: ActionOffer,
    metrics: BarMetrics,
    pending_state: Option<PendingActionState>,
    tooltip_delay_ms: Option<f64>,
    is_open: impl Fn() -> bool + 'static,
    show_confirm: impl Fn() -> bool + 'static,
    on_hover_enter: Option<Rc<dyn Fn()>>,
    on_hover_leave: Option<Rc<dyn Fn()>>,
    on_context_menu: Option<Rc<dyn Fn()>>,
    on_press: impl Fn() + 'static,
) -> View {
    let press_motion = motion();
    let confirmed = signal(false);
    let pressing = stored(false);
    let confirm_token = stored(0_u64);
    let deferred_wait = action.deferred_wait;
    let has_submenu = action.has_submenu;
    let primary_action = action.primary_action;
    let is_pure_submenu = has_submenu && !primary_action;
    let w = action_width_for(&action, metrics);
    let has_sep = action.separator;
    let inline_svg = resolve_cached_svg(action.icon.as_deref());
    let pending_iconify = if inline_svg.is_none() {
        parse_iconify_id(action.icon.as_deref())
    } else {
        None
    };
    let resolved_icon = icon_for(&action);
    let is_vec = inline_svg.is_some() || pending_iconify.is_some() || resolved_icon.is_some();
    let cap = action_caption(&action);
    let title: SharedString = t_owned(&action.title);
    let check_size = (metrics.icon_size - 0.5).max(14.0);

    let pending_sig = pending_state.map(|(p, _)| p);
    let loading_sig = pending_state.map(|(_, l)| l);
    let is_any_pending = move || pending_sig.is_some_and(|s| s.try_get().flatten().is_some());
    let is_any_pending_untracked =
        move || pending_sig.is_some_and(|s| untracked(|| s.try_get()).flatten().is_some());
    let is_this_loading = move || loading_sig.is_some_and(|s| s.try_get().flatten() == Some(index));
    let is_other_loading = move || {
        loading_sig
            .and_then(|s| s.try_get().flatten())
            .is_some_and(|active| active != index)
    };

    let normal_inner = move || -> AnyElement {
        if is_vec {
            let svg_for_branch = inline_svg.clone();
            let pending_for_branch = pending_iconify.clone();
            when(
                move || confirmed.get(),
                move || {
                    icon(IconName::Check, check_size, 2.5, move || {
                        theme().primary_foreground
                    })
                },
            )
            .otherwise(move || {
                if let Some(svg_str) = &svg_for_branch {
                    svg_icon(svg_str.clone(), metrics.icon_size, move || {
                        theme().popover_foreground
                    })
                    .into_element()
                } else if let Some((prefix, name)) = pending_for_branch.clone() {
                    dynamic(move || {
                        let _ = icon_cache_revision();
                        if let Some(svg_str) = get_cached_svg(&prefix, &name) {
                            svg_icon(svg_str, metrics.icon_size, move || {
                                theme().popover_foreground
                            })
                            .into_element()
                        } else {
                            icon(
                                resolved_icon.unwrap_or(IconName::Code),
                                metrics.icon_size,
                                2.0,
                                move || theme().popover_foreground,
                            )
                            .into_element()
                        }
                    })
                    .into_element()
                } else if let Some(name) = resolved_icon {
                    icon(name, metrics.icon_size, 2.0, move || {
                        theme().popover_foreground
                    })
                    .into_element()
                } else {
                    view().into_element()
                }
            })
            .into_element()
        } else {
            text(cap.clone())
                .text_size(px(metrics.font_size))
                .number_of_lines(1)
                .style_with(move |s| {
                    if confirmed.get() {
                        s.font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().primary_foreground)
                    } else {
                        s.text_color(move || theme().popover_foreground)
                    }
                })
                .into_element()
        }
    };
    let inner = when(is_this_loading, action_spinner)
        .otherwise(normal_inner)
        .into_element();

    let mut btn = button()
        .accessibility_label(title.clone())
        .selected(move || confirmed.get())
        .w(px(w))
        .h(px(metrics.btn_h))
        .items_center()
        .justify_center()
        .rounded(px(metrics.btn_radius))
        .focus_visible(|s| s.border_1().border_color(move || theme().primary))
        .hover(move |s| {
            s.bg(move || {
                if confirmed.get() {
                    theme().primary
                } else if is_any_pending() {
                    if is_this_loading() {
                        theme().primary.opacity(0.12)
                    } else {
                        AdaptiveColor::from(rgb(0x000000).opacity(0.0))
                    }
                } else {
                    AdaptiveColor::new(rgb(0x000000).opacity(0.07), rgb(0xFFFFFF).opacity(0.12))
                }
            })
        })
        .active(move |s| {
            if is_pure_submenu {
                s
            } else {
                s.bg(move || {
                    if confirmed.get() {
                        theme().primary
                    } else if is_any_pending() {
                        if is_this_loading() {
                            theme().primary.opacity(0.12)
                        } else {
                            AdaptiveColor::from(rgb(0x000000).opacity(0.0))
                        }
                    } else {
                        AdaptiveColor::new(rgb(0x000000).opacity(0.13), rgb(0xFFFFFF).opacity(0.18))
                    }
                })
            }
        })
        .style_when(move || confirmed.get(), |s| s.bg(move || theme().primary))
        .style_when(is_open, |s| {
            s.bg(AdaptiveColor::new(
                rgb(0x000000).opacity(0.09),
                rgb(0xFFFFFF).opacity(0.15),
            ))
        })
        .style_when(is_this_loading, |s| {
            s.bg(move || theme().primary.opacity(0.12))
        })
        .style_when(is_other_loading, |s| s.opacity(0.45))
        .on_press_down(move || {
            if is_pure_submenu || is_any_pending_untracked() {
                return;
            }
            let _ = pressing.try_with(|p| *p = true);
            if !reduce_motion() {
                let spec = MotionSpec::new(KeyframeTiming::new(50.0).easing(Easing::EaseOut))
                    .values(MotionChannel::ScaleX, [1.0, 0.88])
                    .values(MotionChannel::ScaleY, [1.0, 0.88]);
                let _ = press_motion.play(spec);
            }
        })
        .on_press_up(move || {
            if is_pure_submenu {
                return;
            }
            let was = pressing
                .try_with(|p| std::mem::replace(p, false))
                .unwrap_or(false);
            if !was || reduce_motion() {
                return;
            }
            let spec = MotionSpec::new(KeyframeTiming::new(100.0).easing(Easing::EaseOut))
                .values(MotionChannel::ScaleX, [0.88, 1.0])
                .values(MotionChannel::ScaleY, [0.88, 1.0]);
            let _ = press_motion.play(spec);
        })
        .on_press(move || {
            let _ = pressing.try_with(|p| *p = false);
            if is_pure_submenu {
                return;
            }
            let is_loading_now =
                loading_sig.is_some_and(|s| untracked(|| s.try_get()).flatten() == Some(index));
            if is_loading_now {
                on_press();
                return;
            }
            if is_any_pending_untracked() {
                return;
            }
            if show_confirm() && !deferred_wait {
                let _ = confirmed.try_set(true);
                let tok = confirm_token
                    .try_with(|t| {
                        *t += 1;
                        *t
                    })
                    .unwrap_or(0);
                spawn(async move {
                    timer(Duration::from_millis(240)).await;
                    if confirm_token.try_with(|t| *t == tok).unwrap_or(false) {
                        let _ = confirmed.try_set(false);
                    }
                });
                if !reduce_motion() {
                    let spec = MotionSpec::new(KeyframeTiming::new(140.0).easing(Easing::EaseOut))
                        .values(MotionChannel::ScaleX, [0.88, 1.05, 1.0])
                        .values(MotionChannel::ScaleY, [0.88, 1.05, 1.0]);
                    let _ = press_motion.play(spec);
                }
            }
            on_press();
        })
        .child(
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .bind_motion(&press_motion)
                .child(inner),
        )
        .child(has_submenu.then(|| {
            view()
                .absolute()
                .right(px(3.0))
                .bottom(px(3.0))
                .w(px(3.5))
                .h(px(3.5))
                .rounded_full()
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.42),
                    rgb(0xFFFFFF).opacity(0.48),
                ))
        }));

    if (!has_submenu || primary_action)
        && let Some(delay_ms) = tooltip_delay_ms
    {
        btn = btn.tooltip(button_tooltip_with_delay(title, delay_ms));
    }
    if let Some(cb) = on_context_menu {
        btn = btn.on_context_menu(move |_: &ContextMenuEvent| cb());
    }
    if let Some(cb) = on_hover_enter {
        btn = btn.on_mouse_enter(move |_: &MouseEvent| cb());
    }
    if let Some(cb) = on_hover_leave {
        btn = btn.on_mouse_leave(move |_: &MouseEvent| cb());
    }

    view()
        .flex_row()
        .items_center()
        .child(has_sep.then(|| {
            view()
                .h(px(metrics.sep_h))
                .w(px(1.0))
                .mx(px(2.0))
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.09),
                    rgb(0xFFFFFF).opacity(0.12),
                ))
        }))
        .child(btn)
}

pub fn action_toolbar(
    actions: Vec<ActionOffer>,
    preview: bool,
    click_feedback: impl Fn() -> u8 + 'static,
    test_id: Option<&'static str>,
    outer_motion: Option<Motion>,
    pending_state: Option<PendingActionState>,
    on_action: impl Fn(usize) + 'static,
) -> View {
    let click_feedback: Rc<dyn Fn() -> u8> = Rc::new(click_feedback);
    let on_action: Rc<dyn Fn(usize)> = Rc::new(on_action);
    let preview_confirm = signal(None::<SharedString>);
    let preview_motion = motion();
    let preview_token = stored(0_u64);
    let preview_owner = Owner::current();
    cleanup(move || preview_motion.stop());

    let actions_rc = Rc::new(actions);

    let build_pill = Rc::new(move |wrapping: bool, m_opt: Option<Motion>| {
        let default_m = BarMetrics::default();
        let mut pill = view()
            .flex_row()
            .items_center()
            .justify_center()
            .rounded(px(default_m.pill_radius))
            .bg(AdaptiveColor::new(
                rgb(0xFFFFFF).opacity(0.96),
                rgb(0x242426).opacity(0.95),
            ))
            .border_1()
            .border_color(AdaptiveColor::new(
                rgb(0x000000).opacity(0.08),
                rgb(0xFFFFFF).opacity(0.13),
            ))
            .px(px(2.0))
            .py(px(2.0))
            .shadow_xl();

        if wrapping {
            pill = pill.flex_wrap();
        } else {
            pill = pill.h(px(default_m.bar_h));
        }
        if let Some(tid) = test_id {
            pill = pill.test_id(tid);
        }
        if let Some(m) = m_opt {
            pill = pill.bind_motion(&m);
        }

        for (index, act) in actions_rc.iter().enumerate() {
            let cf = click_feedback.clone();
            let cf_click = click_feedback.clone();
            let cb = on_action.clone();
            let acts_copy = actions_rc.clone();
            pill = pill.child(action_button(
                index,
                act.clone(),
                default_m,
                pending_state,
                Some(550.0),
                || false,
                move || cf() != 0,
                None,
                None,
                None,
                move || {
                    if preview && cf_click() == 1 {
                        let lbl: SharedString = confirm_label_for(acts_copy.get(index)).into();
                        preview_confirm.set(Some(lbl));
                        if !reduce_motion() {
                            preview_motion.value(MotionChannel::Opacity).set(0.75);
                            preview_motion.value(MotionChannel::ScaleX).set(0.92);
                            preview_motion.value(MotionChannel::ScaleY).set(0.92);
                            let spec =
                                MotionSpec::new(KeyframeTiming::new(140.0).easing(Easing::EaseOut))
                                    .track(
                                        MotionChannel::Opacity,
                                        [
                                            Keyframe::at(0.0, 0.75),
                                            Keyframe::at(0.65, 1.0),
                                            Keyframe::at(1.0, 1.0),
                                        ],
                                    )
                                    .track(
                                        MotionChannel::ScaleX,
                                        [
                                            Keyframe::at(0.0, 0.92),
                                            Keyframe::at(0.65, 1.03),
                                            Keyframe::at(1.0, 1.0),
                                        ],
                                    )
                                    .track(
                                        MotionChannel::ScaleY,
                                        [
                                            Keyframe::at(0.0, 0.92),
                                            Keyframe::at(0.65, 1.03),
                                            Keyframe::at(1.0, 1.0),
                                        ],
                                    );
                            let _ = preview_motion.play(spec);
                        }
                        let tok = preview_token.with(|t| {
                            *t += 1;
                            *t
                        });
                        preview_owner.run(|| {
                            spawn(async move {
                                timer(Duration::from_millis(650)).await;
                                if preview_token.try_with(|t| *t == tok).unwrap_or(false) {
                                    let _ = preview_confirm.try_set(None);
                                }
                            });
                        });
                    }
                    cb(index);
                },
            ));
        }
        pill
    });

    if preview {
        let build_pill_fallback = build_pill.clone();
        view()
            .min_h(px(BAR_HEIGHT))
            .items_center()
            .justify_center()
            .child(
                when(
                    move || preview_confirm.get().is_some(),
                    move || {
                        confirmation_pill(
                            move || preview_confirm.get().unwrap_or_default(),
                            Some(&preview_motion),
                        )
                    },
                )
                .otherwise(move || build_pill_fallback(true, outer_motion)),
            )
    } else {
        build_pill(false, outer_motion)
    }
}

/// Interactive Overview toolbar preview supporting cascading horizontal folders/submenus,
/// right-click primary+submenu actions, and confirmation pill feedback.
pub fn action_toolbar_preview(
    actions: Vec<ActionOffer>,
    click_feedback: impl Fn() -> u8 + 'static,
    tooltip_speed: impl Fn() -> u8 + 'static,
    bar_size: impl Fn() -> u8 + 'static,
    on_press: impl Fn(usize) + 'static,
) -> View {
    let click_feedback: Rc<dyn Fn() -> u8> = Rc::new(click_feedback);
    let tip_delay_ms = mioclip_runtime::settings::TooltipSpeed::from_u8(tooltip_speed())
        .unwrap_or_default()
        .delay_ms();
    let cur_bar_size = bar_size();
    let metrics = BarMetrics::for_size(cur_bar_size);
    let on_press: Rc<dyn Fn(usize)> = Rc::new(on_press);
    let open_path = signal(Vec::<usize>::new());
    let prev_open_path = stored(Vec::<usize>::new());
    let hover_open_token = stored(0_u64);
    let preview_confirm = signal(None::<SharedString>);
    let preview_token = stored(0_u64);
    let preview_motion = motion();
    let preview_owner = Owner::current();

    let state = ActionBarState {
        x: 0.0,
        y: 0.0,
        rev: 1,
        place: BarPlace::Below,
        labels: actions.clone(),
        work_area: None,
    };

    let trigger_confirm = {
        let cf = click_feedback.clone();
        let on_p = on_press.clone();
        let acts_copy = actions.clone();
        Rc::new(move |label_title: String, idx: usize| {
            if cf() == 1 {
                let lbl: SharedString = if !label_title.is_empty() {
                    confirm_label_for(Some(&ActionOffer {
                        title: label_title,
                        icon: None,
                        separator: false,
                        deferred_wait: false,
                        has_submenu: false,
                        primary_action: false,
                        submenu: Vec::new(),
                    }))
                    .into()
                } else {
                    confirm_label_for(acts_copy.get(idx)).into()
                };
                let _ = preview_confirm.try_set(Some(lbl));
                if !reduce_motion() {
                    preview_motion.value(MotionChannel::Opacity).set(0.75);
                    preview_motion.value(MotionChannel::ScaleX).set(0.92);
                    preview_motion.value(MotionChannel::ScaleY).set(0.92);
                    let spec = MotionSpec::new(KeyframeTiming::new(140.0).easing(Easing::EaseOut))
                        .track(
                            MotionChannel::Opacity,
                            [
                                Keyframe::at(0.0, 0.75),
                                Keyframe::at(0.65, 1.0),
                                Keyframe::at(1.0, 1.0),
                            ],
                        )
                        .track(
                            MotionChannel::ScaleX,
                            [
                                Keyframe::at(0.0, 0.92),
                                Keyframe::at(0.65, 1.03),
                                Keyframe::at(1.0, 1.0),
                            ],
                        )
                        .track(
                            MotionChannel::ScaleY,
                            [
                                Keyframe::at(0.0, 0.92),
                                Keyframe::at(0.65, 1.03),
                                Keyframe::at(1.0, 1.0),
                            ],
                        );
                    let _ = preview_motion.play(spec);
                }
                if let Some(tok) = preview_token.try_with(|t| {
                    *t += 1;
                    *t
                }) {
                    preview_owner.run(|| {
                        spawn(async move {
                            timer(Duration::from_millis(650)).await;
                            if preview_token.try_with(|t| *t == tok).unwrap_or(false) {
                                let _ = preview_confirm.try_set(None);
                            }
                        });
                    });
                }
            }
            on_p(idx);
        })
    };

    let mut pill = view()
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(metrics.bar_h))
        .rounded(px(metrics.pill_radius))
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.96),
            rgb(0x242426).opacity(0.95),
        ))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.08),
            rgb(0xFFFFFF).opacity(0.13),
        ))
        .px(px(2.0))
        .py(px(2.0))
        .shadow_xl()
        .on_mouse_leave(move |_: &MouseEvent| {
            let _ = hover_open_token.try_with(|t| *t += 1);
        });

    for (index, act) in actions.iter().enumerate() {
        let cf_b = click_feedback.clone();
        let trig_b = trigger_confirm.clone();
        let has_sub = act.has_submenu;
        let is_primary_sub = act.primary_action && act.has_submenu;
        let title_clone = act.title.clone();
        let enter_cb: Rc<dyn Fn()> = Rc::new(move || {
            if has_sub && !is_primary_sub {
                let existing = untracked(|| open_path.try_get()).unwrap_or_default();
                if !existing.is_empty() {
                    let _ = hover_open_token.try_with(|t| *t += 1);
                    if existing.first().copied() != Some(index) {
                        let _ = open_path.try_set(vec![index]);
                    }
                    return;
                }
                if let Some(tok) = hover_open_token.try_with(|t| {
                    *t += 1;
                    *t
                }) {
                    preview_owner.run(|| {
                        spawn(async move {
                            timer(Duration::from_millis(60)).await;
                            if hover_open_token.try_with(|t| *t == tok).unwrap_or(false) {
                                let _ = open_path.try_set(vec![index]);
                            }
                        });
                    });
                }
            } else {
                let _ = hover_open_token.try_with(|t| *t += 1);
                if !untracked(|| open_path.try_get())
                    .unwrap_or_default()
                    .is_empty()
                {
                    let _ = open_path.try_set(Vec::new());
                }
            }
        });
        let ctx_menu_cb: Option<Rc<dyn Fn()>> = has_sub.then(|| {
            Rc::new(move || {
                let _ = hover_open_token.try_with(|t| *t += 1);
                let existing = untracked(|| open_path.try_get()).unwrap_or_default();
                if existing != vec![index] {
                    let _ = open_path.try_set(vec![index]);
                }
            }) as Rc<dyn Fn()>
        });
        let is_open = move || open_path.try_get().and_then(|p| p.first().copied()) == Some(index);
        pill = pill.child(action_button(
            index,
            act.clone(),
            metrics,
            None,
            tip_delay_ms,
            is_open,
            move || cf_b() != 0,
            Some(enter_cb),
            None,
            ctx_menu_cb,
            move || {
                if !has_sub || is_primary_sub {
                    let _ = open_path.try_set(Vec::new());
                    trig_b(title_clone.clone(), index);
                }
            },
        ));
    }

    let state_for_pos = state.clone();
    let state_for_drop = state.clone();
    let state_for_size = state;
    let on_menu_action: Rc<dyn Fn(u32)> = {
        let trig = trigger_confirm;
        let st = state_for_drop.clone();
        Rc::new(move |action_id: u32| {
            let lbl = find_menu_action(&st, action_id)
                .map(|(t, _, _)| t)
                .unwrap_or_default();
            trig(lbl, 0);
        })
    };

    let stage = view()
        .relative()
        .style_with(move |s| {
            let p = open_path.get();
            let lo = compute_overlay_layout_for(&state_for_size, &p, cur_bar_size);
            let w = (lo.win_w - BAR_PAD_X * 2.0).max(metrics.bar_h);
            let h = (lo.win_h - BAR_PAD_TOP - BAR_PAD_BOTTOM).max(metrics.bar_h);
            s.w(px(w)).h(px(h))
        })
        .child(
            view()
                .absolute()
                .style_with(move |s| {
                    let p = open_path.get();
                    let lo = compute_overlay_layout_for(&state_for_pos, &p, cur_bar_size);
                    s.left(px(lo.pill_x - BAR_PAD_X))
                        .top(px(lo.pill_y - BAR_PAD_TOP))
                })
                .child(pill),
        )
        .child(dynamic(move || {
            let cur_path = open_path.get();
            let prev_path = prev_open_path
                .try_with(|p| {
                    let old = p.clone();
                    *p = cur_path.clone();
                    old
                })
                .unwrap_or_default();
            let unchanged_prefix = prev_path
                .iter()
                .zip(cur_path.iter())
                .take_while(|(a, b)| a == b)
                .count();
            let layout = compute_overlay_layout_for(&state_for_drop, &cur_path, cur_bar_size);
            let mut layer = view()
                .absolute()
                .inset(px(0.0))
                .pointer_events(PointerEvents::BoxNone);
            for panel in layout.panels {
                let (bx, by, bw, bh) = panel.bridge;
                let px_rel = panel.x - layout.win_x - BAR_PAD_X;
                let py_rel = panel.y - layout.win_y - BAR_PAD_TOP;
                let should_animate = panel.level >= unchanged_prefix;
                layer = layer
                    .child(
                        view()
                            .absolute()
                            .left(px(bx - layout.win_x - BAR_PAD_X))
                            .top(px(by - layout.win_y - BAR_PAD_TOP))
                            .w(px(bw))
                            .h(px(bh))
                            .bg(rgb(0x000000).opacity(0.001)),
                    )
                    .child(view().absolute().left(px(px_rel)).top(px(py_rel)).child(
                        dropdown_menu_panel(
                            panel,
                            metrics,
                            open_path,
                            tip_delay_ms,
                            on_menu_action.clone(),
                            should_animate,
                        ),
                    ));
            }
            layer.into_element()
        }));

    view()
        .min_h(px(metrics.bar_h))
        .items_center()
        .justify_center()
        .child(
            when(
                move || preview_confirm.get().is_some(),
                move || {
                    confirmation_pill(
                        move || preview_confirm.get().unwrap_or_default(),
                        Some(&preview_motion),
                    )
                },
            )
            .otherwise(move || stage.clone()),
        )
}
