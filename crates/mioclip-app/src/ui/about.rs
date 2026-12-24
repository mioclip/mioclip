//! About page.

use std::rc::Rc;

use nsh_base::{button, theme};
use nsh_core::prelude::*;

use crate::{
    i18n::english,
    ui::{
        controls::button_tooltip,
        icons::{IconName, icon},
        surface::{style_card_surface, text_muted, text_primary},
        update_card::update_card,
    },
    updater::UpdaterController,
};

pub const GITHUB_REPO_URL: &str = "https://github.com/mioclip/mioclip";

pub fn about_page(
    updater: UpdaterController,
    priority: impl Fn() -> String + 'static,
    on_priority: Rc<dyn Fn(&str)>,
) -> impl IntoElement {
    let ver = updater.version_text();

    let hero = style_card_surface(view())
        .p_6()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            view()
                .flex_1()
                .gap_1()
                .child(
                    text("MioClip")
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_primary),
                )
                .child({
                    #[cfg(target_os = "macos")]
                    let os_label = "macOS";
                    #[cfg(target_os = "linux")]
                    let os_label = "Linux";
                    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                    let os_label = "Windows";
                    text(format!("v{ver} · {os_label}"))
                        .text_size(px(13.0))
                        .text_color(text_muted)
                }),
        )
        .child(round_link_btn(
            IconName::Github,
            move || {
                SharedString::from(if english() {
                    "GitHub repository"
                } else {
                    "GitHub 仓库"
                })
            },
            GITHUB_REPO_URL,
        ))
        .child(round_link_btn(
            IconName::Globe,
            move || {
                SharedString::from(if english() {
                    "MioClip website"
                } else {
                    "MioClip 官网"
                })
            },
            "https://mioclip.github.io/",
        ));

    view()
        .gap(px(12.0))
        .child(hero)
        .child(update_card(updater, priority, on_priority))
}

fn round_link_btn(
    icon_name: IconName,
    label: impl Fn() -> SharedString + 'static,
    url: &'static str,
) -> impl IntoElement {
    let label_rc: Rc<dyn Fn() -> SharedString> = Rc::new(label);
    let label_a11y = label_rc.clone();
    let on_press_open = move || {
        let target_url = if matches!(url, "https://mioclip.github.io/") {
            if english() {
                "https://mioclip.github.io/"
            } else {
                "https://mioclip.github.io/zh/"
            }
        } else {
            url
        };
        drop(open_url(target_url));
    };
    button()
        .w_9()
        .h_9()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(move || theme().muted)
        .hover(|s| {
            s.bg(move || {
                theme()
                    .color("sidebar-accent")
                    .unwrap_or_else(|| theme().muted)
            })
        })
        .active(|s| s.opacity(0.70))
        .focus_visible(|s| s.border_1().border_color(move || theme().primary))
        .accessibility_label(move || Some(label_a11y()))
        .tooltip(button_tooltip(move || label_rc()))
        .on_press(on_press_open)
        .child(icon(icon_name, 20.0, 2.0, move || theme().foreground))
}
