//! Display primitive renderers: `listItem`, `text`, `markdown`, `icon`, `image`,
//! `progress` (determinate & indeterminate), `divider`, and `spacer`.

use mioclip_exec::{
    media::{ResolvedImage, fetch_and_cache_remote_image, peek_cached_remote_image},
    ui::{CardNode, NodeKey},
};
use nsh_base::{MarkdownOptions, TextViewLinks, button, text_view, theme};
use nsh_core::{element::ImageSrc, prelude::*};

use crate::ui::{
    icons::{IconName, icon},
    surface::{text_muted, text_primary},
    ui_engine::{
        interaction::ViewCtx,
        style::{
            apply_reactive_style_and_visibility, font_weight_token, render_icon_or_svg,
            resolve_card_color, resolve_node_style, text_size_px, tone_color, wrap_rect,
        },
    },
};

pub(crate) fn render_display_node(
    key: NodeKey,
    node: &CardNode,
    ctx: &ViewCtx,
    in_row: bool,
    active_list_sig: Option<Signal<Option<NodeKey>>>,
) -> View {
    let meta = ctx.session.view_meta_snapshot(ctx.view_id);
    let node_sig_opt = ctx.session.node_sig(ctx.view_id, key);
    let meta_sig_opt = ctx
        .session
        .root_signals(ctx.view_id)
        .map(|(_, _, _, m, _, _)| m);
    let init_vis = node.visibility();

    match node {
        CardNode::ListItem {
            common,
            title,
            subtitle,
            icon: ic_name,
            trailing,
            selected,
            disabled,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let press_spec = ctx.session.resolve_action_ref(ctx.view_id, on.get("press"));
            let right_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("rightClick"));
            let item_id = common.id.clone().unwrap_or_default();
            let item_id_r = item_id.clone();
            let ctx_p = ctx.clone();
            let ctx_r = ctx.clone();
            let is_selected_init = *selected;
            let selected_bg =
                AdaptiveColor::new(rgb(0x007AFF).opacity(0.11), rgb(0x0A84FF).opacity(0.20));
            let active_bg =
                AdaptiveColor::new(rgb(0x000000).opacity(0.08), rgb(0xFFFFFF).opacity(0.14));
            let hover_bg =
                AdaptiveColor::new(rgb(0x000000).opacity(0.05), rgb(0xFFFFFF).opacity(0.08));

            let ns_title = node_sig_opt;
            let ns_sub = node_sig_opt;
            let ns_trail = node_sig_opt;
            let ns_sel = node_sig_opt;
            let title_fb = title.clone();
            let sub_fb = subtitle.clone();
            let trail_fb = trailing.clone();

            let mut mid_col = view().flex_1().min_w(px(0.0)).gap(px(1.5)).child(
                text(move || {
                    ns_title
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            CardNode::ListItem { title, .. } => Some(SharedString::from(title)),
                            _ => None,
                        })
                        .unwrap_or_else(|| SharedString::from(title_fb.clone()))
                })
                .text_size(px(st.as_ref().and_then(|s| s.font_size).unwrap_or(13.0)))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_primary)
                .number_of_lines(1)
                .truncate(),
            );
            let sub_has = {
                let fb = sub_fb.clone();
                move || {
                    ns_sub
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            CardNode::ListItem { subtitle, .. } => {
                                Some(subtitle.is_some_and(|x| !x.is_empty()))
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| fb.as_deref().is_some_and(|x| !x.is_empty()))
                }
            };
            mid_col = mid_col.child(when(sub_has, move || {
                let fb = sub_fb.clone();
                text(move || {
                    ns_sub
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            CardNode::ListItem { subtitle, .. } => subtitle.map(SharedString::from),
                            _ => None,
                        })
                        .or_else(|| fb.clone().map(SharedString::from))
                        .unwrap_or_else(|| SharedString::from(""))
                })
                .text_size(px(11.5))
                .text_color(text_muted)
                .number_of_lines(1)
                .truncate()
            }));

            let icon_el = ic_name.as_deref().map(|icn| {
                let ic_color = if is_selected_init {
                    AdaptiveColor::rgb(0x007AFF, 0x0A84FF)
                } else {
                    AdaptiveColor::rgb(0x6E6E73, 0x98989D)
                };
                view()
                    .flex_shrink_0()
                    .child(render_icon_or_svg(icn, 15.0, ic_color))
            });
            let trail_has = {
                let fb = trail_fb.clone();
                move || {
                    ns_trail
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            CardNode::ListItem { trailing, .. } => {
                                Some(trailing.is_some_and(|x| !x.is_empty()))
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| fb.as_deref().is_some_and(|x| !x.is_empty()))
                }
            };
            let trailing_el = Some(when(trail_has, move || {
                let fb = trail_fb.clone();
                text(move || {
                    ns_trail
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            CardNode::ListItem { trailing, .. } => trailing.map(SharedString::from),
                            _ => None,
                        })
                        .or_else(|| fb.clone().map(SharedString::from))
                        .unwrap_or_else(|| SharedString::from(""))
                })
                .flex_shrink_0()
                .text_size(px(11.5))
                .text_color(text_muted)
                .number_of_lines(1)
            }));

            // Separate `selected` (business state) from `activeKey` (keyboard nav highlight).
            let check_el = when(
                move || {
                    ns_sel
                        .and_then(|s| s.try_get())
                        .and_then(|n| match n {
                            CardNode::ListItem { selected, .. } => Some(selected),
                            _ => None,
                        })
                        .unwrap_or(is_selected_init)
                },
                move || icon(IconName::Check, 13.0, 2.0, move || theme().primary),
            );

            let mut row_el = if let Some(p_spec) = press_spec {
                let mut btn = button()
                    .w_full()
                    .min_w(px(0.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .disabled({
                        let dis_init = *disabled;
                        move || {
                            ns_sel
                                .and_then(|sg| sg.try_get())
                                .and_then(|n| match n {
                                    CardNode::ListItem { disabled, .. } => Some(disabled),
                                    _ => None,
                                })
                                .unwrap_or(dis_init)
                        }
                    })
                    .disabled_style(|s| s.opacity(0.45))
                    .hover(move |s| s.bg(hover_bg))
                    .style_with(move |s| {
                        let is_act = active_list_sig.is_some_and(|sig| sig.get() == Some(key));
                        let is_sel = ns_sel
                            .and_then(|sg| sg.try_get())
                            .and_then(|n| match n {
                                CardNode::ListItem { selected, .. } => Some(selected),
                                _ => None,
                            })
                            .unwrap_or(is_selected_init);
                        if is_act {
                            s.bg(active_bg)
                        } else if is_sel {
                            s.bg(selected_bg)
                        } else {
                            s
                        }
                    })
                    .on_press(move || {
                        ctx_p.dispatch_spec(&p_spec, "press", "listItem", &item_id, None, false);
                    });
                if let Some(el) = icon_el {
                    btn = btn.child(el);
                }
                btn = btn.child(mid_col);
                if let Some(el) = trailing_el {
                    btn = btn.child(el);
                }
                btn = btn.child(check_el);
                if let Some(nid) = &common.id {
                    btn = btn.test_id(&format!("card-list-item-{nid}"));
                }
                view().w_full().min_w(px(0.0)).child(btn)
            } else {
                let mut v = view()
                    .w_full()
                    .min_w(px(0.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .style_with(move |s| {
                        let is_act = active_list_sig.is_some_and(|sig| sig.get() == Some(key));
                        let is_sel = ns_sel
                            .and_then(|sg| sg.try_get())
                            .and_then(|n| match n {
                                CardNode::ListItem { selected, .. } => Some(selected),
                                _ => None,
                            })
                            .unwrap_or(is_selected_init);
                        if is_act {
                            s.bg(active_bg)
                        } else if is_sel {
                            s.bg(selected_bg)
                        } else {
                            s
                        }
                    });
                if *disabled {
                    v = v.opacity(0.45);
                }
                if let Some(el) = icon_el {
                    v = v.child(el);
                }
                v = v.child(mid_col);
                if let Some(el) = trailing_el {
                    v = v.child(el);
                }
                v = v.child(check_el);
                if let Some(nid) = &common.id {
                    v = v.test_id(&format!("card-list-item-{nid}"));
                }
                v
            };

            if let Some(r_spec) = right_spec {
                row_el = row_el.on_context_menu(move |_: &ContextMenuEvent| {
                    ctx_r.dispatch_spec(&r_spec, "rightClick", "listItem", &item_id_r, None, false);
                });
            }
            apply_reactive_style_and_visibility(
                wrap_rect(row_el, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Text {
            common,
            text: content,
            tone,
            size,
            weight,
            mono,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let is_mono = st.as_ref().and_then(|s| s.mono).unwrap_or(*mono);
            let content_fb = content.clone();
            let tone_fb = tone.clone();
            let size_fb = size.clone();
            let weight_fb = weight.clone();
            let st_fb = st.clone();
            let ns_txt = node_sig_opt;
            let ns_sty = node_sig_opt;
            let ms_sty = meta_sig_opt;
            let mut t = text(move || {
                ns_txt
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        CardNode::Text { text, .. } => Some(SharedString::from(text)),
                        _ => None,
                    })
                    .unwrap_or_else(|| SharedString::from(content_fb.clone()))
            })
            .min_w(px(0.0))
            .style_with(move |s| {
                let (cur_tone, cur_size, cur_weight, cur_st) = if let Some(ns) = ns_sty
                    && let Some(CardNode::Text {
                        common,
                        tone,
                        size,
                        weight,
                        ..
                    }) = ns.try_get()
                {
                    let resolved = if let Some(ms) = ms_sty
                        && let Some(m) = ms.try_get()
                    {
                        resolve_node_style(&m, &common.style)
                    } else {
                        match common.style {
                            Some(mioclip_exec::card::StyleRef::Inline(st)) => Some(*st),
                            _ => None,
                        }
                    };
                    (tone, size, weight, resolved)
                } else {
                    (
                        tone_fb.clone(),
                        size_fb.clone(),
                        weight_fb.clone(),
                        st_fb.clone(),
                    )
                };
                let fsize = cur_st
                    .as_ref()
                    .and_then(|st| st.font_size)
                    .unwrap_or_else(|| text_size_px(cur_size.as_deref()));
                let fweight = cur_st
                    .as_ref()
                    .and_then(|st| st.font_weight.as_deref())
                    .map(|w| font_weight_token(Some(w)))
                    .unwrap_or_else(|| font_weight_token(cur_weight.as_deref()));
                let color = cur_st
                    .as_ref()
                    .and_then(|st| st.color.as_ref())
                    .and_then(resolve_card_color)
                    .unwrap_or_else(|| tone_color(cur_tone.as_deref()));
                s.text_size(px(fsize))
                    .font_weight(fweight)
                    .text_color(color)
            });
            if is_mono {
                t = t.font_family("monospace");
            }
            if let Some(ml) = st.as_ref().and_then(|s| s.max_lines) {
                t = t.number_of_lines(ml);
            } else if st.as_ref().and_then(|s| s.wrap) == Some(false) {
                t = t.number_of_lines(1).truncate();
            }
            let mut text_wrap = view().min_w(px(0.0));
            if let Some(nid) = &common.id {
                text_wrap = text_wrap.test_id(&format!("card-node-{nid}"));
            }
            if !in_row && common.rect.is_none() {
                text_wrap = text_wrap.w_full();
            }
            apply_reactive_style_and_visibility(
                wrap_rect(text_wrap.child(t), common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Markdown {
            common,
            text: content,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let md_opts = MarkdownOptions {
                math: false,
                html: false,
                alerts: true,
                links: true,
                images: false,
                frontmatter: false,
                mdx: false,
                preserve_line_breaks: true,
                streaming: true,
            };
            let content_fb = content.clone();
            let ns_md = node_sig_opt;
            let nid_opt = common.id.clone();
            let md_el = dynamic(move || {
                let text_val = ns_md
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        CardNode::Markdown { text, .. } => Some(text),
                        _ => None,
                    })
                    .unwrap_or_else(|| content_fb.clone());
                let mut md = text_view()
                    .w_full()
                    .min_w(px(0.0))
                    .markdown(SharedString::from(text_val))
                    .options(md_opts)
                    .selectable(true)
                    .links(TextViewLinks::Open);
                if let Some(nid) = &nid_opt {
                    md = md.test_id(&format!("card-node-{nid}"));
                }
                md.into_element()
            });
            let mut md_wrap = view().min_w(px(0.0));
            if !in_row && common.rect.is_none() {
                md_wrap = md_wrap.w_full();
            }
            apply_reactive_style_and_visibility(
                wrap_rect(md_wrap.child(md_el), common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Icon {
            common,
            name,
            size,
            tone,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let color = st
                .as_ref()
                .and_then(|s| s.color.as_ref())
                .and_then(resolve_card_color)
                .unwrap_or_else(|| tone_color(tone.as_deref()));
            let mut wrap = view().child(render_icon_or_svg(name, size.unwrap_or(14.5), color));
            if let Some(nid) = &common.id {
                wrap = wrap.test_id(&format!("card-node-{nid}"));
            }
            apply_reactive_style_and_visibility(
                wrap_rect(wrap, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Image {
            common,
            svg: img_svg,
            data_uri,
            file_path,
            remote_url,
            width,
            height,
            fit,
            on,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let init_svg = img_svg.clone();
            let init_uri = data_uri.clone();
            let init_path = file_path.clone();
            let init_remote = remote_url.clone();
            let init_w = *width;
            let init_h = *height;
            let init_fit = fit.clone();
            let ns_img = node_sig_opt;

            let media = dynamic(move || {
                let (cur_svg, cur_uri, cur_path, cur_remote, cur_w, cur_h, cur_fit) =
                    if let Some(ns) = ns_img
                        && let Some(CardNode::Image {
                            svg,
                            data_uri,
                            file_path,
                            remote_url,
                            width,
                            height,
                            fit,
                            ..
                        }) = ns.try_get()
                    {
                        (svg, data_uri, file_path, remote_url, width, height, fit)
                    } else {
                        (
                            init_svg.clone(),
                            init_uri.clone(),
                            init_path.clone(),
                            init_remote.clone(),
                            init_w,
                            init_h,
                            init_fit.clone(),
                        )
                    };
                let (w, h) = match (cur_w, cur_h) {
                    (Some(w), Some(h)) => (w, h),
                    (Some(w), None) => (w, w),
                    (None, Some(h)) => (h, h),
                    (None, None) => (180.0, 180.0),
                };
                let resize_mode = if cur_fit
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("cover"))
                {
                    ResizeMode::Cover
                } else {
                    ResizeMode::Contain
                };
                if let Some(markup) = cur_svg {
                    svg(ImageSrc::svg_markup(&markup))
                        .w(px(w))
                        .h(px(h))
                        .into_element()
                } else if let Some(p) = cur_path {
                    image(ImageSrc::from(SharedString::from(p)))
                        .w(px(w))
                        .h(px(h))
                        .object_fit(resize_mode)
                        .into_element()
                } else if let Some(uri) = cur_uri {
                    image(ImageSrc::from(SharedString::from(uri)))
                        .w(px(w))
                        .h(px(h))
                        .object_fit(resize_mode)
                        .into_element()
                } else if let Some(url) = cur_remote {
                    let cached = peek_cached_remote_image(&url);
                    let remote_sig = signal(cached.clone());
                    if cached.is_none() {
                        let url_fetch = url.clone();
                        let (tx, rx) = async_channel::bounded(1);
                        std::thread::spawn(move || {
                            if let Ok(resolved) = fetch_and_cache_remote_image(&url_fetch) {
                                let _ = tx.send_blocking(resolved);
                            }
                        });
                        spawn(async move {
                            if let Ok(resolved) = rx.recv().await {
                                let _ = remote_sig.try_set(Some(resolved));
                            }
                        });
                    }
                    dynamic(move || match remote_sig.get() {
                        Some(ResolvedImage::Svg(markup)) => svg(ImageSrc::svg_markup(&markup))
                            .w(px(w))
                            .h(px(h))
                            .into_element(),
                        Some(ResolvedImage::FilePath(p)) => {
                            image(ImageSrc::from(SharedString::from(p)))
                                .w(px(w))
                                .h(px(h))
                                .object_fit(resize_mode)
                                .into_element()
                        }
                        Some(ResolvedImage::DataUri(uri)) => {
                            image(ImageSrc::from(SharedString::from(uri)))
                                .w(px(w))
                                .h(px(h))
                                .object_fit(resize_mode)
                                .into_element()
                        }
                        None => view()
                            .w(px(w))
                            .h(px(h))
                            .rounded(px(6.0))
                            .bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.05),
                                rgb(0xFFFFFF).opacity(0.07),
                            ))
                            .into_element(),
                    })
                    .into_element()
                } else {
                    view().into_element()
                }
            });
            let press_spec = ctx.session.resolve_action_ref(ctx.view_id, on.get("press"));
            let right_spec = ctx
                .session
                .resolve_action_ref(ctx.view_id, on.get("rightClick"));
            let img_id = common.id.clone().unwrap_or_default();
            let img_id_r = img_id.clone();
            let ctx_p = ctx.clone();
            let ctx_r = ctx.clone();
            let mut wrap = view().child(media);
            if let Some(p_spec) = press_spec {
                wrap = wrap.on_press(move || {
                    ctx_p.dispatch_spec(&p_spec, "press", "image", &img_id, None, false);
                });
            }
            if let Some(r_spec) = right_spec {
                wrap = wrap.on_context_menu(move |_: &ContextMenuEvent| {
                    ctx_r.dispatch_spec(&r_spec, "rightClick", "image", &img_id_r, None, false);
                });
            }
            if let Some(nid) = &common.id {
                wrap = wrap.test_id(&format!("card-node-{nid}"));
            }
            apply_reactive_style_and_visibility(
                wrap_rect(wrap, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Progress {
            common,
            value: init_val,
            label: init_lbl,
            tone: init_tone,
            ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let ns_val = node_sig_opt;
            let ns_lbl = node_sig_opt;
            let ns_tone = node_sig_opt;
            let init_v = *init_val;
            let init_l = init_lbl.clone();
            let init_t = init_tone.clone();

            let label_row = dynamic(move || {
                let lbl = ns_lbl
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        CardNode::Progress { label, .. } => Some(label),
                        _ => None,
                    })
                    .unwrap_or_else(|| init_l.clone());
                let Some(lbl_txt) = lbl.filter(|s| !s.is_empty()) else {
                    return view().into_element();
                };
                text(SharedString::from(lbl_txt))
                    .text_size(px(11.5))
                    .text_color(text_muted)
                    .number_of_lines(1)
                    .into_element()
            });

            let bar = dynamic(move || {
                let v = ns_val
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        CardNode::Progress { value, .. } => Some(value),
                        _ => None,
                    })
                    .unwrap_or(init_v);
                let tone = ns_tone
                    .and_then(|s| s.try_get())
                    .and_then(|n| match n {
                        CardNode::Progress { tone, .. } => Some(tone),
                        _ => None,
                    })
                    .unwrap_or_else(|| init_t.clone());
                let fill_color = tone_color(tone.as_deref().or(Some("primary")));
                let track = view()
                    .w_full()
                    .h(px(6.0))
                    .flex_row()
                    .rounded_full()
                    .overflow_hidden()
                    .bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.08),
                        rgb(0xFFFFFF).opacity(0.12),
                    ));
                match v {
                    Some(frac) => {
                        let clamped = frac.clamp(0.0, 1.0);
                        track
                            .child(
                                view()
                                    .h_full()
                                    .flex_grow(clamped)
                                    .rounded_full()
                                    .bg(fill_color),
                            )
                            .child(view().h_full().flex_grow((1.0 - clamped).max(0.0)))
                            .into_element()
                    }
                    None => track
                        .child(view().h_full().flex_grow(0.24))
                        .child(
                            view()
                                .h_full()
                                .flex_grow(0.36)
                                .rounded_full()
                                .bg(fill_color)
                                .opacity(0.78),
                        )
                        .child(view().h_full().flex_grow(0.40))
                        .into_element(),
                }
            });

            let mut wrap = view()
                .w_full()
                .min_w(px(0.0))
                .gap(px(4.0))
                .child(label_row)
                .child(bar);
            if let Some(nid) = &common.id {
                wrap = wrap.test_id(&format!("card-progress-{nid}"));
            }
            apply_reactive_style_and_visibility(
                wrap_rect(wrap, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Divider {
            common, vertical, ..
        } => {
            let st = resolve_node_style(&meta, &common.style);
            let mut div = if *vertical {
                view().w(px(1.0)).h(px(18.0)).bg(move || theme().border)
            } else {
                view().w_full().h(px(1.0)).bg(move || theme().border)
            };
            if let Some(nid) = &common.id {
                div = div.test_id(&format!("card-node-{nid}"));
            }
            apply_reactive_style_and_visibility(
                wrap_rect(div, common.rect),
                meta_sig_opt,
                node_sig_opt,
                st,
                init_vis,
            )
        }
        CardNode::Spacer { common, size, .. } => {
            let mut sp = match size {
                Some(px_val) => view().w(px(*px_val)).h(px(*px_val)).flex_shrink_0(),
                None => view().flex_1(),
            };
            if let Some(nid) = &common.id {
                sp = sp.test_id(&format!("card-node-{nid}"));
            }
            apply_reactive_style_and_visibility(sp, meta_sig_opt, node_sig_opt, None, init_vis)
        }
        _ => view(),
    }
}
