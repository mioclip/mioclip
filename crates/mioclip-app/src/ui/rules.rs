//! Rules page (`规则订阅`, `应用规则`, `网址规则`).

use std::rc::Rc;

use nsh_base::{PopoverEvent, SelectItem, button, popover, theme};
use nsh_core::{element::input, prelude::*};

use crate::{
    backend::{AppBackend, AppRuleItem},
    i18n::{english, t_owned, tr},
    ui::{
        controls::{
            SegmentedOption, apple_segmented, apple_select, choice, icon_button, modal_dialog,
        },
        icons::{IconName, icon},
        rule_subscriptions::{
            RuleSubscriptionController, SITE_EXAMPLES, format_site_examples_note,
            normalize_rule_app_pattern,
        },
        surface::{apple_card_spaced, style_input_surface, text_muted, text_primary},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RulesTab {
    #[default]
    Subs,
    Apps,
    Sites,
}

impl RulesTab {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Subs => "subs",
            Self::Apps => "apps",
            Self::Sites => "sites",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "apps" => Self::Apps,
            "sites" => Self::Sites,
            _ => Self::Subs,
        }
    }
}

pub struct RulesPageParams<FS, FA, FW> {
    pub backend: Rc<dyn AppBackend>,
    pub sub_ctrl: RuleSubscriptionController,
    pub on_change: crate::ui::ChangeCallback,
    pub get_subs: FS,
    pub get_apps: FA,
    pub get_sites: FW,
}

pub fn rules_page<FS, FA, FW>(params: RulesPageParams<FS, FA, FW>) -> impl IntoElement
where
    FS: Fn() -> Vec<crate::backend::RuleSubscriptionView> + Clone + 'static,
    FA: Fn() -> Vec<AppRuleItem> + Clone + 'static,
    FW: Fn() -> Vec<String> + Clone + 'static,
{
    let active_tab = signal(RulesTab::Subs);

    let sub_section = params.sub_ctrl.clone();
    let get_subs = params.get_subs;
    let backend_apps = params.backend;
    let on_change_apps = params.on_change.clone();
    let get_apps = params.get_apps;
    let on_change_sites = params.on_change;
    let get_sites = params.get_sites;

    view()
        .gap(px(12.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_start()
                .child(dynamic(move || {
                    let _ = crate::i18n::language();
                    untracked(move || {
                        apple_segmented(
                            false,
                            Some(330.0),
                            vec![
                                SegmentedOption::new("subs", t_owned("规则订阅")),
                                SegmentedOption::new("apps", t_owned("应用规则")),
                                SegmentedOption::new("sites", t_owned("网址规则")),
                            ],
                            move || SharedString::from(active_tab.get().as_str()),
                            || false,
                            move |next| active_tab.set(RulesTab::parse(next)),
                        )
                    })
                })),
        )
        .child(when(move || active_tab.get() == RulesTab::Subs, {
            let sub_section = sub_section.clone();
            let get_subs = get_subs.clone();
            move || sub_section.section(get_subs.clone())
        }))
        .child(when(move || active_tab.get() == RulesTab::Apps, {
            let backend_apps = backend_apps.clone();
            let on_change_apps = on_change_apps.clone();
            let get_apps = get_apps.clone();
            move || {
                apps_section(
                    backend_apps.clone(),
                    on_change_apps.clone(),
                    get_apps.clone(),
                )
            }
        }))
        .child(when(move || active_tab.get() == RulesTab::Sites, {
            let on_change_sites = on_change_sites.clone();
            let get_sites = get_sites.clone();
            move || sites_section(on_change_sites.clone(), get_sites.clone())
        }))
}

fn apps_section<F>(
    backend: Rc<dyn AppBackend>,
    on_change: crate::ui::ChangeCallback,
    get_apps: F,
) -> impl IntoElement
where
    F: Fn() -> Vec<AppRuleItem> + Clone + 'static,
{
    let owner = Owner::current();
    let draft = signal(String::new());
    let local_err = signal(None::<String>);
    let picker_open = signal(false);
    let show_all_running = signal(false);
    let running_list = signal(Vec::<String>::new());
    let running_filter = signal(String::new());

    let get_apps_submit = get_apps.clone();
    let get_apps_dialog_src = get_apps.clone();
    let get_apps_cnt = get_apps.clone();
    let on_add_submit = on_change.clone();
    let add_app_fn: Rc<dyn Fn(String)> = Rc::new(move |raw: String| {
        let pattern = normalize_rule_app_pattern(&raw);
        if pattern.is_empty() {
            return;
        }
        let existing = get_apps_submit();
        if existing
            .iter()
            .any(|a| a.pattern.eq_ignore_ascii_case(&pattern))
        {
            let _ = local_err.try_set(Some(if english() {
                "Rule already exists".to_owned()
            } else {
                "该规则已存在".to_owned()
            }));
            return;
        }
        let _ = local_err.try_set(None);
        on_add_submit("app", &pattern, true);
        let _ = draft.try_set(String::new());
        let _ = picker_open.try_set(false);
    });

    let load_running: Rc<dyn Fn(bool)> = {
        let b = backend.clone();
        Rc::new(move |all: bool| {
            let list = b.running_apps(all);
            running_list.set(list);
        })
    };

    let backend_browse = backend;
    let add_from_browse = add_app_fn.clone();
    let load_open = load_running.clone();
    let add_from_input = add_app_fn.clone();
    let add_from_btn = add_app_fn.clone();

    let body = view()
        .gap(px(6.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    style_input_surface(input())
                        .test_id("app-rule-input")
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(36.0))
                        .px_3()
                        .text_size(px(13.0))
                        .text_color(text_primary)
                        .placeholder_color(Hsla::from(rgb(0x8E8E93)))
                        .placeholder(move || {
                            #[cfg(target_os = "macos")]
                            {
                                tr("例如 Safari", "e.g. Safari").to_owned()
                            }
                            #[cfg(target_os = "linux")]
                            {
                                tr("例如 firefox", "e.g. firefox").to_owned()
                            }
                            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                            {
                                t_owned("例如 notepad.exe").to_string()
                            }
                        })
                        .value(move || draft.get())
                        .on_change(move |v: &str| {
                            local_err.set(None);
                            draft.set(v.to_owned());
                        })
                        .on_submit(move |v: &str| add_from_input(v.to_owned())),
                )
                .child(
                    button()
                        .h(px(36.0))
                        .px_3()
                        .rounded(px(8.0))
                        .bg(move || theme().primary)
                        .hover(|s| s.opacity(0.90))
                        .active(|s| s.opacity(0.80))
                        .disabled(move || draft.get().trim().is_empty())
                        .disabled_style(|s| s.opacity(0.5))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .on_press(move || add_from_btn(draft.get_untracked()))
                        .child(icon(IconName::Plus, 14.0, 1.8, move || {
                            theme().primary_foreground
                        }))
                        .child(
                            text(|| t_owned("添加规则"))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().primary_foreground),
                        ),
                ),
        )
        .child(
            view()
                .flex_row()
                .gap_1()
                .child(choice(
                    Some(IconName::Folder),
                    move || {
                        #[cfg(target_os = "macos")]
                        {
                            SharedString::from(tr("选择应用…", "Choose app…"))
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            SharedString::from(tr("选择 .exe 文件…", "Choose .exe…"))
                        }
                    },
                    false,
                    false,
                    move || {
                        let b = backend_browse.clone();
                        let add = add_from_browse.clone();
                        owner.run(|| {
                            spawn(async move {
                                #[cfg(target_os = "macos")]
                                let picked = b.pick_file_path("[\"app\"]".to_owned()).await;
                                #[cfg(not(target_os = "macos"))]
                                let picked = b.pick_file_path("[\"exe\"]".to_owned()).await;
                                let trimmed = picked.trim();
                                if trimmed.is_empty() {
                                    return;
                                }
                                #[cfg(target_os = "macos")]
                                {
                                    let path = std::path::Path::new(trimmed);
                                    let extracted = if path
                                        .extension()
                                        .and_then(|e| e.to_str())
                                        .is_some_and(|e| e.eq_ignore_ascii_case("app"))
                                    {
                                        std::process::Command::new("defaults")
                                            .args([
                                                "read",
                                                &path.join("Contents/Info.plist").to_string_lossy(),
                                                "CFBundleExecutable",
                                            ])
                                            .output()
                                            .ok()
                                            .filter(|o| o.status.success())
                                            .map(|o| {
                                                String::from_utf8_lossy(&o.stdout).trim().to_owned()
                                            })
                                            .filter(|s| !s.is_empty())
                                            .or_else(|| {
                                                path.file_stem()
                                                    .and_then(|s| s.to_str())
                                                    .map(str::to_owned)
                                            })
                                    } else {
                                        path.file_name().and_then(|s| s.to_str()).map(str::to_owned)
                                    };
                                    if let Some(name) = extracted.filter(|s| !s.is_empty()) {
                                        add(name.to_ascii_lowercase());
                                    }
                                }
                                #[cfg(not(target_os = "macos"))]
                                {
                                    if !trimmed.to_ascii_lowercase().ends_with(".exe") {
                                        return;
                                    }
                                    add(trimmed.to_owned());
                                }
                            });
                        });
                    },
                ))
                .child(choice(
                    Some(IconName::AppWindow),
                    move || SharedString::from(tr("从运行中的应用选择", "Running apps")),
                    move || picker_open.get(),
                    false,
                    move || {
                        running_filter.set(String::new());
                        local_err.set(None);
                        show_all_running.set(false);
                        load_open(false);
                        picker_open.set(true);
                    },
                )),
        )
        .child(when(
            move || local_err.get().is_some(),
            move || {
                text(move || local_err.get().unwrap_or_default())
                    .text_size(px(12.0))
                    .text_color(move || theme().destructive)
            },
        ))
        .child(dynamic({
            let get_apps_list = get_apps;
            let on_ch = on_change;
            move || {
                let apps = get_apps_list();
                let _ = crate::i18n::language();
                untracked(|| {
                    if apps.is_empty() {
                        return text(|| SharedString::from(tr("还没有规则", "No rules yet")))
                            .py_5()
                            .text_size(px(13.0))
                            .text_color(text_muted)
                            .into_element();
                    }

                    let mode_items = vec![
                        SelectItem::new("disabled", t_owned("完全静默")),
                        SelectItem::new("pure_uia", t_owned("无感取词")),
                        SelectItem::new("aggressive", t_owned("剪贴板增强")),
                    ];
                    let mut col = view().flex_col().gap(px(6.0));
                    for rule in apps {
                        let pat_mode = rule.pattern.clone();
                        let pat_rm = rule.pattern.clone();
                        let current_mode = rule.mode.clone();
                        let mode_val = SharedString::from(rule.mode.clone());
                        let on_mode = on_ch.clone();
                        let on_rm = on_ch.clone();

                        col = col.child(
                            view()
                                .flex_col()
                                .child(view().h(px(1.0)).bg(move || theme().border))
                                .child(
                                    view()
                                        .flex_row()
                                        .min_h(px(42.0))
                                        .items_center()
                                        .gap_2()
                                        .px_1()
                                        .py_1()
                                        .child(icon(IconName::AppWindow, 16.0, 1.8, text_muted))
                                        .child(
                                            text(rule.pattern.clone())
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(text_primary)
                                                .number_of_lines(1),
                                        )
                                        .child(apple_select(
                                            mode_items.clone(),
                                            move || mode_val.clone(),
                                            SharedString::from(rule.pattern.clone()),
                                            false,
                                            Some(148.0),
                                            move |next| {
                                                if next != current_mode
                                                    && let Ok(payload) = serde_json::to_string(&(
                                                        pat_mode.clone(),
                                                        next,
                                                    ))
                                                {
                                                    on_mode("mode", &payload, true);
                                                }
                                            },
                                        ))
                                        .child(icon_button(
                                            IconName::Trash,
                                            SharedString::from(format!(
                                                "{} {}",
                                                t_owned("移除"),
                                                rule.pattern
                                            )),
                                            false,
                                            true,
                                            false,
                                            move || on_rm("app", &pat_rm, false),
                                        )),
                                ),
                        );
                    }
                    col.into_element()
                })
            }
        }))
        .child(modal_dialog(
            move || picker_open.get(),
            move || picker_open.set(false),
            move || {
                let load_toggle = load_running.clone();
                let load_ref = load_running.clone();
                let add_pick = add_app_fn.clone();
                let get_apps_dialog = get_apps_dialog_src.clone();
                view()
                    .w(px(460.0))
                    .max_w(relative(0.90))
                    .h(px(410.0))
                    .max_h(relative(0.85))
                    .rounded(px(16.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().popover)
                    .shadow_xl()
                    .p_4()
                    .gap_3()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                text(|| SharedString::from(tr("选择运行中的应用", "Running apps")))
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_primary),
                            )
                            .child(icon_button(
                                IconName::X,
                                t_owned("取消"),
                                false,
                                false,
                                false,
                                move || picker_open.set(false),
                            )),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                style_input_surface(input())
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .h(px(36.0))
                                    .px_3()
                                    .text_size(px(13.0))
                                    .text_color(text_primary)
                                    .placeholder_color(Hsla::from(rgb(0x8E8E93)))
                                    .placeholder(move || {
                                        tr("搜索进程名", "Filter processes").to_owned()
                                    })
                                    .value(move || running_filter.get())
                                    .on_change(move |v: &str| running_filter.set(v.to_owned())),
                            )
                            .child(choice(
                                None,
                                move || SharedString::from(tr("显示全部", "Show all")),
                                move || show_all_running.get(),
                                false,
                                move || {
                                    let next = !show_all_running.get_untracked();
                                    show_all_running.set(next);
                                    load_toggle(next);
                                },
                            ))
                            .child(icon_button(
                                IconName::RotateCcw,
                                SharedString::from(tr("刷新", "Refresh")),
                                false,
                                false,
                                false,
                                move || load_ref(show_all_running.get_untracked()),
                            )),
                    )
                    .child(scroll().flex_1().min_h(px(0.0)).child(dynamic({
                        let add_click = add_pick.clone();
                        let get_existing = get_apps_dialog;
                        move || {
                            let q = running_filter.get().trim().to_ascii_lowercase();
                            let apps = running_list.get();
                            let existing = get_existing();
                            let _ = crate::i18n::language();
                            let add_click = add_click.clone();
                            untracked(move || {
                                let filtered: Vec<String> = apps
                                    .into_iter()
                                    .filter(|n| q.is_empty() || n.to_ascii_lowercase().contains(&q))
                                    .collect();
                                if filtered.is_empty() {
                                    return text(|| {
                                        SharedString::from(tr(
                                            "没有匹配的进程",
                                            "No matching processes",
                                        ))
                                    })
                                    .py_4()
                                    .text_size(px(13.0))
                                    .text_color(text_muted)
                                    .into_element();
                                }
                                let mut col = view();
                                for name in filtered {
                                    let exists = existing
                                        .iter()
                                        .any(|r| r.pattern.eq_ignore_ascii_case(&name));
                                    let add_one = add_click.clone();
                                    let n_pick = name.clone();
                                    col = col.child(
                                        button()
                                            .h(px(40.0))
                                            .px_2()
                                            .rounded(px(8.0))
                                            .disabled(exists)
                                            .disabled_style(|s| s.opacity(0.5))
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .hover(|s| s.bg(move || theme().muted))
                                            .on_press(move || add_one(n_pick.clone()))
                                            .child(icon(IconName::AppWindow, 15.0, 1.8, text_muted))
                                            .child(
                                                text(name)
                                                    .flex_1()
                                                    .text_size(px(13.0))
                                                    .text_color(text_primary)
                                                    .number_of_lines(1),
                                            )
                                            .child(icon(
                                                if exists {
                                                    IconName::Check
                                                } else {
                                                    IconName::Plus
                                                },
                                                14.0,
                                                1.8,
                                                move || {
                                                    if exists {
                                                        theme().muted_foreground
                                                    } else {
                                                        theme().primary
                                                    }
                                                },
                                            )),
                                    );
                                }
                                col.into_element()
                            })
                        }
                    })))
            },
        ));

    let get_cnt = get_apps_cnt;
    apple_card_spaced(
        t_owned("应用规则"),
        Some(SharedString::from(tr(
            "新添加的应用默认静默。可为每个应用单独选择取词方式。",
            "New rules silence the toolbar. Select a capture mode for each app.",
        ))),
        Some(IconName::AppWindow),
        None,
        Some(
            text(move || get_cnt().len().to_string())
                .text_size(px(13.0))
                .text_color(text_muted)
                .into_element(),
        ),
        Some(6.0),
        body,
    )
}

fn sites_section<F>(on_change: crate::ui::ChangeCallback, get_sites: F) -> impl IntoElement
where
    F: Fn() -> Vec<String> + Clone + 'static,
{
    let draft = signal(String::new());
    let local_err = signal(None::<String>);
    let examples_open = signal(false);

    let get_sites_sub = get_sites.clone();
    let on_add_sub = on_change.clone();
    let add_site: Rc<dyn Fn()> = Rc::new(move || {
        let pat = draft.get_untracked().trim().to_owned();
        if pat.is_empty() {
            return;
        }
        if get_sites_sub().iter().any(|s| s == &pat) {
            local_err.set(Some(if english() {
                "Rule already exists".to_owned()
            } else {
                "该规则已存在".to_owned()
            }));
            return;
        }
        local_err.set(None);
        on_add_sub("site", &pat, true);
        draft.set(String::new());
    });
    let add_site_sub = add_site.clone();
    let add_site_btn = add_site;

    let examples_popover = {
        let trig = button()
            .w_8()
            .h_8()
            .items_center()
            .justify_center()
            .rounded_full()
            .hover(|s| s.bg(move || theme().muted))
            .accessibility_label(move || {
                Some(SharedString::from(tr("匹配示例", "Matching examples")))
            })
            .child(icon(IconName::AlertCircle, 17.0, 1.8, move || {
                theme().primary
            }));

        let mut list = view().gap(px(12.0));
        list = list.child(
            text(|| SharedString::from(tr("匹配示例", "Matching examples")))
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_primary),
        );
        for ex in SITE_EXAMPLES {
            list = list.child(
                view()
                    .flex_row()
                    .gap_3()
                    .child(
                        text(ex.pattern)
                            .w(px(160.0))
                            .text_size(px(12.0))
                            .text_color(text_primary),
                    )
                    .child(
                        text(move || format_site_examples_note(ex))
                            .flex_1()
                            .text_size(px(12.0))
                            .text_color(text_muted),
                    ),
            );
        }

        popover()
            .open(move || Some(examples_open.get()))
            .on_open_change(move |ev: &PopoverEvent| {
                if let PopoverEvent::OpenChange(next, _) = ev {
                    examples_open.set(*next);
                }
            })
            .placement(Placement::Bottom)
            .align(Align::End)
            .offset(px(6.0))
            .popup_style(|s| {
                s.rounded(px(12.0))
                    .p_4()
                    .w(px(350.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().popover)
                    .shadow_lg()
            })
            .trigger(trig)
            .child(list)
    };

    let get_sites_list = get_sites.clone();
    let get_sites_cnt = get_sites;

    let body = view()
        .gap(px(6.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    style_input_surface(input())
                        .test_id("site-rule-input")
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(36.0))
                        .px_3()
                        .text_size(px(13.0))
                        .text_color(text_primary)
                        .placeholder_color(Hsla::from(rgb(0x8E8E93)))
                        .placeholder(move || t_owned("例如 figma.com").to_string())
                        .value(move || draft.get())
                        .on_change(move |v: &str| {
                            local_err.set(None);
                            draft.set(v.to_owned());
                        })
                        .on_submit(move |_: &str| add_site_sub()),
                )
                .child(
                    button()
                        .h(px(36.0))
                        .px_3()
                        .rounded(px(8.0))
                        .bg(move || theme().primary)
                        .hover(|s| s.opacity(0.90))
                        .active(|s| s.opacity(0.80))
                        .disabled(move || draft.get().trim().is_empty())
                        .disabled_style(|s| s.opacity(0.5))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .on_press(move || add_site_btn())
                        .child(icon(IconName::Plus, 14.0, 1.8, move || {
                            theme().primary_foreground
                        }))
                        .child(
                            text(|| t_owned("添加规则"))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().primary_foreground),
                        ),
                ),
        )
        .child(when(
            move || local_err.get().is_some(),
            move || {
                text(move || local_err.get().unwrap_or_default())
                    .text_size(px(12.0))
                    .text_color(move || theme().destructive)
            },
        ))
        .child(dynamic(move || {
            let sites = get_sites_list();
            let _ = crate::i18n::language();
            untracked(|| {
                if sites.is_empty() {
                    return text(|| SharedString::from(tr("还没有规则", "No rules yet")))
                        .py_5()
                        .text_size(px(13.0))
                        .text_color(text_muted)
                        .into_element();
                }

                let mut col = view().flex_col();
                for site in sites {
                    let s_rm = site.clone();
                    let on_rm = on_change.clone();
                    col = col.child(
                        view()
                            .flex_col()
                            .child(view().h(px(1.0)).bg(move || theme().border))
                            .child(
                                view()
                                    .flex_row()
                                    .min_h(px(42.0))
                                    .items_center()
                                    .gap_2()
                                    .px_1()
                                    .py_1()
                                    .child(icon(IconName::Shield, 16.0, 1.8, text_muted))
                                    .child(
                                        text(site.clone())
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_primary)
                                            .number_of_lines(1),
                                    )
                                    .child(icon_button(
                                        IconName::Trash,
                                        SharedString::from(format!("{} {site}", t_owned("移除"))),
                                        false,
                                        true,
                                        false,
                                        move || on_rm("site", &s_rm, false),
                                    )),
                            ),
                    );
                }
                col.into_element()
            })
        }));

    apple_card_spaced(
        t_owned("网址规则"),
        Some(t_owned(
            "在匹配的网页中暂停划词。使用 *.example.com 包含子域名。",
        )),
        Some(IconName::Shield),
        None,
        Some(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    text(move || get_sites_cnt().len().to_string())
                        .text_size(px(13.0))
                        .text_color(text_muted),
                )
                .child(examples_popover)
                .into_element(),
        ),
        Some(6.0),
        body,
    )
}
