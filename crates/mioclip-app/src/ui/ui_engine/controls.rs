//! Interactive control renderers: `button`, `select`, `toggle`, and `input`.
//!
//! Each input/control binds to `FormState` inside `UiSessionHandle`, tracks
//! focus via `ElementRef` + `on_focus`/`on_blur` (for blur-on-hide and the
//! 7-level IME/keyboard priority chain), and syncs external `PatchNode { value }`
//! updates via `ext_value_rev_sig` without overwriting user edits/selection/IME.

use std::{rc::Rc, time::Duration};

use mioclip_exec::ui::{NodeKey, UiEventPayload, UiNode, sanitize_input_value_with_multiline};
use nsh_base::{
    PopoverEvent, SelectEntry, SelectItem, SliderValue, button, popover, select, slider, theme,
};
use nsh_core::{KeyboardType, element::input, prelude::*};
use serde_json::Value;

use crate::{
    i18n::t_owned,
    ui::{
        controls::{apple_combobox, apple_select, apple_switch, button_tooltip, wrapping_tooltip},
        icons::{IconName, icon},
        surface::{text_muted, text_primary},
        ui_engine::{
            interaction::ViewCtx,
            style::{
                apply_reactive_style_and_visibility, render_icon_or_svg, resolve_node_style,
                resolve_ui_color, wrap_rect,
            },
        },
    },
};

pub(crate) fn render_control_node(
    key: NodeKey,
    node: &UiNode,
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
        UiNode::Button {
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
            let var_init = variant.as_deref().unwrap_or("ghost").to_ascii_lowercase();
            let press_spec = ctx.session.resolve_action_ref(ctx.view_id, on.get("press"));
            let right_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("rightClick"));
            let btn_id = common.id.clone().unwrap_or_default();
            let btn_id_r = btn_id.clone();
            let ctx_press = ctx.clone();
            let ctx_right = ctx.clone();
            let ns_btn = node_sig_opt;
            let dis_init = *disabled;
            let lbl_init = label.clone();
            let custom_color = st
                .as_ref()
                .and_then(|s| s.color.as_ref())
                .and_then(resolve_ui_color);
            let read_variant = {
                let vi = var_init.clone();
                move || {
                    ns_btn
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            UiNode::Button { variant, .. } => {
                                Some(variant.as_deref().unwrap_or("ghost").to_ascii_lowercase())
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| vi.clone())
                }
            };
            let rv_fg = read_variant.clone();
            let icon_color = move || match rv_fg().as_str() {
                "primary" | "danger" | "destructive" => AdaptiveColor::from(rgb(0xFFFFFF)),
                _ => custom_color.unwrap_or_else(|| AdaptiveColor::rgb(0x1D1D1F, 0xF5F5F7)),
            };
            let el_ref = ctx.session.elem_ref(ctx.view_id, key);

            let mut btn = button()
                .element_ref(&el_ref)
                .disabled(move || {
                    ns_btn
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            UiNode::Button { disabled, .. } => Some(disabled),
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
                    mioclip_core::diag_log::info(
                        "ui-engine",
                        &format!(
                            "button press (id={}, view={}, has_spec={})",
                            btn_id,
                            ctx_press.view_id.0,
                            press_spec.is_some()
                        ),
                    );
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
                let tip_str = SharedString::from(tip.clone());
                let el = if tip.contains('\n') || tip.chars().count() > 28 {
                    wrapping_tooltip(tip_str)
                } else {
                    button_tooltip(tip_str)
                };
                btn = btn.tooltip(el);
            }
            if let Some(nid) = &common.id {
                btn = btn.test_id(&format!("card-btn-{nid}"));
            }
            let rv_bg = read_variant.clone();
            let rv_hov = read_variant;
            btn = btn
                .style_with(move |s| match rv_bg().as_str() {
                    "primary" => s.bg(move || theme().primary),
                    "danger" | "destructive" => s.bg(move || theme().destructive),
                    "secondary" => s
                        .border_1()
                        .border_color(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.10),
                            rgb(0xFFFFFF).opacity(0.13),
                        ))
                        .bg(AdaptiveColor::new(
                            rgb(0xFFFFFF).opacity(0.82),
                            rgb(0xFFFFFF).opacity(0.08),
                        )),
                    _ => s,
                })
                .hover(move |s| match rv_hov().as_str() {
                    "primary" | "danger" | "destructive" => s.opacity(0.90),
                    "secondary" => s.bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.06),
                        rgb(0xFFFFFF).opacity(0.14),
                    )),
                    _ => s.bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.07),
                        rgb(0xFFFFFF).opacity(0.12),
                    )),
                })
                .active(|s| s.opacity(0.80));
            if let Some(icn) = ic_name.clone() {
                btn = btn.child(render_icon_or_svg(&icn, 14.0, icon_color.clone()));
            }
            if label.is_some() {
                btn = btn.child(
                    text(move || {
                        ns_btn
                            .and_then(|s| s.try_get())
                            .and_then(|n| match n {
                                UiNode::Button { label, .. } => Some(label.map(SharedString::from)),
                                _ => None,
                            })
                            .unwrap_or_else(|| lbl_init.clone().map(SharedString::from))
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
        UiNode::Menu {
            common,
            label,
            icon: ic_name,
            tooltip,
            variant,
            placement,
            align,
            width,
            disabled,
            items,
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let default_var = if label.is_some() {
                "secondary"
            } else {
                "ghost"
            };
            let var_kind = variant
                .as_deref()
                .unwrap_or(default_var)
                .to_ascii_lowercase();
            let placement_mode = placement.as_deref().unwrap_or("auto").to_ascii_lowercase();
            let init_placement = if placement_mode == "top" {
                Placement::Top
            } else {
                Placement::Bottom
            };
            let align_val = match align.as_deref().map(str::to_ascii_lowercase).as_deref() {
                Some("start") => Align::Start,
                Some("center") => Align::Center,
                Some("end") => Align::End,
                _ => {
                    if label.is_none() {
                        Align::End
                    } else {
                        Align::Start
                    }
                }
            };
            let popup_w = width.unwrap_or(196.0).clamp(120.0, 360.0);
            let open = signal(false);
            let pop_placement = signal(init_placement);
            let max_list_h = signal(280.0_f32);
            let ns_menu = node_sig_opt;
            let dis_init = *disabled;
            let var_init = var_kind.clone();
            let def_var_str = default_var;
            if let Some(ns_watch) = ns_menu {
                effect(move || {
                    if let Some(UiNode::Menu {
                        disabled, common, ..
                    }) = ns_watch.try_get()
                        && (disabled || !common.hidden.is_visible())
                        && untracked(|| open.try_get()).unwrap_or(false)
                    {
                        let _ = open.try_set(false);
                    }
                });
            }
            let custom_menu_color = st
                .as_ref()
                .and_then(|s| s.color.as_ref())
                .and_then(resolve_ui_color);
            let read_variant: Rc<dyn Fn() -> String> = Rc::new(move || {
                ns_menu
                    .and_then(|sig| sig.try_get())
                    .and_then(|n| match n {
                        UiNode::Menu { variant, .. } => variant.map(|v| v.to_ascii_lowercase()),
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        if ns_menu.is_some() {
                            def_var_str.to_owned()
                        } else {
                            var_init.clone()
                        }
                    })
            });
            let rv_fg = read_variant.clone();
            let icon_color: Rc<dyn Fn() -> AdaptiveColor> =
                Rc::new(move || match rv_fg().as_str() {
                    "primary" | "danger" | "destructive" => AdaptiveColor::from(rgb(0xFFFFFF)),
                    _ => {
                        custom_menu_color.unwrap_or_else(|| AdaptiveColor::rgb(0x1D1D1F, 0xF5F5F7))
                    }
                });
            let el_ref = ctx.session.elem_ref(ctx.view_id, key);
            let lbl_init = label.clone();
            let items_init = items.clone();
            let menu_id = common.id.clone().unwrap_or_default();

            let mut trigger_btn = button()
                .element_ref(&el_ref)
                .disabled(move || {
                    ns_menu
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            UiNode::Menu { disabled, .. } => Some(disabled),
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
                .disabled_style(|s| s.opacity(0.4));
            if let Some(tip) = tooltip {
                let tip_str = SharedString::from(tip.clone());
                let el = if tip.contains('\n') || tip.chars().count() > 28 {
                    wrapping_tooltip(tip_str)
                } else {
                    button_tooltip(tip_str)
                };
                trigger_btn = trigger_btn.tooltip(el);
            }
            if let Some(nid) = &common.id {
                trigger_btn = trigger_btn.test_id(&format!("card-menu-{nid}"));
            }
            let rv_bg = read_variant.clone();
            let rv_hov = read_variant;
            trigger_btn = trigger_btn
                .style_with(move |s| match rv_bg().as_str() {
                    "primary" => s.bg(move || theme().primary),
                    "danger" | "destructive" => s.bg(move || theme().destructive),
                    "secondary" => s
                        .border_1()
                        .border_color(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.10),
                            rgb(0xFFFFFF).opacity(0.13),
                        ))
                        .bg(AdaptiveColor::new(
                            rgb(0xFFFFFF).opacity(0.82),
                            rgb(0xFFFFFF).opacity(0.08),
                        )),
                    _ => s,
                })
                .hover(move |s| match rv_hov().as_str() {
                    "primary" | "danger" | "destructive" => s.opacity(0.90),
                    "secondary" => s.bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.06),
                        rgb(0xFFFFFF).opacity(0.14),
                    )),
                    _ => s.bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.07),
                        rgb(0xFFFFFF).opacity(0.12),
                    )),
                })
                .active(|a| a.opacity(0.80));
            if let Some(icn) = ic_name.clone() {
                let ic_col = icon_color.clone();
                trigger_btn =
                    trigger_btn.child(dynamic(move || render_icon_or_svg(&icn, 14.0, ic_col())));
            } else if label.is_none() {
                let ic_col = icon_color.clone();
                trigger_btn = trigger_btn.child(dynamic(move || {
                    icon(IconName::MoreHorizontal, 15.0, 1.85, ic_col())
                }));
            }
            if label.is_some() {
                let chev = if placement_mode == "top" {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                };
                let txt_col = icon_color.clone();
                let ch_col = icon_color.clone();
                trigger_btn = trigger_btn
                    .child(
                        text(move || {
                            ns_menu
                                .and_then(|s| s.try_get())
                                .and_then(|n| match n {
                                    UiNode::Menu { label, .. } => {
                                        Some(label.map(SharedString::from))
                                    }
                                    _ => None,
                                })
                                .unwrap_or_else(|| lbl_init.clone().map(SharedString::from))
                                .unwrap_or_else(|| SharedString::from(""))
                        })
                        .text_size(px(st.as_ref().and_then(|s| s.font_size).unwrap_or(12.0)))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || txt_col())
                        .number_of_lines(1),
                    )
                    .child(dynamic(move || icon(chev, 11.0, 2.0, ch_col())));
            }

            let ctx_items = ctx.clone();
            let menu_id_items = menu_id.clone();
            let items_fallback = items_init.clone();
            let menu_content = dynamic(move || {
                let cur_items = ns_menu
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        UiNode::Menu { items, .. } => Some(items),
                        _ => None,
                    })
                    .unwrap_or_else(|| items_fallback.clone());
                let mut col = view().gap(px(1.0));
                for (idx, item) in cur_items.into_iter().enumerate() {
                    if item.divider {
                        col = col.child(view().h(px(1.0)).mx(px(6.0)).my(px(3.0)).bg(
                            AdaptiveColor::new(
                                rgb(0x000000).opacity(0.08),
                                rgb(0xFFFFFF).opacity(0.10),
                            ),
                        ));
                        continue;
                    }
                    let press_spec = ctx_items
                        .session
                        .resolve_action_ref(ctx_items.view_id, item.on.get("press"));
                    let is_danger = item.tone.as_deref().is_some_and(|t| {
                        t.eq_ignore_ascii_case("danger") || t.eq_ignore_ascii_case("destructive")
                    });
                    let item_color = if is_danger {
                        AdaptiveColor::rgb(0xD93025, 0xFF453A)
                    } else {
                        text_primary()
                    };
                    let ctx_it = ctx_items.clone();
                    let mid = menu_id_items.clone();
                    let mut row_btn = button()
                        .w_full()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .disabled(item.disabled)
                        .disabled_style(|s| s.opacity(0.4))
                        .hover(|s| s.bg(move || theme().muted))
                        .active(|s| s.opacity(0.8))
                        .on_press(move || {
                            let _ = open.try_set(false);
                            if let Some(spec) = &press_spec {
                                ctx_it.dispatch_spec(spec, "press", "menu", &mid, None, false);
                            }
                        });
                    if !menu_id_items.is_empty() {
                        let suffix = item.id.clone().unwrap_or_else(|| idx.to_string());
                        row_btn =
                            row_btn.test_id(&format!("card-menu-item-{menu_id_items}-{suffix}"));
                    } else if let Some(iid) = &item.id {
                        row_btn = row_btn.test_id(&format!("card-menu-item-{iid}"));
                    }
                    if let Some(icn) = item.icon.as_deref() {
                        row_btn = row_btn.child(render_icon_or_svg(icn, 14.0, item_color));
                    }
                    row_btn = row_btn.child(
                        text(item.label)
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(item_color)
                            .number_of_lines(1)
                            .truncate(),
                    );
                    if let Some(sc) = item.shortcut.as_deref().filter(|s| !s.trim().is_empty()) {
                        row_btn = row_btn.child(
                            text(SharedString::from(sc.to_owned()))
                                .flex_shrink_0()
                                .text_size(px(11.0))
                                .text_color(text_muted())
                                .number_of_lines(1),
                        );
                    }
                    col = col.child(row_btn);
                }
                col
            });

            let pmode_pos = placement_mode.clone();
            let items_count_fallback = items_init.len();
            let pop = popover()
                .open(move || Some(open.get()))
                .on_open_change(move |ev: &PopoverEvent| {
                    if let PopoverEvent::OpenChange(next, _) = ev {
                        if *next {
                            let _ = pop_placement.try_set(init_placement);
                            let _ = max_list_h.try_set(280.0);
                        }
                        let _ = open.try_set(*next);
                    }
                })
                .on_position(move |ev: &PopoverEvent| {
                    if let PopoverEvent::Position(placed, bounds, _avail) = ev {
                        let Some(cur_max_h) = untracked(|| max_list_h.try_get()) else {
                            return;
                        };
                        let win_h = untracked(|| window().height.0);
                        let item_count = ns_menu
                            .and_then(|s| untracked(|| s.try_get()))
                            .and_then(|n| match n {
                                UiNode::Menu { items, .. } => Some(items.len()),
                                _ => None,
                            })
                            .unwrap_or(items_count_fallback);
                        let est_h = (item_count as f32 * 32.0 + 14.0).clamp(72.0, 280.0);
                        let room_below = (win_h - bounds.origin.y.0 - 12.0).max(0.0);
                        let room_above = (bounds.origin.y.0 - 36.0 - 12.0).max(0.0);
                        if pmode_pos == "auto" {
                            if *placed == Placement::Bottom {
                                if room_below < est_h && room_above > room_below {
                                    let _ = pop_placement.try_set(Placement::Top);
                                    let h = (room_above - 8.0).clamp(96.0, 280.0);
                                    if (h - cur_max_h).abs() > 1.0 {
                                        let _ = max_list_h.try_set(h);
                                    }
                                } else {
                                    let h = (room_below - 8.0).clamp(96.0, 280.0);
                                    if (h - cur_max_h).abs() > 1.0 {
                                        let _ = max_list_h.try_set(h);
                                    }
                                }
                            } else {
                                let h = (bounds.bottom().0 - 16.0).clamp(96.0, 280.0);
                                if (h - cur_max_h).abs() > 1.0 {
                                    let _ = max_list_h.try_set(h);
                                }
                            }
                        } else if pmode_pos == "top" {
                            let h = (bounds.bottom().0 - 16.0).clamp(96.0, 280.0);
                            if (h - cur_max_h).abs() > 1.0 {
                                let _ = max_list_h.try_set(h);
                            }
                        } else {
                            let h = (room_below - 8.0).clamp(96.0, 280.0);
                            if (h - cur_max_h).abs() > 1.0 {
                                let _ = max_list_h.try_set(h);
                            }
                        }
                    }
                })
                .placement(move || pop_placement.get())
                .align(align_val)
                .offset(px(4.0))
                .margin(px(8.0))
                .close_on_escape(true)
                .close_on_press_outside(true)
                .popup_style(move |s| {
                    s.w(px(popup_w))
                        .p(px(5.0))
                        .rounded(px(10.0))
                        .bg(move || theme().popover)
                        .border_1()
                        .border_color(move || theme().border)
                        .shadow_lg()
                        .overflow_hidden()
                })
                .trigger(trigger_btn)
                .child(
                    scroll()
                        .max_h(move || px(max_list_h.get()))
                        .child(menu_content),
                );

            apply_reactive_style_and_visibility(
                wrap_rect(view().child(pop), common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        UiNode::Select {
            common,
            value: default_value,
            placeholder,
            variant,
            options,
            searchable,
            clearable,
            empty_text,
            disabled,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let id = common.id.clone().unwrap_or_default();
            let is_searchable = *searchable;
            let is_clearable = *clearable;
            let is_ghost = !is_searchable
                && variant
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("ghost"));
            let ph_init = placeholder.clone();
            let empty_init = empty_text
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| t_owned("No matches").to_string());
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
                .unwrap_or_else(|| t_owned("Select").to_string());
            let opts_sig = computed({
                let init_opts = options.clone();
                move || {
                    node_sig_opt
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            UiNode::Select { options, .. } => Some(options),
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
                    sess.form_value_str_opt(vid, &sid)
                        .unwrap_or_else(|| df.clone())
                }
            };

            let st_dyn = st.clone();
            let dis_init = *disabled;
            let ns_sel = node_sig_opt;
            let ctrl = dynamic(move || {
                let items: Vec<SelectItem> = opts_sig
                    .get()
                    .into_iter()
                    .map(|o| {
                        let mut item = SelectItem::new(
                            SharedString::from(o.value),
                            SharedString::from(o.label),
                        );
                        if let Some(g) = o.group.filter(|s| !s.trim().is_empty()) {
                            item = item.group(SharedString::from(g));
                        }
                        if !o.keywords.is_empty() {
                            item = item.keywords(
                                o.keywords
                                    .into_iter()
                                    .map(SharedString::from)
                                    .collect::<Vec<_>>(),
                            );
                        }
                        item
                    })
                    .collect();
                let is_disabled = ns_sel
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        UiNode::Select { disabled, .. } => Some(disabled),
                        _ => None,
                    })
                    .unwrap_or(dis_init);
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
                                        false,
                                    );
                                } else {
                                    let ev = UiEventPayload {
                                        event: "change".to_owned(),
                                        component: "select".to_owned(),
                                        id: sel_id_cb.clone(),
                                        action: None,
                                        payload: None,
                                        value: Some(Value::String(v.to_owned())),
                                        values: ctx_chg.session.form_values_snapshot(ctx_chg.view_id),
                                        state: ctx_chg.session.view_state_snapshot(ctx_chg.view_id),
                                        text: ctx_chg.source_text.clone(),
                                        window_pinned: ctx_chg.pinned,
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
                                .max_h(px(280.0))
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
                } else if is_searchable {
                    let ph_c = ph_init.clone().map(SharedString::from);
                    let empty_c = SharedString::from(empty_init.clone());
                    apple_combobox(
                        items,
                        move || SharedString::from(rv_dyn()),
                        ph_c,
                        empty_c,
                        SharedString::from(a11y_c),
                        is_disabled,
                        is_clearable,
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
                                    false,
                                );
                            } else {
                                let ev = UiEventPayload {
                                    event: "change".to_owned(),
                                    component: "select".to_owned(),
                                    id: sel_id_cb.clone(),
                                    action: None,
                                    payload: None,
                                    value: Some(Value::String(next.to_owned())),
                                    values: ctx_chg.session.form_values_snapshot(ctx_chg.view_id),
                                    state: ctx_chg.session.view_state_snapshot(ctx_chg.view_id),
                                    text: ctx_chg.source_text.clone(),
                                    window_pinned: ctx_chg.pinned,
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
                                    false,
                                );
                            } else {
                                let ev = UiEventPayload {
                                    event: "change".to_owned(),
                                    component: "select".to_owned(),
                                    id: sel_id_cb.clone(),
                                    action: None,
                                    payload: None,
                                    value: Some(Value::String(next.to_owned())),
                                    values: ctx_chg.session.form_values_snapshot(ctx_chg.view_id),
                                    state: ctx_chg.session.view_state_snapshot(ctx_chg.view_id),
                                    text: ctx_chg.source_text.clone(),
                                    window_pinned: ctx_chg.pinned,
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
        UiNode::Toggle {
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
            let lbl_init = label.clone().unwrap_or_default();
            let dis_init = *disabled;
            let ns_tg = node_sig_opt;
            let read_lbl = {
                let lf = lbl_init.clone();
                move || {
                    ns_tg
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            UiNode::Toggle { label, .. } => {
                                Some(SharedString::from(label.unwrap_or_default()))
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| SharedString::from(lf.clone()))
                }
            };
            let read_dis = move || {
                ns_tg
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        UiNode::Toggle { disabled, .. } => Some(disabled),
                        _ => None,
                    })
                    .unwrap_or(dis_init)
            };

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
                        false,
                    );
                } else {
                    let ev = UiEventPayload {
                        event: "change".to_owned(),
                        component: "toggle".to_owned(),
                        id: tid_cb.clone(),
                        action: None,
                        payload: None,
                        value: Some(Value::Bool(next)),
                        values: ctx_chg.session.form_values_snapshot(ctx_chg.view_id),
                        state: ctx_chg.session.view_state_snapshot(ctx_chg.view_id),
                        text: ctx_chg.source_text.clone(),
                        window_pinned: ctx_chg.pinned,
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
                    .disabled(read_dis)
                    .disabled_style(|s| s.opacity(0.45))
                    .h(px(30.0))
                    .px(px(10.0))
                    .rounded_full()
                    .border_1()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.opacity(0.88))
                    .active(|s| s.opacity(0.76))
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
                        text(read_lbl)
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
                let lbl_a11y = read_lbl.clone();
                let lbl_vis = read_lbl;
                let sw = apple_switch(true, lbl_a11y, checked_fn, read_dis, move |next| ot(next));
                let mut row = view()
                    .test_id(&format!("card-toggle-{id}"))
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(sw);
                row = row.child(when(
                    {
                        let l = lbl_vis.clone();
                        move || !l().is_empty()
                    },
                    move || {
                        text(lbl_vis.clone())
                            .text_size(px(12.0))
                            .text_color(text_primary)
                    },
                ));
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
        UiNode::Slider {
            common,
            value: default_value,
            min: init_min,
            max: init_max,
            step: init_step,
            label: init_label,
            unit: init_unit,
            show_value: init_show_value,
            disabled: init_disabled,
            on,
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
            let change_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("change").or_else(|| on.get("input")));
            let ns_sl = node_sig_opt;
            let lbl_fallback = init_label.clone().unwrap_or_default();
            let unit_fallback = init_unit.clone().unwrap_or_default();
            let (min_init, max_init, step_init, sv_init, dis_init, val_init) = (
                *init_min,
                *init_max,
                *init_step,
                *init_show_value,
                *init_disabled,
                *default_value,
            );

            let read_bounds = move || -> (f64, f64, f64) {
                let (mn, mx, stp) = ns_sl
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        UiNode::Slider { min, max, step, .. } => Some((min, max, step)),
                        _ => None,
                    })
                    .unwrap_or((min_init, max_init, step_init));
                let eff_max = if mx >= mn { mx } else { mn };
                let eff_step = stp
                    .filter(|s| s.is_finite() && *s > 0.0)
                    .unwrap_or(if (eff_max - mn) <= 2.0 { 0.05 } else { 1.0 });
                (mn, eff_max, eff_step)
            };
            let read_lbl = {
                let lf = lbl_fallback.clone();
                move || {
                    ns_sl
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            UiNode::Slider { label, .. } => Some(label.unwrap_or_default()),
                            _ => None,
                        })
                        .unwrap_or_else(|| lf.clone())
                }
            };
            let read_unit = {
                let uf = unit_fallback.clone();
                move || {
                    ns_sl
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            UiNode::Slider { unit, .. } => Some(unit.unwrap_or_default()),
                            _ => None,
                        })
                        .unwrap_or_else(|| uf.clone())
                }
            };
            let read_show_val = move || {
                ns_sl
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        UiNode::Slider { show_value, .. } => Some(show_value),
                        _ => None,
                    })
                    .unwrap_or(sv_init)
            };
            let read_dis = move || {
                ns_sl
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        UiNode::Slider { disabled, .. } => Some(disabled),
                        _ => None,
                    })
                    .unwrap_or(dis_init)
            };
            let read_val = {
                let sess = ctx.session.clone();
                let vid = ctx.view_id;
                let tid = id.clone();
                move || {
                    let _ = form_rev_sig.get();
                    let _ = ext_rev_sig.get();
                    let (mn, mx, _) = read_bounds();
                    sess.form_value_f64(vid, &tid, val_init).clamp(mn, mx)
                }
            };
            let format_slider_val = |v: f64, stp: f64, unit: &str| -> SharedString {
                let rounded = (v * 10_000.0).round() / 10_000.0;
                let num_str = if (stp.fract().abs() < 1e-9) && (rounded.fract().abs() < 1e-6) {
                    format!("{:.0}", rounded.round())
                } else {
                    let raw = format!("{rounded:.3}");
                    raw.trim_end_matches('0').trim_end_matches('.').to_owned()
                };
                SharedString::from(format!("{num_str}{unit}"))
            };

            let read_lbl_hdr = read_lbl.clone();
            let read_unit_hdr = read_unit;
            let read_val_txt = read_val.clone();
            let ctx_chg = ctx.clone();
            let tid_cb = id.clone();
            let read_bounds_cb = read_bounds;
            let read_bounds_min = read_bounds;
            let read_bounds_max = read_bounds;
            let read_bounds_step = read_bounds;

            let sl = slider()
                .test_id(&format!("card-slider-{id}"))
                .w_full()
                .min(move || read_bounds_min().0)
                .max(move || read_bounds_max().1)
                .step(move || read_bounds_step().2)
                .disabled(read_dis)
                .value(move || Some(SliderValue::Single(read_val())))
                .accessibility_label(move || SharedString::from(read_lbl()))
                .on_change(move |val: &SliderValue| {
                    let (mn, mx, _stp) = read_bounds_cb();
                    let snapped = ((val.end().clamp(mn, mx)) * 10_000.0).round() / 10_000.0;
                    let num_val = serde_json::json!(snapped);
                    ctx_chg
                        .session
                        .set_form_value(ctx_chg.view_id, &tid_cb, num_val.clone());
                    if let Some(spec) = &change_spec {
                        ctx_chg.dispatch_spec(
                            spec,
                            "change",
                            "slider",
                            &tid_cb,
                            Some(num_val),
                            false,
                        );
                    } else {
                        let ev = UiEventPayload {
                            event: "change".to_owned(),
                            component: "slider".to_owned(),
                            id: tid_cb.clone(),
                            action: None,
                            payload: None,
                            value: Some(num_val),
                            values: ctx_chg.session.form_values_snapshot(ctx_chg.view_id),
                            state: ctx_chg.session.view_state_snapshot(ctx_chg.view_id),
                            text: ctx_chg.source_text.clone(),
                            window_pinned: ctx_chg.pinned,
                        };
                        let view_gen = ctx_chg.session.view_generation(ctx_chg.view_id);
                        (ctx_chg.cbs.on_event_for_view)(
                            ctx_chg.view_id,
                            view_gen,
                            Some(format!("slider:{tid_cb}:change")),
                            ev.clone(),
                        );
                        (ctx_chg.cbs.on_event)(ev);
                    }
                })
                .track_style(|s| s.w_full().h(px(22.0)).px(px(8.0)).justify_center())
                .indicator_style(|s| {
                    s.w_full().h(px(4.0)).rounded_full().bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.16),
                        rgb(0xFFFFFF).opacity(0.18),
                    ))
                })
                .range_style(|s| s.rounded_full().bg(move || theme().primary))
                .thumb_style(move |s| {
                    s.w(px(16.0))
                        .h(px(16.0))
                        .rounded_full()
                        .bg(rgb(0xFFFFFF))
                        .border_1()
                        .border_color(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.14),
                            rgb(0xFFFFFF).opacity(0.24),
                        ))
                });

            let has_header = {
                let l = read_lbl_hdr.clone();
                move || !l().is_empty() || read_show_val()
            };
            let hdr_lbl = read_lbl_hdr;
            let hdr_val = move || {
                let (_, _, stp) = read_bounds();
                format_slider_val(read_val_txt(), stp, &read_unit_hdr())
            };

            let wrap = view()
                .test_id(&format!("card-node-{id}"))
                .w_full()
                .gap(px(2.0))
                .child(when(has_header, move || {
                    let lbl_inner = hdr_lbl.clone();
                    let val_inner = hdr_val.clone();
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            text(move || SharedString::from(lbl_inner()))
                                .text_size(px(12.0))
                                .text_color(text_primary),
                        )
                        .child(when(read_show_val, move || {
                            text(val_inner.clone())
                                .text_size(px(11.5))
                                .text_color(text_muted)
                        }))
                }))
                .child(sl);

            apply_reactive_style_and_visibility(
                wrap_rect(wrap, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        UiNode::Input {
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
            let start_val = ctx
                .session
                .form_value_str_opt(ctx.view_id, &id)
                .unwrap_or_else(|| default_value.clone());
            let local_val = signal((ext_rev_sig.get_untracked(), start_val));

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

            let flex_fill = is_multiline
                && !in_row
                && st.as_ref().and_then(|s| s.flex).is_some_and(|f| f >= 1.0)
                && st.as_ref().and_then(|s| s.height).is_none();
            let auto_grow_multiline = is_multiline
                && !flex_fill
                && st.as_ref().and_then(|s| s.height).is_none()
                && st.as_ref().and_then(|s| s.max_height).is_some();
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
                .min_w(px(0.0));
            if flex_fill {
                inp = inp.h_full().min_h(px(100.0));
            } else if auto_grow_multiline {
                let min_h = st
                    .as_ref()
                    .and_then(|s| s.min_height)
                    .unwrap_or(if is_ghost { 28.0 } else { 30.0 });
                let max_h = st.as_ref().and_then(|s| s.max_height).unwrap_or(inp_h);
                inp = inp.min_h(px(min_h)).max_h(px(max_h));
            } else {
                inp = inp.h(px(inp_h));
            }
            if is_multiline && submit_spec.is_some() {
                inp = inp.submit_behavior(nsh_core::SubmitBehavior::Submit);
            }
            inp = inp
                .px(px(if is_ghost { 2.0 } else { 9.0 }))
                .text_size(px(st
                    .as_ref()
                    .and_then(|s| s.font_size)
                    .unwrap_or(if is_ghost { 14.5 } else { 12.5 })))
                .text_color(text_primary)
                .multiline(is_multiline)
                .masked(is_password && !is_multiline)
                .keyboard_type(kb_type)
                .readonly({
                    let ns_inp = node_sig_opt;
                    let ro_init = *read_only || *disabled;
                    move || {
                        ns_inp
                            .and_then(|s| s.try_get())
                            .and_then(|n| match n {
                                UiNode::Input {
                                    read_only,
                                    disabled,
                                    ..
                                } => Some(read_only || disabled),
                                _ => None,
                            })
                            .unwrap_or(ro_init)
                    }
                })
                .auto_focus(*auto_focus);
            if is_multiline {
                inp = inp.py(px(if is_ghost { 4.0 } else { 7.0 }));
                // Windows RichEdit's `set_value` sends `EM_SETSEL(MAX, -1)`, which
                // scrolls multiline inputs to the bottom on initial mount or external
                // value replacement. Reset caret & viewport to the top whenever the
                // external revision bumps (never on user typing).
                let el_top = el_ref;
                let owner_top = owner;
                effect(move || {
                    let _ = ext_rev_sig.get();
                    el_top.set_selection(0, 0);
                    el_top.scroll_to(point(px(0.0), px(0.0)), false);
                    let el_tick = el_top;
                    owner_top.run(|| {
                        spawn(async move {
                            timer(Duration::from_millis(20)).await;
                            el_tick.set_selection(0, 0);
                            el_tick.scroll_to(point(px(0.0), px(0.0)), false);
                        });
                    });
                });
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
                .value({
                    let sess_v = ctx.session.clone();
                    let vid_v = ctx.view_id;
                    let id_v = id.clone();
                    move || {
                        let ext_rev = ext_rev_sig.get();
                        let (local_rev, local_s) = local_val.get();
                        if ext_rev != local_rev {
                            sess_v.form_value_str(vid_v, &id_v)
                        } else {
                            local_s
                        }
                    }
                })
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
                    let _ = local_val.try_set((
                        untracked(|| ext_rev_sig.try_get()).unwrap_or(0),
                        clean.clone(),
                    ));
                    ctx_chg.session.set_form_value_local(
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
                    let _ = local_val.try_set((
                        untracked(|| ext_rev_sig.try_get()).unwrap_or(0),
                        clean.clone(),
                    ));
                    ctx_sub.session.set_form_value_local(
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
                        .set_focused(ctx_blur.view_id, Some(key), false, false);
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
            if flex_fill {
                wrap = wrap.flex_1().min_h(px(100.0)).w_full();
            } else if in_row && st.as_ref().and_then(|s| s.width).is_none() {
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
