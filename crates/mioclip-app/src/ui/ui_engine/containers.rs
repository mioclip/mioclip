//! Keyed `each()` renderers for layout containers:
//! `row`, `col`, `canvas`, `scroll`, `group`, and `tabs`.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use mioclip_exec::ui::{CardActionSpec, CardNode, NodeKey};
use nsh_base::{button, theme};
use nsh_core::{
    element::{ClaimRequest, TouchClaim},
    prelude::*,
};
use serde_json::{Value, json};

use crate::ui::{
    icons::{IconName, icon},
    surface::{text_muted, text_primary},
    ui_engine::{
        interaction::ViewCtx,
        render_node_by_key,
        style::{
            apply_reactive_style_and_visibility, gap_px, render_icon_or_svg, resolve_node_style,
            wrap_rect,
        },
    },
};

pub(crate) fn render_container_node(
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
        CardNode::Row {
            common,
            gap,
            align,
            wrap,
            drag,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let mut row = view()
                .flex_row()
                .min_w(px(0.0))
                .gap(px(gap_px(gap.as_deref())))
                .window_drag(ctx.pinned && *drag);
            if !in_row && common.rect.is_none() {
                row = row.w_full();
            }
            if *wrap {
                row = row.flex_wrap();
            }
            row = match align.as_deref() {
                Some("start") => row.items_start(),
                Some("end") => row.items_end(),
                _ => row.items_center(),
            };
            if let Some(nid) = &common.id {
                row = row.test_id(&format!("card-node-{nid}"));
            }
            if let Some(ch_sig) = ctx.session.children_sig(ctx.view_id, key) {
                let ctx_c = ctx.clone();
                row = row.child(each(
                    ch_sig,
                    |k| *k,
                    move |k_sig, _idx_sig| {
                        render_node_by_key(k_sig.get_untracked(), &ctx_c, true, None)
                    },
                ));
            }
            apply_reactive_style_and_visibility(
                wrap_rect(row, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Col {
            common,
            gap,
            align,
            drag,
            filter_by,
            keyboard_nav,
            reorderable,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let gap_val = gap_px(gap.as_deref());
            let mut col = view()
                .min_w(px(0.0))
                .gap(px(gap_val))
                .window_drag(ctx.pinned && *drag);
            if !in_row && common.rect.is_none() {
                col = col.w_full();
            }
            if let Some(a) = align.as_deref() {
                col = match a {
                    "center" => col.items_center(),
                    "end" => col.items_end(),
                    _ => col.items_start(),
                };
            }
            if let Some(nid) = &common.id {
                col = col.test_id(&format!("card-node-{nid}"));
            }
            let active_list_sig = (*keyboard_nav)
                .then(|| ctx.session.active_list_key_sig(ctx.view_id, key))
                .flatten();
            let on_reorder = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("reorder"));
            let container_id = common.id.clone().unwrap_or_default();
            if let Some(ch_sig) = ctx.session.children_sig(ctx.view_id, key) {
                col = col.child(render_vertical_children(
                    key,
                    container_id,
                    "col",
                    gap_val,
                    filter_by.clone(),
                    *reorderable,
                    on_reorder,
                    active_list_sig,
                    ctx,
                    ch_sig,
                ));
            }
            apply_reactive_style_and_visibility(
                wrap_rect(col, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Canvas {
            common,
            width,
            height,
            drag,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let mut canvas = view()
                .relative()
                .min_w(px(0.0))
                .overflow_hidden()
                .window_drag(ctx.pinned && *drag);
            if let Some(w) = width {
                canvas = canvas.w(px(*w));
            } else if !in_row && common.rect.is_none() {
                canvas = canvas.w_full();
            }
            if let Some(h) = height {
                canvas = canvas.h(px(*h));
            }
            if let Some(nid) = &common.id {
                canvas = canvas.test_id(&format!("card-node-{nid}"));
            }
            if let Some(ch_sig) = ctx.session.children_sig(ctx.view_id, key) {
                let ctx_c = ctx.clone();
                canvas = canvas.child(each(
                    ch_sig,
                    |k| *k,
                    move |k_sig, _idx_sig| {
                        render_node_by_key(k_sig.get_untracked(), &ctx_c, false, None)
                    },
                ));
            }
            apply_reactive_style_and_visibility(
                wrap_rect(canvas, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Scroll {
            common,
            direction,
            height,
            max_height,
            gap,
            align,
            scrollbar,
            filter_by,
            keyboard_nav,
            reorderable,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let is_horizontal = direction
                .as_deref()
                .is_some_and(|d| d.eq_ignore_ascii_case("horizontal"));
            let gap_val = gap_px(gap.as_deref());
            let mut inner = view().gap(px(gap_val));
            if is_horizontal {
                inner = inner.flex_row();
                inner = match align.as_deref() {
                    Some("start") => inner.items_start(),
                    Some("end") => inner.items_end(),
                    _ => inner.items_center(),
                };
            } else {
                inner = inner.w_full().min_w(px(0.0));
                if let Some(a) = align.as_deref() {
                    inner = match a {
                        "center" => inner.items_center(),
                        "end" => inner.items_end(),
                        _ => inner.items_start(),
                    };
                }
            }
            let active_list_sig = (*keyboard_nav)
                .then(|| ctx.session.active_list_key_sig(ctx.view_id, key))
                .flatten();
            let on_reorder = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("reorder"));
            let container_id = common.id.clone().unwrap_or_default();
            if let Some(ch_sig) = ctx.session.children_sig(ctx.view_id, key) {
                if is_horizontal {
                    let ctx_c = ctx.clone();
                    if let Some(fb) = filter_by.clone()
                        && let Some((_, _, _, _, _, form_rev_sig)) =
                            ctx.session.root_signals(ctx.view_id)
                    {
                        let sess_f = ctx.session.clone();
                        let vid_f = ctx.view_id;
                        let filtered_memo = computed(move || {
                            let _ = ch_sig.get();
                            let _ = form_rev_sig.get();
                            sess_f.sync_active_list_key_after_filter(vid_f, key);
                            sess_f.filtered_children(vid_f, key, Some(&fb))
                        });
                        inner = inner.child(each(
                            filtered_memo,
                            |k| *k,
                            move |k_sig, _idx_sig| {
                                render_node_by_key(
                                    k_sig.get_untracked(),
                                    &ctx_c,
                                    true,
                                    active_list_sig,
                                )
                            },
                        ));
                    } else {
                        inner = inner.child(each(
                            ch_sig,
                            |k| *k,
                            move |k_sig, _idx_sig| {
                                render_node_by_key(
                                    k_sig.get_untracked(),
                                    &ctx_c,
                                    true,
                                    active_list_sig,
                                )
                            },
                        ));
                    }
                } else {
                    inner = inner.child(render_vertical_children(
                        key,
                        container_id,
                        "scroll",
                        gap_val,
                        filter_by.clone(),
                        *reorderable,
                        on_reorder,
                        active_list_sig,
                        ctx,
                        ch_sig,
                    ));
                }
            }

            let el_ref = ctx.session.elem_ref(ctx.view_id, key);
            let sess_sc = ctx.session.clone();
            let vid_sc = ctx.view_id;
            let mut sc = scroll()
                .element_ref(&el_ref)
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex_shrink_1()
                .on_scroll(move |ev: &ScrollEvent| {
                    let at_bottom =
                        ev.offset.y.0 + ev.size.height.0 >= ev.content_size.height.0 - 24.0;
                    sess_sc.set_scroll_at_bottom(vid_sc, key, at_bottom);
                });
            if is_horizontal {
                sc = sc.horizontal();
            }
            if !in_row && common.rect.is_none() {
                sc = sc.w_full();
            }
            if let Some(h) = height {
                sc = sc.h(px(*h));
            }
            if let Some(mh) = max_height {
                sc = sc.max_h(px(*mh));
            }
            if scrollbar
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("hidden"))
            {
                sc = sc.scrollbar(nsh_core::ScrollbarSetting::Hidden);
            }
            if let Some(nid) = &common.id {
                sc = sc.test_id(&format!("card-node-{nid}"));
            }
            let mut outer = view()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex_shrink_1()
                .child(sc.child(inner));
            if !in_row && common.rect.is_none() {
                outer = outer.w_full();
            }
            apply_reactive_style_and_visibility(
                wrap_rect(outer, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Group {
            common,
            title,
            icon: ic_name,
            collapsible,
            collapsed: default_collapsed,
            status,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let sec_id = common.id.clone().unwrap_or_else(|| title.clone());
            let folded_sig = ctx
                .session
                .collapsed_sig(ctx.view_id, key)
                .unwrap_or_else(|| signal(*default_collapsed));
            let node_sig_hdr = ctx.session.node_sig(ctx.view_id, key);
            let is_folded = move || folded_sig.get();
            let is_folded_chev = move || folded_sig.get();
            let on_toggle_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("toggle"));
            let ctx_tog = ctx.clone();
            let sec_id_ev = sec_id.clone();

            let mut header_left = view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_1()
                .min_w(px(0.0));
            if let Some(icn) = ic_name.as_deref() {
                header_left = header_left.child(render_icon_or_svg(
                    icn,
                    13.5,
                    AdaptiveColor::rgb(0x6E6E73, 0x98989D),
                ));
            }
            let title_fallback = title.clone();
            let status_fallback = status.clone();
            let node_sig_t = node_sig_hdr;
            let node_sig_s = node_sig_hdr;
            header_left = header_left
                .child(
                    text(move || {
                        node_sig_t
                            .and_then(|s| s.try_get())
                            .and_then(|n| match n {
                                CardNode::Group { title, .. } => Some(SharedString::from(title)),
                                _ => None,
                            })
                            .unwrap_or_else(|| SharedString::from(title_fallback.clone()))
                    })
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(AdaptiveColor::rgb(0x3A3A3C, 0xE5E5EA))
                    .number_of_lines(1),
                )
                .child(dynamic(move || {
                    let st_val = node_sig_s
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            CardNode::Group { status, .. } => Some(status),
                            _ => None,
                        })
                        .unwrap_or_else(|| status_fallback.clone());
                    match st_val.as_deref() {
                        Some("loading") => text(SharedString::from("…"))
                            .text_size(px(12.0))
                            .text_color(move || theme().primary)
                            .into_element(),
                        Some("error") => view()
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded_full()
                            .bg(AdaptiveColor::rgb(0xFF3B30, 0xFF453A))
                            .into_element(),
                        _ => view().into_element(),
                    }
                }));

            let mut header_row = view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(7.0))
                .child(header_left);
            if *collapsible {
                let mut chev_btn = button()
                    .w(px(22.0))
                    .h(px(22.0))
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0))
                    .hover(|s| {
                        s.bg(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.06),
                            rgb(0xFFFFFF).opacity(0.10),
                        ))
                    })
                    .on_press(move || {
                        let next_folded = !folded_sig.get_untracked();
                        ctx_tog
                            .session
                            .set_collapsed(ctx_tog.view_id, key, next_folded);
                        if let Some(spec) = &on_toggle_spec {
                            ctx_tog.dispatch_spec(
                                spec,
                                "toggle",
                                "group",
                                &sec_id_ev,
                                Some(Value::Bool(next_folded)),
                                false,
                            );
                        }
                    })
                    .child(dynamic(move || {
                        let ic = if is_folded_chev() {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        };
                        icon(ic, 13.0, 1.9, text_muted).into_element()
                    }));
                if let Some(nid) = &common.id {
                    chev_btn = chev_btn.test_id(&format!("card-section-toggle-{nid}"));
                }
                header_row = header_row.child(chev_btn);
            }

            let ch_sig_opt = ctx.session.children_sig(ctx.view_id, key);
            let ctx_body = ctx.clone();
            let body_wrap = if *collapsible {
                view().w_full().min_w(px(0.0)).child(when(
                    move || !is_folded(),
                    move || {
                        let mut body_col = view()
                            .w_full()
                            .min_w(px(0.0))
                            .px(px(10.0))
                            .pb(px(10.0))
                            .gap(px(6.0));
                        if let Some(ch_sig) = ch_sig_opt {
                            let ctx_c = ctx_body.clone();
                            body_col = body_col.child(each(
                                ch_sig,
                                |k| *k,
                                move |k_sig, _idx_sig| {
                                    render_node_by_key(k_sig.get_untracked(), &ctx_c, false, None)
                                },
                            ));
                        }
                        body_col
                    },
                ))
            } else {
                let mut body_col = view()
                    .w_full()
                    .min_w(px(0.0))
                    .px(px(10.0))
                    .pb(px(10.0))
                    .gap(px(6.0));
                if let Some(ch_sig) = ch_sig_opt {
                    let ctx_c = ctx.clone();
                    body_col = body_col.child(each(
                        ch_sig,
                        |k| *k,
                        move |k_sig, _idx_sig| {
                            render_node_by_key(k_sig.get_untracked(), &ctx_c, false, None)
                        },
                    ));
                }
                body_col
            };

            let mut card_box = view()
                .w_full()
                .min_w(px(0.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.08),
                    rgb(0xFFFFFF).opacity(0.11),
                ))
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.025),
                    rgb(0xFFFFFF).opacity(0.045),
                ))
                .overflow_hidden()
                .child(header_row)
                .child(body_wrap);
            if let Some(nid) = &common.id {
                card_box = card_box.test_id(&format!("card-section-{nid}"));
            }
            apply_reactive_style_and_visibility(
                wrap_rect(card_box, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Tabs {
            common,
            variant,
            tabs,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let id = common.id.clone().unwrap_or_default();
            let is_underline = variant
                .as_deref()
                .is_some_and(|v| v.eq_ignore_ascii_case("underline"));
            let active_idx_sig = ctx
                .session
                .active_tab_sig(ctx.view_id, key)
                .unwrap_or_else(|| signal(0usize));
            let node_sig_tabs = ctx.session.node_sig(ctx.view_id, key);
            let change_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("change"));
            let right_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("rightClick"));
            let ctx_chg = ctx.clone();
            let ctx_rc = ctx.clone();
            let tid_rc = id.clone();

            let mut tab_bar = if is_underline {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .border_b_1()
                    .border_color(move || theme().border)
            } else {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .p(px(2.0))
                    .rounded(px(8.0))
                    .bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.06),
                        rgb(0x000000).opacity(0.28),
                    ))
            };

            for (tab_idx, tab) in tabs.iter().enumerate() {
                let tab_id = tab.id.clone();
                let tab_id_press = tab.id.clone();
                let tid_cb = id.clone();
                let chg_spec = change_spec.clone();
                let ctx_btn = ctx_chg.clone();
                let fallback_label = tab.label.clone();

                let dis_init = tab.disabled;
                let ns_tabs = node_sig_opt;
                let mut btn = button()
                    .test_id(&format!("card-tab-{id}-{tab_id}"))
                    .disabled(move || {
                        ns_tabs
                            .and_then(|s| s.try_get())
                            .and_then(|n| match n {
                                CardNode::Tabs { tabs, .. } => {
                                    tabs.get(tab_idx).map(|t| t.disabled)
                                }
                                _ => None,
                            })
                            .unwrap_or(dis_init)
                    })
                    .disabled_style(|s| s.opacity(0.4))
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .on_press(move || {
                        let prev = active_idx_sig.get_untracked();
                        ctx_btn
                            .session
                            .set_active_tab(ctx_btn.view_id, key, tab_idx);
                        if prev != tab_idx
                            && let Some(spec) = &chg_spec
                        {
                            ctx_btn.dispatch_spec(
                                spec,
                                "change",
                                "tabs",
                                &tid_cb,
                                Some(Value::String(tab_id_press.clone())),
                                false,
                            );
                        }
                    });

                if is_underline {
                    btn = btn
                        .relative()
                        .px(px(10.0))
                        .pt(px(5.0))
                        .pb(px(6.0))
                        .rounded(px(5.0))
                        .hover(|s| {
                            s.bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.04),
                                rgb(0xFFFFFF).opacity(0.06),
                            ))
                        });
                } else {
                    btn = btn
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(26.0))
                        .px(px(8.0))
                        .rounded(px(6.5))
                        .hover(move |hs| {
                            hs.bg(move || {
                                if active_idx_sig.get() == tab_idx {
                                    AdaptiveColor::new(rgb(0xFFFFFF), rgb(0x3A3A3C))
                                } else {
                                    AdaptiveColor::new(
                                        rgb(0x000000).opacity(0.04),
                                        rgb(0xFFFFFF).opacity(0.07),
                                    )
                                }
                            })
                        })
                        .style_with(move |s| {
                            if active_idx_sig.get() == tab_idx {
                                s.bg(AdaptiveColor::new(rgb(0xFFFFFF), rgb(0x3A3A3C)))
                                    .border_1()
                                    .border_color(AdaptiveColor::new(
                                        rgb(0x000000).opacity(0.06),
                                        rgb(0xFFFFFF).opacity(0.12),
                                    ))
                            } else {
                                s
                            }
                        });
                }

                if let Some(icn) = tab.icon.as_deref() {
                    let ic_name = icn.to_owned();
                    btn = btn.child(dynamic(move || {
                        let color = if active_idx_sig.get() == tab_idx {
                            AdaptiveColor::rgb(0x1D1D1F, 0xF5F5F7)
                        } else {
                            AdaptiveColor::rgb(0x6E6E73, 0x98989D)
                        };
                        render_icon_or_svg(&ic_name, 13.0, color)
                    }));
                }
                btn = btn.child(
                    text(move || {
                        node_sig_tabs
                            .and_then(|s| s.try_get())
                            .and_then(|n| match n {
                                CardNode::Tabs { tabs, .. } => tabs
                                    .get(tab_idx)
                                    .map(|t| SharedString::from(t.label.clone())),
                                _ => None,
                            })
                            .unwrap_or_else(|| SharedString::from(fallback_label.clone()))
                    })
                    .text_size(px(12.0))
                    .number_of_lines(1)
                    .truncate()
                    .style_with(move |s| {
                        let is_act = active_idx_sig.get() == tab_idx;
                        s.font_weight(if is_act {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_act {
                            text_primary()
                        } else {
                            text_muted()
                        })
                    }),
                );
                if is_underline {
                    btn = btn.child(when(
                        move || active_idx_sig.get() == tab_idx,
                        move || {
                            view()
                                .absolute()
                                .left(px(8.0))
                                .right(px(8.0))
                                .bottom(px(0.0))
                                .h(px(2.0))
                                .rounded_full()
                                .bg(move || theme().primary)
                        },
                    ));
                }
                tab_bar = tab_bar.child(btn);
            }

            let mut panels = view().w_full().min_w(px(0.0));
            for tab_idx in 0..tabs.len() {
                if let Some(ch_sig) = ctx.session.tab_children_sig(ctx.view_id, key, tab_idx) {
                    let ctx_p = ctx.clone();
                    let panel = view()
                        .w_full()
                        .min_w(px(0.0))
                        .gap(px(6.0))
                        .style_with(move |s| {
                            if active_idx_sig.get() == tab_idx {
                                s
                            } else {
                                s.hidden()
                            }
                        })
                        .child(each(
                            ch_sig,
                            |k| *k,
                            move |k_sig, _idx_sig| {
                                render_node_by_key(k_sig.get_untracked(), &ctx_p, false, None)
                            },
                        ));
                    panels = panels.child(panel);
                }
            }

            let mut wrap = view()
                .test_id(&format!("card-tabs-{id}"))
                .min_w(px(0.0))
                .gap(px(8.0))
                .child(tab_bar)
                .child(panels);
            if !in_row && common.rect.is_none() {
                wrap = wrap.w_full();
            }
            if let Some(r_spec) = right_spec {
                wrap = wrap.on_context_menu(move |_: &ContextMenuEvent| {
                    ctx_rc.dispatch_spec(&r_spec, "rightClick", "tabs", &tid_rc, None, false);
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

#[derive(Clone)]
struct ReorderDragState {
    dragging_key: Signal<Option<NodeKey>>,
    drag_from_idx: Signal<Option<usize>>,
    target_idx: Signal<Option<usize>>,
    drag_dy: Signal<f32>,
    drag_step_px: Signal<f32>,
    row_heights: Rc<RefCell<HashMap<NodeKey, f32>>>,
}

/// Computes `(target_idx, clamped_dy, step_px)` for pointer-following vertical reorder.
fn compute_drag_metrics(
    keys: &[NodeKey],
    start_idx: usize,
    dy: f32,
    gap_val: f32,
    heights: &HashMap<NodeKey, f32>,
) -> (usize, f32, f32) {
    if keys.is_empty() || start_idx >= keys.len() {
        return (0, 0.0, 36.0 + gap_val);
    }
    let mut y = 0.0_f32;
    let mut tops = Vec::with_capacity(keys.len());
    let mut hs = Vec::with_capacity(keys.len());
    let mut centers = Vec::with_capacity(keys.len());
    for k in keys {
        let h = heights.get(k).copied().unwrap_or(36.0).max(8.0);
        tops.push(y);
        hs.push(h);
        centers.push(y + h * 0.5);
        y += h + gap_val;
    }
    let total_h = (y - gap_val).max(0.0);
    let y_start = tops[start_idx];
    let h_start = hs[start_idx];
    let step_px = h_start + gap_val;
    let min_dy = -y_start;
    let max_dy = (total_h - h_start - y_start).max(0.0);
    let clamped_dy = dy.clamp(min_dy, max_dy);
    let drag_center = centers[start_idx] + clamped_dy;
    let slot = centers
        .iter()
        .filter(|&&c| c < drag_center)
        .count()
        .min(keys.len());
    let target_idx = if slot > start_idx { slot - 1 } else { slot };
    (target_idx, clamped_dy, step_px)
}

#[allow(clippy::too_many_arguments)]
fn render_vertical_children(
    container_key: NodeKey,
    container_id: String,
    component_name: &'static str,
    gap_val: f32,
    filter_by: Option<String>,
    reorderable: bool,
    on_reorder: Option<CardActionSpec>,
    active_list_sig: Option<Signal<Option<NodeKey>>>,
    ctx: &ViewCtx,
    ch_sig: Signal<Vec<NodeKey>>,
) -> AnyElement {
    let ctx_c = ctx.clone();
    let filter_key = filter_by.clone();
    let list_source: Option<Memo<Vec<NodeKey>>> = if let Some(fb) = filter_by
        && let Some((_, _, _, _, _, form_rev_sig)) = ctx.session.root_signals(ctx.view_id)
    {
        let sess_f = ctx.session.clone();
        let vid_f = ctx.view_id;
        Some(computed(move || {
            let _ = ch_sig.get();
            let _ = form_rev_sig.get();
            sess_f.sync_active_list_key_after_filter(vid_f, container_key);
            sess_f.filtered_children(vid_f, container_key, Some(&fb))
        }))
    } else {
        None
    };

    if !reorderable {
        return if let Some(filtered_memo) = list_source {
            each(
                filtered_memo,
                |k| *k,
                move |k_sig, _idx_sig| {
                    render_node_by_key(k_sig.get_untracked(), &ctx_c, false, active_list_sig)
                },
            )
            .into_element()
        } else {
            each(
                ch_sig,
                |k| *k,
                move |k_sig, _idx_sig| {
                    render_node_by_key(k_sig.get_untracked(), &ctx_c, false, active_list_sig)
                },
            )
            .into_element()
        };
    }

    let drag_state = ReorderDragState {
        dragging_key: signal(None),
        drag_from_idx: signal(None),
        target_idx: signal(None),
        drag_dy: signal(0.0),
        drag_step_px: signal(36.0 + gap_val),
        row_heights: Rc::new(RefCell::new(HashMap::new())),
    };

    let render_row = move |k_sig: ReadSignal<NodeKey>, idx_sig: ReadSignal<usize>| {
        let child_key = k_sig.get_untracked();
        let child_id = ctx_c.session.node_id(ctx_c.view_id, child_key);
        let drag_dy_offset: Stored<f32> = stored(0.0);

        let filter_chk = filter_key.clone();
        let sess_flt = ctx_c.session.clone();
        let vid_flt = ctx_c.view_id;
        let ds_g = drag_state.clone();
        let ds_m = drag_state.clone();
        let ds_r = drag_state.clone();
        let ds_t = drag_state.clone();
        let ds_cl = drag_state.clone();
        let ds_vis = drag_state.clone();
        cleanup(move || {
            if untracked(|| ds_cl.dragging_key.try_get()).flatten() == Some(child_key) {
                let _ = ds_cl.dragging_key.try_set(None);
                let _ = ds_cl.drag_from_idx.try_set(None);
                let _ = ds_cl.target_idx.try_set(None);
                let _ = ds_cl.drag_dy.try_set(0.0);
            }
        });
        let ds_z = drag_state.clone();
        let ds_dur = drag_state.clone();
        let ds_ty = drag_state.clone();
        let ds_sc = drag_state.clone();
        let heights_layout = Rc::clone(&drag_state.row_heights);

        let ctx_r = ctx_c.clone();
        let cid_r = container_id.clone();
        let on_reorder_r = on_reorder.clone();

        let mut row = view()
            .relative()
            .w_full()
            .min_w(px(0.0))
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(4.0))
            .py(px(2.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(0x000000).opacity(0.0))
            .z_index(move || {
                if ds_z.dragging_key.get() == Some(child_key) {
                    100
                } else {
                    0
                }
            })
            .transition_transform()
            .duration(move || {
                let dk = ds_dur.dragging_key.get();
                if dk.is_none() || dk == Some(child_key) {
                    0.0_f32
                } else {
                    150.0_f32
                }
            })
            .translate_y(move || {
                let dk = ds_ty.dragging_key.get();
                if dk == Some(child_key) {
                    return DefiniteLength::from(px(ds_ty.drag_dy.get()));
                }
                if dk.is_some()
                    && let (Some(from_i), Some(to_i)) =
                        (ds_ty.drag_from_idx.get(), ds_ty.target_idx.get())
                {
                    let my_i = idx_sig.get();
                    let step = ds_ty.drag_step_px.get();
                    if from_i < to_i && my_i > from_i && my_i <= to_i {
                        return DefiniteLength::from(px(-step));
                    }
                    if to_i < from_i && my_i >= to_i && my_i < from_i {
                        return DefiniteLength::from(px(step));
                    }
                }
                DefiniteLength::from(px(0.0))
            })
            .scale(move || {
                if ds_sc.dragging_key.get() == Some(child_key) {
                    1.015_f32
                } else {
                    1.0_f32
                }
            })
            .hover(|s| {
                s.bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.03),
                    rgb(0xFFFFFF).opacity(0.05),
                ))
            })
            .style_with(move |s| {
                if ds_vis.dragging_key.get() == Some(child_key) {
                    s.bg(move || theme().card)
                        .border_1()
                        .border_color(move || theme().primary.opacity(0.35))
                        .shadow_md()
                } else {
                    s
                }
            })
            .on_layout(move |ev: &Bounds<Points>| {
                heights_layout
                    .borrow_mut()
                    .insert(child_key, ev.size.height.0);
            })
            .claim_touches(
                TouchClaim::on_move()
                    .capture()
                    .ask(move |req: &ClaimRequest| {
                        let filtering = filter_chk.as_deref().is_some_and(|fb| {
                            !sess_flt.form_value_str(vid_flt, fb).trim().is_empty()
                        });
                        if filtering {
                            return;
                        }
                        let dy = req.event.gesture.delta.y.0.abs();
                        let dx = req.event.gesture.delta.x.0.abs();
                        if dy > 3.0 && dy >= dx {
                            let _ = drag_dy_offset.try_with(|v| *v = req.event.gesture.delta.y.0);
                            req.claim();
                        }
                    }),
            )
            .on_responder_grant(move |ev: &ResponderEvent| {
                if ev.gesture.delta.y.0.abs() > 0.1 {
                    let _ = drag_dy_offset.try_with(|v| *v = 0.0);
                }
                let Some(start_idx) = untracked(|| idx_sig.try_get()) else {
                    return;
                };
                let step_px = ds_g
                    .row_heights
                    .borrow()
                    .get(&child_key)
                    .copied()
                    .unwrap_or(36.0)
                    .max(8.0)
                    + gap_val;
                let _ = ds_g.drag_from_idx.try_set(Some(start_idx));
                let _ = ds_g.target_idx.try_set(Some(start_idx));
                let _ = ds_g.drag_dy.try_set(0.0);
                let _ = ds_g.drag_step_px.try_set(step_px);
                let _ = ds_g.dragging_key.try_set(Some(child_key));
            })
            .on_responder_move(move |ev: &ResponderEvent| {
                let Some(start_idx) = untracked(|| idx_sig.try_get()) else {
                    return;
                };
                let scale = crate::ui::surface::ui_scale().max(0.5);
                let raw_dy =
                    (ev.gesture.delta.y.0 + drag_dy_offset.try_with(|v| *v).unwrap_or(0.0)) / scale;
                let Some(keys) = untracked(|| ch_sig.try_get()) else {
                    return;
                };
                let (next_target, clamped_dy, step_px) = {
                    let heights = ds_m.row_heights.borrow();
                    compute_drag_metrics(&keys, start_idx, raw_dy, gap_val, &heights)
                };
                let _ = ds_m.drag_dy.try_set(clamped_dy);
                let _ = ds_m.drag_step_px.try_set(step_px);
                if untracked(|| ds_m.target_idx.try_get()).flatten() != Some(next_target) {
                    let _ = ds_m.target_idx.try_set(Some(next_target));
                }
            })
            .on_responder_release(move |_: &ResponderEvent| {
                let _ = drag_dy_offset.try_with(|v| *v = 0.0);
                let start_idx_opt = untracked(|| idx_sig.try_get());
                let to_idx_opt = untracked(|| ds_r.target_idx.try_get()).flatten();
                let _ = ds_r.dragging_key.try_set(None);
                let _ = ds_r.drag_from_idx.try_set(None);
                let _ = ds_r.target_idx.try_set(None);
                let _ = ds_r.drag_dy.try_set(0.0);
                if let (Some(start_idx), Some(to_idx)) = (start_idx_opt, to_idx_opt)
                    && to_idx != start_idx
                    && let Some((moved_id, order)) = ctx_r.session.reorder_container_child(
                        ctx_r.view_id,
                        container_key,
                        start_idx,
                        to_idx,
                    )
                    && let Some(spec) = &on_reorder_r
                {
                    let payload = json!({
                        "itemId": moved_id,
                        "fromIndex": start_idx,
                        "toIndex": to_idx,
                        "order": order,
                    });
                    ctx_r.dispatch_spec(
                        spec,
                        "reorder",
                        component_name,
                        &cid_r,
                        Some(payload),
                        false,
                    );
                }
            })
            .on_responder_terminate(move |_: &ResponderEvent| {
                let _ = drag_dy_offset.try_with(|v| *v = 0.0);
                let _ = ds_t.dragging_key.try_set(None);
                let _ = ds_t.drag_from_idx.try_set(None);
                let _ = ds_t.target_idx.try_set(None);
                let _ = ds_t.drag_dy.try_set(0.0);
            })
            .child(
                view()
                    .w(px(16.0))
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .child(icon(IconName::Grip, 13.0, 1.8, text_muted)),
            )
            .child(view().flex_1().min_w(px(0.0)).child(render_node_by_key(
                child_key,
                &ctx_c,
                false,
                active_list_sig,
            )));

        if let Some(cid) = child_id {
            row = row.test_id(&format!("card-reorder-item-{cid}"));
        }
        row
    };

    if let Some(filtered_memo) = list_source {
        each(filtered_memo, |k| *k, render_row).into_element()
    } else {
        each(ch_sig, |k| *k, render_row).into_element()
    }
}
