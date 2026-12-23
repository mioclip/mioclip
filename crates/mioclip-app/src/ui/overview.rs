//! Overview page.

use std::rc::Rc;

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::{
    backend::{ActionOffer, AppSnapshot, ExtensionItem},
    i18n::{english, t_owned},
    ui::{
        action_bar::{BarMetrics, action_toolbar_preview, collapse_overflow_actions},
        controls::choice,
        extensions::extension_glyph,
        icons::IconName,
        surface::{apple_card, apple_card_spaced, text_muted, text_primary},
    },
};

pub struct OverviewParams<F> {
    pub get_snapshot: F,
    pub on_open_extensions: Rc<dyn Fn()>,
    pub on_open_stats: Rc<dyn Fn()>,
    pub on_preview_action: Rc<dyn Fn(usize)>,
}

pub fn overview_page<F>(params: OverviewParams<F>) -> impl IntoElement
where
    F: Fn() -> AppSnapshot + Clone + 'static,
{
    let get_summary = params.get_snapshot.clone();
    let get_preview = params.get_snapshot.clone();
    let get_stats = params.get_snapshot;
    let open_exts_btn = params.on_open_extensions.clone();
    let open_exts_empty = params.on_open_extensions;
    let open_stats = params.on_open_stats;
    let on_prev_act = params.on_preview_action;

    view()
        .gap(px(12.0))
        // Row 1: 2-column summary cards (`扩展` & `划词规则`)
        .child(dynamic(move || {
            let snap = get_summary();
            let _ = crate::i18n::language();
            untracked(move || {
                let active: Vec<&ExtensionItem> = snap
                    .extensions
                    .iter()
                    .filter(|e| e.enabled && !e.separator && !e.folder && e.error.is_none())
                    .collect();
                let builtin_n = active.iter().filter(|e| e.builtin).count();
                let local_n = active.len().saturating_sub(builtin_n);

                let sub_rules: usize = snap
                    .subscriptions
                    .iter()
                    .filter(|s| s.enabled)
                    .map(|s| s.active_count)
                    .sum();
                let apps_n = snap.apps.len();
                let sites_n = snap.sites.len();
                let total_rules = snap
                    .active_rule_count
                    .unwrap_or(sub_rules + apps_n + sites_n);

                let en = english();
                let ext_right = SharedString::from(if en {
                    format!("{} active", active.len())
                } else {
                    format!("{} 已启用", active.len())
                });
                let ext_sub = SharedString::from(format!(
                    "{} {builtin_n}  ·  {} {local_n}",
                    t_owned("内置"),
                    t_owned("本地"),
                ));

                let rules_right = SharedString::from(if en {
                    total_rules.to_string()
                } else {
                    format!("{total_rules} 条")
                });
                let rules_sub = SharedString::from(if en {
                    format!("Subscriptions {sub_rules}  ·  Apps {apps_n}  ·  Sites {sites_n}")
                } else {
                    format!("订阅 {sub_rules}  ·  应用 {apps_n}  ·  网址 {sites_n}")
                });

                view()
                    .flex_row()
                    .gap(px(14.0))
                    .child(
                        apple_card(
                            move || t_owned("扩展"),
                            None::<SharedString>,
                            Some(IconName::Layers),
                            None,
                            Some(
                                text(ext_right)
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || {
                                        theme().color("success").unwrap_or_else(|| theme().primary)
                                    })
                                    .into_element(),
                            ),
                            text(ext_sub).text_size(px(12.0)).text_color(text_muted),
                        )
                        .flex_1(),
                    )
                    .child(
                        apple_card(
                            move || t_owned("划词规则"),
                            None::<SharedString>,
                            Some(IconName::Filter),
                            None,
                            Some(
                                text(rules_right)
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || {
                                        theme().color("warning").unwrap_or_else(|| theme().primary)
                                    })
                                    .into_element(),
                            ),
                            text(rules_sub).text_size(px(12.0)).text_color(text_muted),
                        )
                        .flex_1(),
                    )
            })
        }))
        // Row 2: Toolbar actions preview card
        .child({
            let open_btn = open_exts_btn;
            let manage_btn = choice(
                Some(IconName::Layers),
                move || t_owned("管理扩展"),
                false,
                false,
                move || open_btn(),
            );

            apple_card(
                move || t_owned("工具条动作"),
                Some(move || t_owned("实时预览工具条样式与顺序。实际弹出的动作随选区内容变化。")),
                Some(IconName::AppWindow),
                None,
                Some(manage_btn.into_element()),
                view()
                    .min_h(px(82.0))
                    .px_4()
                    .py_4()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.04),
                        rgb(0xFFFFFF).opacity(0.055),
                    ))
                    .bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.026),
                        rgb(0x000000).opacity(0.22),
                    ))
                    .items_center()
                    .justify_center()
                    .child(dynamic(move || {
                        let snap = get_preview();
                        let _ = crate::i18n::language();
                        let on_act = on_prev_act.clone();
                        let open_empty = open_exts_empty.clone();
                        untracked(move || {
                            let actions = preview_actions_from(&snap);
                            let cf = snap.click_feedback;
                            let ts = snap.tooltip_speed;
                            let bs = snap.bar_size;
                            let max_items = snap.bar_max_items;
                            let actions = collapse_overflow_actions(
                                &actions,
                                max_items,
                                Some(620.0),
                                BarMetrics::for_size(bs),
                            );
                            if actions.is_empty() {
                                return view()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        text(|| t_owned("暂无已启用的工具条动作"))
                                            .text_size(px(12.5))
                                            .text_color(text_muted),
                                    )
                                    .child(choice(
                                        None,
                                        move || t_owned("选择要启用的扩展"),
                                        false,
                                        false,
                                        move || open_empty(),
                                    ))
                                    .into_element();
                            }
                            view()
                                .test_id("overview-toolbar-preview")
                                .items_center()
                                .justify_center()
                                .child(action_toolbar_preview(
                                    actions,
                                    move || cf,
                                    move || ts,
                                    move || bs,
                                    move |idx| on_act(idx),
                                ))
                                .into_element()
                        })
                    })),
            )
        })
        // Row 3: Today Stats card
        .child({
            let detail_btn = choice(
                Some(IconName::BarChart),
                move || t_owned("详细统计"),
                false,
                false,
                move || open_stats(),
            );

            apple_card_spaced(
                move || t_owned("今日统计"),
                None::<SharedString>,
                Some(IconName::Activity),
                None,
                Some(detail_btn.into_element()),
                Some(10.0),
                dynamic(move || {
                    let snap = get_stats();
                    let _ = crate::i18n::language();
                    untracked(move || {
                        let en = english();
                        let today = snap.today_stats.unwrap_or_default();
                        let total_runs = if today.runs > 0 {
                            today.runs
                        } else {
                            today.extensions.values().copied().sum()
                        };

                        let mut top: Vec<(&ExtensionItem, u64)> = snap
                            .extensions
                            .iter()
                            .filter(|e| !e.separator)
                            .filter_map(|e| {
                                let c = today.extensions.get(&e.id).copied().unwrap_or(0);
                                (c > 0).then_some((e, c))
                            })
                            .collect();
                        top.sort_by_key(|a| std::cmp::Reverse(a.1));

                        let top_name = top
                            .first()
                            .map(|(e, _)| t_owned(&e.name))
                            .unwrap_or_else(|| t_owned("暂无"));

                        let strip = view()
                            .flex_row()
                            .items_center()
                            .rounded(px(10.0))
                            .px_4()
                            .py_3()
                            .bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.028),
                                rgb(0xFFFFFF).opacity(0.045),
                            ))
                            .child(kpi_metric(
                                "today-popups",
                                t_owned("今日弹出"),
                                today.popups.to_string(),
                                if en { None } else { Some("次") },
                            ))
                            .child(kpi_sep())
                            .child(kpi_metric(
                                "today-runs",
                                t_owned("动作执行"),
                                total_runs.to_string(),
                                if en { None } else { Some("次") },
                            ))
                            .child(kpi_sep())
                            .child(
                                view()
                                    .test_id("today-top")
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        text(|| t_owned("最常使用"))
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_muted),
                                    )
                                    .child(
                                        text(top_name)
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(text_primary)
                                            .number_of_lines(1),
                                    ),
                            );

                        let mut col = view().gap(px(10.0)).child(strip);
                        if !top.is_empty() {
                            let mut list = view().test_id("today-extensions");
                            for (idx, (entry, count)) in top.into_iter().take(3).enumerate() {
                                let count_label = if en {
                                    count.to_string()
                                } else {
                                    format!("{count} 次")
                                };
                                let row = view()
                                    .child((idx > 0).then(|| {
                                        view().ml(px(36.0)).h(px(1.0)).bg(AdaptiveColor::new(
                                            rgb(0x000000).opacity(0.055),
                                            rgb(0xFFFFFF).opacity(0.07),
                                        ))
                                    }))
                                    .child(
                                        view()
                                            .min_h(px(34.0))
                                            .flex_row()
                                            .items_center()
                                            .gap(px(10.0))
                                            .py_1()
                                            .child(
                                                view()
                                                    .w(px(26.0))
                                                    .h(px(26.0))
                                                    .rounded(px(7.0))
                                                    .items_center()
                                                    .justify_center()
                                                    .bg(AdaptiveColor::new(
                                                        rgb(0x000000).opacity(0.045),
                                                        rgb(0xFFFFFF).opacity(0.09),
                                                    ))
                                                    .child(extension_glyph(entry, true, 14.0)),
                                            )
                                            .child(
                                                text(t_owned(&entry.name))
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(text_primary)
                                                    .number_of_lines(1),
                                            )
                                            .child(
                                                text(count_label)
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(text_primary),
                                            ),
                                    );
                                list = list.child(row);
                            }
                            col = col.child(list);
                        }
                        col
                    })
                }),
            )
        })
}

fn localize_menu_entry(entry: &mut crate::backend::MenuEntry) {
    entry.title = t_owned(&entry.title).to_string();
    for child in &mut entry.children {
        localize_menu_entry(child);
    }
}

fn preview_actions_from(snap: &AppSnapshot) -> Vec<ActionOffer> {
    if let Some(raw) = &snap.preview {
        return raw
            .iter()
            .cloned()
            .map(|mut a| {
                a.title = t_owned(&a.title).to_string();
                for child in &mut a.submenu {
                    localize_menu_entry(child);
                }
                a
            })
            .collect();
    }
    let mut out = Vec::new();
    let mut separator = false;
    for entry in &snap.extensions {
        if entry.separator {
            separator = !out.is_empty();
            continue;
        }
        if !entry.enabled || entry.error.is_some() {
            continue;
        }
        let icon = if entry.id == "mioclip.open-link" {
            Some("link".to_owned())
        } else if let Some(rest) = entry.id.strip_prefix("mioclip.") {
            Some(rest.to_owned())
        } else {
            entry.icon.clone()
        };
        out.push(ActionOffer {
            title: t_owned(&entry.name).to_string(),
            icon,
            separator,
            deferred_wait: false,
            has_submenu: entry.folder,
            primary_action: false,
            submenu: Vec::new(),
        });
        separator = false;
    }
    out
}

fn kpi_metric(
    test_id: &str,
    label: SharedString,
    value: String,
    unit: Option<&'static str>,
) -> View {
    view()
        .test_id(test_id)
        .flex_1()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(
            text(label)
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_muted),
        )
        .child(
            view()
                .flex_row()
                .items_baseline()
                .gap(px(4.0))
                .child(
                    text(value)
                        .text_size(px(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_primary),
                )
                .child(unit.map(|u| text(u).text_size(px(12.0)).text_color(text_muted))),
        )
}

fn kpi_sep() -> View {
    view().w(px(1.0)).h(px(32.0)).mx_4().bg(AdaptiveColor::new(
        rgb(0x000000).opacity(0.07),
        rgb(0xFFFFFF).opacity(0.09),
    ))
}
