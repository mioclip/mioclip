//! Interactive control renderers: `button`, `select`, `toggle`, and `input`.
//!
//! Each input/control binds to `FormState` inside `CardSessionHandle`, tracks
//! focus via `ElementRef` + `on_focus`/`on_blur` (for blur-on-hide and the
//! 7-level IME/keyboard priority chain), and syncs external `PatchNode { value }`
//! updates via `ext_value_rev_sig` without overwriting user edits/selection/IME.

use std::{rc::Rc, time::Duration};

use mioclip_exec::ui::{CardEventPayload, CardNode, NodeKey, sanitize_input_value_with_multiline};
use nsh_base::{SelectEntry, SelectItem, button, select, theme};
use nsh_core::{KeyboardType, element::input, prelude::*};
use serde_json::Value;

use crate::{
    i18n::t_owned,
    ui::{
        card_view::{
            interaction::ViewCtx,
            style::{
                apply_reactive_style_and_visibility, render_icon_or_svg, resolve_card_color,
                resolve_node_style, wrap_rect,
            },
        },
        controls::{apple_select, apple_switch, button_tooltip},
        icons::{IconName, icon},
        surface::{text_muted, text_primary},
    },
};

pub(crate) fn render_control_node(
    key: NodeKey,
    node: &CardNode,
    ctx: &ViewCtx,
    in_row: bool,
) -> View {
    let meta = ctx.session.view_meta_snapshot(ctx.view_id);
    let node_sig_opt = ctx.session.node_sig(ctx.view_id, key);
    let meta_sig_opt = ctx
        .session
        .root_signals(ctx.view_id)
        .map(|(_, _, _, m, _, _)| m);
    let init_vis = node.visibility();

    match node {
        CardNode::Button {
            common,
            label,
            icon: ic_name,
            tooltip,
            variant,
            disabled,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let var_kind = variant.as_deref().unwrap_or("ghost").to_ascii_lowercase();
            let press_spec = ctx.session.resolve_action_ref(ctx.view_id, on.get("press"));
            let right_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("rightClick"));
            let btn_id = common.id.clone().unwrap_or_default();
            let btn_id_r = btn_id.clone();
            let ctx_press = ctx.clone();
            let ctx_right = ctx.clone();
            let icon_color = match var_kind.as_str() {
                "primary" | "danger" => AdaptiveColor::from(rgb(0xFFFFFF)),
                _ => st
                    .as_ref()
                    .and_then(|s| s.color.as_ref())
                    .and_then(resolve_card_color)
                    .unwrap_or_else(|| AdaptiveColor::rgb(0x1D1D1F, 0xF5F5F7)),
            };
            let el_ref = ctx.session.elem_ref(ctx.view_id, key);
            let ns_btn = node_sig_opt;
            let dis_init = *disabled;
            let lbl_init = label.clone();

            let mut btn = button()
                .element_ref(&el_ref)
                .disabled(move || {
                    ns_btn
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            CardNode::Button { disabled, .. } => Some(disabled),
                            _ => None,
                        })
                        .unwrap_or(dis_init)
                })
                .h(px(st.as_ref().and_then(|s| s.height).unwrap_or(28.0)))
                .px(px(if label.is_some() { 9.0 } else { 6.0 }))
                .rounded(px(st.as_ref().and_then(|s| s.radius).unwrap_or(7.0)))
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(5.0))
                .disabled_style(|s| s.opacity(0.4))
                .on_press(move || {
                    if let Some(spec) = &press_spec {
                        ctx_press.dispatch_spec(spec, "press", "button", &btn_id, None, false);
                    }
                });
            if let Some(r_spec) = right_spec {
                btn = btn.on_context_menu(move |_: &ContextMenuEvent| {
                    ctx_right.dispatch_spec(
                        &r_spec,
                        "rightClick",
                        "button",
                        &btn_id_r,
                        None,
                        false,
                    );
                });
            }
            if let Some(tip) = tooltip {
                btn = btn.tooltip(button_tooltip(SharedString::from(tip.clone())));
            }
            if let Some(nid) = &common.id {
                btn = btn.test_id(&format!("card-btn-{nid}"));
            }
            match var_kind.as_str() {
                "primary" => {
                    btn = btn
                        .bg(move || theme().primary)
                        .hover(|s| s.opacity(0.90))
                        .active(|s| s.opacity(0.80));
                }
                "danger" => {
                    btn = btn
                        .bg(move || theme().destructive)
                        .hover(|s| s.opacity(0.90))
                        .active(|s| s.opacity(0.80));
                }
                "secondary" => {
                    btn = btn
                        .border_1()
                        .border_color(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.10),
                            rgb(0xFFFFFF).opacity(0.13),
                        ))
                        .bg(AdaptiveColor::new(
                            rgb(0xFFFFFF).opacity(0.82),
                            rgb(0xFFFFFF).opacity(0.08),
                        ))
                        .hover(|s| {
                            s.bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.06),
                                rgb(0xFFFFFF).opacity(0.14),
                            ))
                        });
                }
                _ => {
                    btn = btn.hover(|s| {
                        s.bg(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.07),
                            rgb(0xFFFFFF).opacity(0.12),
                        ))
                    });
                }
            }
            if let Some(icn) = ic_name.as_deref() {
                btn = btn.child(render_icon_or_svg(icn, 14.0, icon_color));
            }
            if label.is_some() {
                btn = btn.child(
                    text(move || {
                        ns_btn
                            .and_then(|s| s.try_get())
                            .and_then(|n| match n {
                                CardNode::Button { label, .. } => label.map(SharedString::from),
                                _ => None,
                            })
                            .or_else(|| lbl_init.clone().map(SharedString::from))
                            .unwrap_or_else(|| SharedString::from(""))
                    })
                    .text_size(px(st.as_ref().and_then(|s| s.font_size).unwrap_or(12.0)))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(icon_color)
                    .number_of_lines(1),
                );
            }
            apply_reactive_style_and_visibility(
                wrap_rect(view().child(btn), common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Select {
            common,
            value: default_value,
            placeholder,
            variant,
            options,
            disabled,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let id = common.id.clone().unwrap_or_default();
            let is_ghost = variant
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("ghost"));
            let form_rev_sig = ctx
                .session
                .root_signals(ctx.view_id)
                .map(|(_, _, _, _, _, r)| r)
                .unwrap_or_else(|| signal(0));
            let ext_rev_sig = ctx
                .session
                .ext_value_rev_sig(ctx.view_id, key)
                .unwrap_or_else(|| signal(0));
            let sel_id = id.clone();
            let sel_id_cb = id.clone();
            let sel_id_rc = id.clone();
            let def_val = default_value.clone();
            let change_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("change"));
            let right_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("rightClick"));
            let ctx_chg = ctx.clone();
            let ctx_rc = ctx.clone();
            let a11y = placeholder
                .clone()
                .unwrap_or_else(|| t_owned("选择").to_string());
            let opts_sig = computed({
                let init_opts = options.clone();
                move || {
                    node_sig_opt
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            CardNode::Select { options, .. } => Some(options),
                            _ => None,
                        })
                        .unwrap_or_else(|| init_opts.clone())
                }
            });

            let read_val = {
                let sess = ctx.session.clone();
                let vid = ctx.view_id;
                let sid = sel_id.clone();
                let df = def_val.clone();
                move || {
                    let _ = form_rev_sig.get();
                    let _ = ext_rev_sig.get();
                    let v = sess.form_value_str(vid, &sid);
                    if v.is_empty() && !df.is_empty() {
                        df.clone()
                    } else {
                        v
                    }
                }
            };

            let st_dyn = st.clone();
            let is_disabled = *disabled;
            let ctrl = dynamic(move || {
                let items: Vec<SelectItem> = opts_sig
                    .get()
                    .into_iter()
                    .map(|o| {
                        SelectItem::new(SharedString::from(o.value), SharedString::from(o.label))
                    })
                    .collect();
                let st_opt = st_dyn.as_ref();
                let rv_dyn = read_val.clone();
                let sel_id_cb = sel_id_cb.clone();
                let change_spec = change_spec.clone();
                let ctx_chg = ctx_chg.clone();
                let a11y_c = a11y.clone();
                if is_ghost {
                    let items_title = items.clone();
                    let rv_title = rv_dyn.clone();
                    let rv_val = rv_dyn.clone();
                    let rv_item = rv_dyn.clone();
                    let mut trigger_view = view()
                        .h(px(st_opt.and_then(|s| s.height).unwrap_or(26.0)))
                        .px(px(6.0))
                        .rounded(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .hover(|s| {
                            s.bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.05),
                                rgb(0xFFFFFF).opacity(0.08),
                            ))
                        })
                        .child(
                            text(move || {
                                let cur = rv_title();
                                items_title
                                    .iter()
                                    .find(|i| *i.value == *cur)
                                    .map(|i| i.title.clone())
                                    .unwrap_or_else(|| SharedString::from(cur))
                            })
                            .text_size(px(st_opt.and_then(|s| s.font_size).unwrap_or(12.0)))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_primary)
                            .number_of_lines(1),
                        )
                        .child(icon(IconName::ChevronDown, 12.0, 1.8, text_muted));
                    if let Some(w) = st_opt.and_then(|s| s.width) {
                        trigger_view = trigger_view.w(px(w));
                    }
                    if is_disabled {
                        trigger_view = trigger_view.opacity(0.5);
                    }
                    select()
                        .items(items)
                        .value(move || Some(SharedString::from(rv_val())))
                        .disabled(is_disabled)
                        .accessibility_label(SharedString::from(a11y_c))
                        .on_change(move |next: &Option<SharedString>| {
                            if let Some(v) = next {
                                let v = v.as_ref();
                                ctx_chg.session.set_form_value(
                                    ctx_chg.view_id,
                                    &sel_id_cb,
                                    Value::String(v.to_owned()),
                                );
                                if let Some(spec) = &change_spec {
                                    ctx_chg.dispatch_spec(
                                        spec,
                                        "change",
                                        "select",
                                        &sel_id_cb,
                                        Some(Value::String(v.to_owned())),
                                        !spec.has_callback(),
                                    );
                                } else {
                                    let ev = CardEventPayload {
                                        event: "change".to_owned(),
                                        component: "select".to_owned(),
                                        id: sel_id_cb.clone(),
                                        action: None,
                                        payload: None,
                                        value: Some(Value::String(v.to_owned())),
                                        values: ctx_chg.session.form_values_snapshot(ctx_chg.view_id),
                                        state: ctx_chg.session.view_state_snapshot(ctx_chg.view_id),
                                        text: ctx_chg.source_text.clone(),
                                    };
                                    let view_gen = ctx_chg.session.view_generation(ctx_chg.view_id);
                                    (ctx_chg.cbs.on_event_for_view)(
                                        ctx_chg.view_id,
                                        view_gen,
                                        Some(format!("select:{sel_id_cb}:change")),
                                        ev.clone(),
                                    );
                                    (ctx_chg.cbs.on_event)(ev);
                                }
                            }
                        })
                        .popup_style(|s| {
                            s.rounded(px(11.0))
                                .p(px(4.0))
                                .min_w(px(130.0))
                                .border_1()
                                .bg(AdaptiveColor::new(
                                    rgb(0xFFFFFF).opacity(0.96),
                                    rgb(0x2C2C2E).opacity(0.96),
                                ))
                                .border_color(AdaptiveColor::new(
                                    rgb(0x000000).opacity(0.09),
                                    rgb(0xFFFFFF).opacity(0.12),
                                ))
                                .shadow_lg()
                        })
                        .item_class("rounded-[7px] px-2.5 py-1.5 text-[12.5px] text-foreground focus:bg-black/[0.08] dark:focus:bg-white/[0.14] selected:font-semibold flex-row items-center justify-between")
                        .trigger(trigger_view)
                        .render_item(move |item: &SelectEntry| {
                            let item_val = item.value.clone();
                            let rv = rv_item.clone();
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(12.0))
                                .w_full()
                                .child(
                                    text(item.title.clone())
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .truncate()
                                        .text_size(px(12.5))
                                        .text_color(text_primary),
                                )
                                .child(when(
                                    move || *rv() == *item_val,
                                    move || icon(IconName::Check, 13.0, 1.8, move || theme().primary),
                                ))
                        })
                        .into_element()
                } else {
                    apple_select(
                        items,
                        move || SharedString::from(rv_dyn()),
                        SharedString::from(a11y_c),
                        is_disabled,
                        st_opt.and_then(|s| s.width),
                        move |next: &str| {
                            ctx_chg.session.set_form_value(
                                ctx_chg.view_id,
                                &sel_id_cb,
                                Value::String(next.to_owned()),
                            );
                            if let Some(spec) = &change_spec {
                                ctx_chg.dispatch_spec(
                                    spec,
                                    "change",
                                    "select",
                                    &sel_id_cb,
                                    Some(Value::String(next.to_owned())),
                                    !spec.has_callback(),
                                );
                            } else {
                                let ev = CardEventPayload {
                                    event: "change".to_owned(),
                                    component: "select".to_owned(),
                                    id: sel_id_cb.clone(),
                                    action: None,
                                    payload: None,
                                    value: Some(Value::String(next.to_owned())),
                                    values: ctx_chg.session.form_values_snapshot(ctx_chg.view_id),
                                    state: ctx_chg.session.view_state_snapshot(ctx_chg.view_id),
                                    text: ctx_chg.source_text.clone(),
                                };
                                let view_gen = ctx_chg.session.view_generation(ctx_chg.view_id);
                                (ctx_chg.cbs.on_event_for_view)(
                                    ctx_chg.view_id,
                                    view_gen,
                                    Some(format!("select:{sel_id_cb}:change")),
                                    ev.clone(),
                                );
                                (ctx_chg.cbs.on_event)(ev);
                            }
                        },
                    )
                    .into_element()
                }
            });
            let mut wrap = view().test_id(&format!("card-select-{id}")).child(ctrl);
            if let Some(r_spec) = right_spec {
                wrap = wrap.on_context_menu(move |_: &ContextMenuEvent| {
                    ctx_rc.dispatch_spec(&r_spec, "rightClick", "select", &sel_id_rc, None, false);
                });
            }
            apply_reactive_style_and_visibility(
                wrap_rect(wrap, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Toggle {
            common,
            label,
            checked: _default_checked,
            variant,
            disabled,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let id = common.id.clone().unwrap_or_default();
            let form_rev_sig = ctx
                .session
                .root_signals(ctx.view_id)
                .map(|(_, _, _, _, _, r)| r)
                .unwrap_or_else(|| signal(0));
            let ext_rev_sig = ctx
                .session
                .ext_value_rev_sig(ctx.view_id, key)
                .unwrap_or_else(|| signal(0));
            let tid_cb = id.clone();
            let tid_rc = id.clone();
            let change_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("toggle").or_else(|| on.get("change")));
            let right_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("rightClick"));
            let ctx_chg = ctx.clone();
            let ctx_rc = ctx.clone();
            let is_pill = variant.as_deref() == Some("pill");
            let lbl_text = label.clone().unwrap_or_default();

            let checked_fn = {
                let sess = ctx.session.clone();
                let vid = ctx.view_id;
                let tid = id.clone();
                move || {
                    let _ = form_rev_sig.get();
                    let _ = ext_rev_sig.get();
                    sess.form_value_bool(vid, &tid)
                }
            };
            let on_toggle = Rc::new(move |next: bool| {
                ctx_chg
                    .session
                    .set_form_value(ctx_chg.view_id, &tid_cb, Value::Bool(next));
                if let Some(spec) = &change_spec {
                    ctx_chg.dispatch_spec(
                        spec,
                        "change",
                        "toggle",
                        &tid_cb,
                        Some(Value::Bool(next)),
                        !spec.has_callback(),
                    );
                } else {
                    let ev = CardEventPayload {
                        event: "change".to_owned(),
                        component: "toggle".to_owned(),
                        id: tid_cb.clone(),
                        action: None,
                        payload: None,
                        value: Some(Value::Bool(next)),
                        values: ctx_chg.session.form_values_snapshot(ctx_chg.view_id),
                        state: ctx_chg.session.view_state_snapshot(ctx_chg.view_id),
                        text: ctx_chg.source_text.clone(),
                    };
                    let view_gen = ctx_chg.session.view_generation(ctx_chg.view_id);
                    (ctx_chg.cbs.on_event_for_view)(
                        ctx_chg.view_id,
                        view_gen,
                        Some(format!("toggle:{tid_cb}:change")),
                        ev.clone(),
                    );
                    (ctx_chg.cbs.on_event)(ev);
                }
            });

            let mut wrap = if is_pill {
                let ot = Rc::clone(&on_toggle);
                let chk_bg = checked_fn.clone();
                let chk_fg = checked_fn.clone();
                let sess_p = ctx.session.clone();
                let vid_p = ctx.view_id;
                let tid_p = id.clone();
                let btn = button()
                    .test_id(&format!("card-toggle-{id}"))
                    .disabled(*disabled)
                    .h(px(30.0))
                    .px(px(10.0))
                    .rounded_full()
                    .border_1()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .style_with(move |s| {
                        if chk_bg() {
                            s.bg(move || theme().primary)
                                .border_color(move || theme().primary)
                        } else {
                            s.bg(AdaptiveColor::new(
                                rgb(0xFFFFFF).opacity(0.8),
                                rgb(0xFFFFFF).opacity(0.08),
                            ))
                            .border_color(move || theme().border)
                        }
                    })
                    .on_press(move || {
                        let cur = sess_p.form_value_bool(vid_p, &tid_p);
                        ot(!cur);
                    })
                    .child(
                        text(SharedString::from(lbl_text))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                if chk_fg() {
                                    theme().primary_foreground
                                } else {
                                    theme().foreground
                                }
                            }),
                    );
                view().child(btn)
            } else {
                let ot = Rc::clone(&on_toggle);
                let sw = apple_switch(
                    true,
                    SharedString::from(lbl_text.clone()),
                    checked_fn,
                    *disabled,
                    move |next| ot(next),
                );
                let mut row = view()
                    .test_id(&format!("card-toggle-{id}"))
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(sw);
                if !lbl_text.is_empty() {
                    row = row.child(
                        text(SharedString::from(lbl_text))
                            .text_size(px(12.0))
                            .text_color(text_primary),
                    );
                }
                row
            };

            if let Some(r_spec) = right_spec {
                wrap = wrap.on_context_menu(move |_: &ContextMenuEvent| {
                    ctx_rc.dispatch_spec(&r_spec, "rightClick", "toggle", &tid_rc, None, false);
                });
            }
            apply_reactive_style_and_visibility(
                wrap_rect(wrap, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Input {
            common,
            value: default_value,
            placeholder,
            variant,
            input_type,
            max_length,
            multiline,
            rows,
            disabled,
            read_only,
            auto_focus,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let id = common.id.clone().unwrap_or_default();
            let is_ghost = variant
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("ghost"));
            let is_multiline = *multiline;
            let el_ref = ctx.session.elem_ref(ctx.view_id, key);
            let ext_rev_sig = ctx
                .session
                .ext_value_rev_sig(ctx.view_id, key)
                .unwrap_or_else(|| signal(0));
            // Local input value signal ONLY updated by user typing OR explicit external `ext_rev_sig` bumps,
            // so unrelated node updates never disturb cursor/selection/IME!
            let init_val = ctx.session.form_value_str(ctx.view_id, &id);
            let start_val = if init_val.is_empty() && !default_value.is_empty() {
                default_value.clone()
            } else {
                init_val
            };
            let local_val = signal(start_val);
            let seen_ext_rev = stored(ext_rev_sig.get_untracked());
            {
                let sess_e = ctx.session.clone();
                let vid_e = ctx.view_id;
                let id_e = id.clone();
                effect(move || {
                    let rev = ext_rev_sig.get();
                    let changed = seen_ext_rev
                        .try_with(|s| {
                            if *s != rev {
                                *s = rev;
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false);
                    if changed {
                        let next_v = sess_e.form_value_str(vid_e, &id_e);
                        let _ = local_val.try_set(next_v);
                    }
                });
            }

            let debounce_gen: Stored<u64> = stored(0);
            let owner = Owner::current();
            let in_id_chg = id.clone();
            let in_id_sub = id.clone();
            let in_id_blur = id.clone();
            let in_id_rc = id.clone();
            let kind_chg = input_type.clone();
            let kind_sub = input_type.clone();
            let max_len = *max_length;
            let change_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("change"));
            let submit_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("submit"));
            let blur_spec = ctx.session.resolve_action_ref(ctx.view_id, on.get("blur"));
            let right_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("rightClick"));
            let ctx_chg = ctx.clone();
            let ctx_sub = ctx.clone();
            let ctx_blur = ctx.clone();
            let ctx_foc = ctx.clone();
            let ctx_rc = ctx.clone();

            let is_password = input_type
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("password"));
            let kb_type = match input_type
                .as_deref()
                .map(|s| s.to_ascii_lowercase())
                .as_deref()
            {
                Some("integer" | "int") => KeyboardType::Number,
                Some("number" | "decimal") => KeyboardType::Decimal,
                Some("email") => KeyboardType::Email,
                Some("url") => KeyboardType::Url,
                _ => KeyboardType::Default,
            };

            let inp_h = st.as_ref().and_then(|s| s.height).unwrap_or_else(|| {
                if is_multiline {
                    let r = rows.unwrap_or(3).clamp(2, 12) as f32;
                    let lh = if is_ghost { 21.0 } else { 19.0 };
                    r * lh + if is_ghost { 8.0 } else { 14.0 }
                } else if is_ghost {
                    28.0
                } else {
                    30.0
                }
            });
            let mut inp = input()
                .element_ref(&el_ref)
                .test_id(&format!("card-input-{id}"))
                .flex_1()
                .min_w(px(0.0))
                .h(px(inp_h))
                .px(px(if is_ghost { 2.0 } else { 9.0 }))
                .text_size(px(st
                    .as_ref()
                    .and_then(|s| s.font_size)
                    .unwrap_or(if is_ghost { 14.5 } else { 12.5 })))
                .text_color(text_primary)
                .multiline(is_multiline)
                .masked(is_password && !is_multiline)
                .keyboard_type(kb_type)
                .readonly(*read_only || *disabled)
                .auto_focus(*auto_focus);
            if is_multiline {
                inp = inp.py(px(if is_ghost { 4.0 } else { 7.0 }));
            }
            if is_ghost {
                inp = inp
                    .bg(AdaptiveColor::new(
                        rgb(0xFFFFFF).opacity(0.0),
                        rgb(0x000000).opacity(0.0),
                    ))
                    .border(px(0.0));
            } else {
                inp = inp
                    .rounded(px(st.as_ref().and_then(|s| s.radius).unwrap_or(7.0)))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(AdaptiveColor::new(
                        rgb(0xFFFFFF),
                        rgb(0xFFFFFF).opacity(0.08),
                    ));
            }
            inp = inp
                .value(move || local_val.get())
                .on_focus(move || {
                    ctx_foc
                        .session
                        .set_focused(ctx_foc.view_id, Some(key), true, is_multiline);
                })
                .on_change(move |raw: &str| {
                    let clean = sanitize_input_value_with_multiline(
                        raw,
                        kind_chg.as_deref(),
                        max_len,
                        is_multiline,
                    );
                    let _ = local_val.try_set(clean.clone());
                    ctx_chg.session.set_form_value(
                        ctx_chg.view_id,
                        &in_id_chg,
                        Value::String(clean.clone()),
                    );
                    if let Some(spec) = change_spec.clone() {
                        let wait_ms = spec.debounce_ms.unwrap_or(0);
                        let tok = debounce_gen
                            .try_with(|g| {
                                *g += 1;
                                *g
                            })
                            .unwrap_or(0);
                        if wait_ms == 0 {
                            ctx_chg.dispatch_spec(
                                &spec,
                                "change",
                                "input",
                                &in_id_chg,
                                Some(Value::String(clean)),
                                false,
                            );
                        } else {
                            let ctx_d = ctx_chg.clone();
                            let id_d = in_id_chg.clone();
                            owner.run(|| {
                                spawn(async move {
                                    timer(Duration::from_millis(wait_ms as u64)).await;
                                    if debounce_gen.try_with(|g| *g == tok).unwrap_or(false) {
                                        ctx_d.dispatch_spec(
                                            &spec,
                                            "change",
                                            "input",
                                            &id_d,
                                            Some(Value::String(clean)),
                                            false,
                                        );
                                    }
                                });
                            });
                        }
                    }
                })
                .on_submit(move |raw: &str| {
                    let _ = debounce_gen.try_with(|g| *g += 1);
                    let clean = sanitize_input_value_with_multiline(
                        raw,
                        kind_sub.as_deref(),
                        max_len,
                        is_multiline,
                    );
                    let _ = local_val.try_set(clean.clone());
                    ctx_sub.session.set_form_value(
                        ctx_sub.view_id,
                        &in_id_sub,
                        Value::String(clean.clone()),
                    );
                    if let Some(spec) = &submit_spec {
                        ctx_sub.dispatch_spec(
                            spec,
                            "submit",
                            "input",
                            &in_id_sub,
                            Some(Value::String(clean)),
                            false,
                        );
                    }
                })
                .on_blur(move || {
                    ctx_blur
                        .session
                        .set_focused(ctx_blur.view_id, None, false, false);
                    if let Some(spec) = &blur_spec {
                        let cur = Value::String(
                            ctx_blur
                                .session
                                .form_value_str(ctx_blur.view_id, &in_id_blur),
                        );
                        ctx_blur.dispatch_spec(
                            spec,
                            "blur",
                            "input",
                            &in_id_blur,
                            Some(cur),
                            false,
                        );
                    }
                });
            if let Some(ph) = placeholder {
                inp = inp.placeholder(ph.clone());
            }
            if let Some(ml) = max_len {
                inp = inp.max_length(ml);
            }
            if st.as_ref().and_then(|s| s.mono).unwrap_or(false) {
                inp = inp.font_family("monospace");
            }
            let mut wrap = view().flex_row().min_w(px(0.0));
            if in_row && st.as_ref().and_then(|s| s.width).is_none() {
                wrap = wrap.flex_1();
            } else {
                wrap = wrap.w_full();
            }
            wrap = wrap.child(inp);
            if let Some(r_spec) = right_spec {
                wrap = wrap.on_context_menu(move |_: &ContextMenuEvent| {
                    ctx_rc.dispatch_spec(&r_spec, "rightClick", "input", &in_id_rc, None, false);
                });
            }
            apply_reactive_style_and_visibility(
                wrap_rect(wrap, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        _ => view(),
    }
}
