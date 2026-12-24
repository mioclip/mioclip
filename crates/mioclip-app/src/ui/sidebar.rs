//! Left navigation sidebar.

use std::rc::Rc;

use nsh_base::theme;
use nsh_core::{
    element::{ImageSrc, desktop::title_bar},
    prelude::*,
};

use crate::i18n::{t, t_owned};
use crate::ui::controls::{apple_switch, update_indicator_dot};
use crate::ui::icons::{IconName, NavGlyph, icon, nav_icon};
use crate::ui::surface::is_frosted_glass;

static APP_ICON_DATA_URI: std::sync::LazyLock<SharedString> = std::sync::LazyLock::new(|| {
    use base64::Engine as _;
    let encoded =
        base64::engine::general_purpose::STANDARD.encode(include_bytes!("../../../../icon.png"));
    SharedString::from(format!("data:image/png;base64,{encoded}"))
});

#[cfg(test)]
pub(crate) fn app_icon_uri() -> &'static str {
    APP_ICON_DATA_URI.as_ref()
}

pub fn app_icon() -> ImageSrc {
    ImageSrc::from(APP_ICON_DATA_URI.clone())
}

pub const MACOS_TRAY_ICON_SVG: &str = include_str!("../../../../assets/tray_macos.svg");

pub fn macos_tray_icon() -> ImageSrc {
    ImageSrc::svg_markup(MACOS_TRAY_ICON_SVG)
}

pub fn tray_icon() -> ImageSrc {
    #[cfg(target_os = "macos")]
    {
        macos_tray_icon()
    }
    #[cfg(not(target_os = "macos"))]
    {
        app_icon()
    }
}

pub const PAGES: [&str; 5] = ["概览", "扩展中心", "规则管理", "使用统计", "常规设置"];
const GLYPHS: [NavGlyph; 5] = [
    NavGlyph::Gauge,
    NavGlyph::Layers,
    NavGlyph::Filter,
    NavGlyph::Chart,
    NavGlyph::Settings,
];

#[allow(clippy::too_many_arguments)]
pub fn sidebar(
    has_update: impl Fn() -> bool + 'static,
    has_ext_update: impl Fn() -> bool + 'static,
    tab: Signal<usize>,
    auto: impl Fn() -> bool + 'static,
    hold: impl Fn() -> bool + 'static,
    ext_count: impl Fn() -> usize + 'static,
    rule_count: impl Fn() -> usize + 'static,
    on_select: impl Fn(usize) + 'static,
    on_toggle: impl Fn(&'static str, bool) + 'static,
) -> View {
    let has_update: Rc<dyn Fn() -> bool> = Rc::new(has_update);
    let has_ext_update: Rc<dyn Fn() -> bool> = Rc::new(has_ext_update);
    let auto_fn: Rc<dyn Fn() -> bool> = Rc::new(auto);
    let hold_fn: Rc<dyn Fn() -> bool> = Rc::new(hold);
    let ext_count_fn: Rc<dyn Fn() -> usize> = Rc::new(ext_count);
    let rule_count_fn: Rc<dyn Fn() -> usize> = Rc::new(rule_count);
    let on_select: Rc<dyn Fn(usize)> = Rc::new(on_select);
    let on_toggle: Rc<dyn Fn(&'static str, bool)> = Rc::new(on_toggle);

    let pill_y = animated_value(tab.get_untracked() as f32 * 39.0);
    let replays: [Signal<u64>; 5] = [signal(0), signal(0), signal(0), signal(0), signal(0)];
    let previous = stored(tab.get_untracked());

    effect(move || {
        let current = tab.get();
        let prev = previous.with(|v| {
            let old = *v;
            *v = current;
            old
        });
        if current == prev {
            return;
        }
        if reduce_motion() {
            pill_y.set(current as f32 * 39.0);
        } else {
            let spring = Spring::from_stiffness(340.0).damping_ratio(0.75);
            let _ = pill_y.spring(current as f32 * 39.0, spring);
        }
    });

    let auto_dot = auto_fn.clone();
    let hold_dot = hold_fn.clone();
    let auto_lbl = auto_fn.clone();
    let hold_lbl = hold_fn.clone();

    let is_active = move || auto_dot() || hold_dot();
    let status_label = move || {
        if auto_lbl() {
            t_owned("正在监听划词")
        } else if hold_lbl() {
            t_owned("仅长按粘贴")
        } else {
            t_owned("自动划词已暂停")
        }
    };

    let mut nav_list = view()
        .relative()
        .flex_1()
        .flex_col()
        .gap_1()
        .min_h(px(0.0))
        .child(
            view()
                .pointer_events(PointerEvents::None)
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .h(px(35.0))
                .rounded(px(9.0))
                .flex_row()
                .items_center()
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.08),
                    rgb(0xFFFFFF).opacity(0.13),
                ))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.03),
                    rgb(0xFFFFFF).opacity(0.05),
                ))
                .bind_translate_y(&pill_y)
                .child(
                    view()
                        .w(px(3.0))
                        .h(px(16.0))
                        .rounded_full()
                        .ml_1()
                        .bg(move || theme().primary),
                ),
        );

    for (index, label) in PAGES.iter().enumerate() {
        let on_sel = on_select.clone();
        let has_upd = has_update.clone();
        let has_ext_upd = has_ext_update.clone();
        let ext_c = ext_count_fn.clone();
        let rule_c = rule_count_fn.clone();
        let replay_sig = replays[index];

        let mut row_view = view()
            .role(AccessibilityRole::Tab)
            .accessible(true)
            .label(move || t_owned(label))
            .on_press(move || {
                if tab.get_untracked() == index && !reduce_motion() {
                    replay_sig.update(|n| *n += 1);
                }
                on_sel(index);
            })
            .h(px(35.0))
            .px_3()
            .rounded(px(9.0))
            .flex_row()
            .items_center()
            .justify_between()
            .hover(move |s| {
                s.bg(move || {
                    if tab.get() != index {
                        AdaptiveColor::new(
                            rgb(0x000000).opacity(0.045),
                            rgb(0xFFFFFF).opacity(0.065),
                        )
                    } else {
                        AdaptiveColor::new(rgb(0x000000).opacity(0.0), rgb(0xFFFFFF).opacity(0.0))
                    }
                })
            })
            .transition_all()
            .duration(150.0)
            .active(|s| if reduce_motion() { s } else { s.scale(0.985) })
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(nav_icon(
                        GLYPHS[index],
                        move || tab.get() == index,
                        replay_sig,
                        move || {
                            let c = if tab.get() == index {
                                theme().primary
                            } else {
                                theme().muted_foreground
                            };
                            color(c)
                        },
                    ))
                    .child(
                        text(move || t_owned(label))
                            .text_size(px(13.0))
                            .text_color(move || theme().foreground)
                            .style_with(move |s| {
                                if tab.get() == index {
                                    s.font_weight(FontWeight::SEMIBOLD)
                                } else {
                                    s.font_weight(FontWeight::MEDIUM)
                                }
                            }),
                    ),
            );

        if index == 4 {
            row_view = row_view.child(when(
                move || has_upd(),
                || {
                    update_indicator_dot(6.0)
                        .test_id("update-dot")
                        .accessible(true)
                        .label(move || t_owned("发现新版本"))
                },
            ));
        } else if index == 1 {
            row_view = row_view.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(when(
                        move || has_ext_upd(),
                        || {
                            update_indicator_dot(6.0)
                                .test_id("ext-update-dot")
                                .accessible(true)
                                .label(move || t_owned("有扩展可更新"))
                        },
                    ))
                    .child(
                        view()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded_full()
                            .bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.07),
                                rgb(0xFFFFFF).opacity(0.13),
                            ))
                            .child(
                                text(move || ext_c().to_string())
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            ),
                    ),
            );
        } else if index == 2 {
            row_view = row_view.child(
                view()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded_full()
                    .bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.07),
                        rgb(0xFFFFFF).opacity(0.13),
                    ))
                    .child(
                        text(move || rule_c().to_string())
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().foreground),
                    ),
            );
        }

        nav_list = nav_list.child(row_view);
    }

    let auto_badge = auto_fn.clone();
    let auto_icon = auto_fn.clone();
    let auto_switch_val = auto_fn.clone();
    let auto_press_val = auto_fn.clone();
    let toggle_auto_row = on_toggle.clone();
    let toggle_auto_sw = on_toggle.clone();

    let hold_badge = hold_fn.clone();
    let hold_icon = hold_fn.clone();
    let hold_switch_val = hold_fn.clone();
    let hold_press_val = hold_fn.clone();
    let toggle_hold_row = on_toggle.clone();
    let toggle_hold_sw = on_toggle.clone();

    let success_color = move || theme().color("success").unwrap_or_else(|| theme().primary);

    view()
        .w(px(214.0))
        .flex_shrink_0()
        .flex_col()
        .child(view().window_drag(true).h(move || {
            if os().is_desktop() {
                px(title_bar().top.0.max(30.0))
            } else {
                px(14.0)
            }
        }))
        .child(
            view()
                .flex_1()
                .flex_col()
                .px_3()
                .pb(px(14.0))
                .min_h(px(0.0))
                .child(
                    view()
                        .flex_col()
                        .items_center()
                        .gap(px(10.0))
                        .px_1()
                        .child(
                            view()
                                .window_drag(true)
                                .w(px(56.0))
                                .h(px(56.0))
                                .rounded(px(15.0))
                                .overflow_hidden()
                                .shadow_md()
                                .child(
                                    image(app_icon())
                                        .w(px(56.0))
                                        .h(px(56.0))
                                        .object_fit(ResizeMode::Cover),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap(px(6.0))
                                .mt(px(2.0))
                                .child(view().w_2().h_2().rounded_full().bg(move || {
                                    if is_active() {
                                        success_color()
                                    } else {
                                        theme().muted_foreground
                                    }
                                }))
                                .child(
                                    text(status_label)
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                )
                .child(view().my_3().mx_1().h(px(1.0)).bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.08),
                    rgb(0xFFFFFF).opacity(0.09),
                )))
                .child(nav_list)
                .child(
                    view()
                        .mt(px(6.0))
                        .mb_2()
                        .mx_1()
                        .h(px(1.0))
                        .bg(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.07),
                            rgb(0xFFFFFF).opacity(0.08),
                        )),
                )
                .child(
                    view()
                        .test_id("sidebar-triggers")
                        .rounded(px(11.0))
                        .px(px(10.0))
                        .py_1()
                        .bg(move || {
                            if is_frosted_glass() {
                                AdaptiveColor::new(
                                    rgb(0xFFFFFF).opacity(0.46),
                                    rgb(0xFFFFFF).opacity(0.08),
                                )
                            } else {
                                AdaptiveColor::new(
                                    rgb(0xFFFFFF).opacity(0.62),
                                    rgb(0xFFFFFF).opacity(0.06),
                                )
                            }
                        })
                        .border_1()
                        .border_color(move || {
                            if is_frosted_glass() {
                                AdaptiveColor::new(
                                    rgb(0xFFFFFF).opacity(0.45),
                                    rgb(0xFFFFFF).opacity(0.12),
                                )
                            } else {
                                AdaptiveColor::new(
                                    rgb(0x000000).opacity(0.055),
                                    rgb(0xFFFFFF).opacity(0.08),
                                )
                            }
                        })
                        .shadow_2xs()
                        .child(
                            view()
                                .h(px(34.0))
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    view()
                                        .flex_1()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .min_w(px(0.0))
                                        .py_1()
                                        .on_press(move || {
                                            toggle_auto_row("auto", !auto_press_val())
                                        })
                                        .child(
                                            view()
                                                .w(px(22.0))
                                                .h(px(22.0))
                                                .rounded(px(6.0))
                                                .items_center()
                                                .justify_center()
                                                .bg(move || {
                                                    if auto_badge() {
                                                        AdaptiveColor::new(
                                                            rgb(0x34C759).opacity(0.14),
                                                            rgb(0x30D158).opacity(0.20),
                                                        )
                                                    } else {
                                                        AdaptiveColor::new(
                                                            rgb(0x000000).opacity(0.045),
                                                            rgb(0xFFFFFF).opacity(0.07),
                                                        )
                                                    }
                                                })
                                                .child(icon(IconName::Zap, 12.5, 1.8, move || {
                                                    if auto_icon() {
                                                        success_color()
                                                    } else {
                                                        theme().muted_foreground
                                                    }
                                                })),
                                        )
                                        .child(
                                            text(|| t_owned("划词弹出"))
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground)
                                                .number_of_lines(1),
                                        ),
                                )
                                .child(apple_switch(
                                    true,
                                    || SharedString::from(t("划词弹出")),
                                    move || auto_switch_val(),
                                    false,
                                    move |v| toggle_auto_sw("auto", v),
                                )),
                        )
                        .child(view().ml(px(30.0)).h(px(1.0)).bg(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.055),
                            rgb(0xFFFFFF).opacity(0.07),
                        )))
                        .child(
                            view()
                                .h(px(34.0))
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    view()
                                        .flex_1()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .min_w(px(0.0))
                                        .py_1()
                                        .on_press(move || {
                                            toggle_hold_row("hold", !hold_press_val())
                                        })
                                        .child(
                                            view()
                                                .w(px(22.0))
                                                .h(px(22.0))
                                                .rounded(px(6.0))
                                                .items_center()
                                                .justify_center()
                                                .bg(move || {
                                                    if hold_badge() {
                                                        AdaptiveColor::new(
                                                            rgb(0x34C759).opacity(0.14),
                                                            rgb(0x30D158).opacity(0.20),
                                                        )
                                                    } else {
                                                        AdaptiveColor::new(
                                                            rgb(0x000000).opacity(0.045),
                                                            rgb(0xFFFFFF).opacity(0.07),
                                                        )
                                                    }
                                                })
                                                .child(icon(
                                                    IconName::Clock,
                                                    12.5,
                                                    1.8,
                                                    move || {
                                                        if hold_icon() {
                                                            success_color()
                                                        } else {
                                                            theme().muted_foreground
                                                        }
                                                    },
                                                )),
                                        )
                                        .child(
                                            text(|| t_owned("长按粘贴"))
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground)
                                                .number_of_lines(1),
                                        ),
                                )
                                .child(apple_switch(
                                    true,
                                    || SharedString::from(t("长按粘贴")),
                                    move || hold_switch_val(),
                                    false,
                                    move |v| toggle_hold_sw("hold", v),
                                )),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::{MACOS_TRAY_ICON_SVG, macos_tray_icon};

    #[test]
    fn macos_tray_svg_parses_and_renders_visible_alpha_pixels() {
        let _ = macos_tray_icon();
        let tree =
            resvg::usvg::Tree::from_str(MACOS_TRAY_ICON_SVG, &resvg::usvg::Options::default())
                .expect("tray_macos.svg should parse");
        let svg_size = tree.size();
        assert!(svg_size.width() > 0.0 && svg_size.height() > 0.0);

        let mut pixmap = tiny_skia::Pixmap::new(36, 36).expect("pixmap");
        let sx = 36.0 / svg_size.width();
        let sy = 36.0 / svg_size.height();
        let transform = tiny_skia::Transform::from_scale(sx, sy);
        resvg::render(&tree, transform, &mut pixmap.as_mut());

        let opaque_pixels = pixmap
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 0)
            .count();
        assert!(
            opaque_pixels > 50,
            "expected visible tray icon pixels, got {opaque_pixels}"
        );
    }
}
