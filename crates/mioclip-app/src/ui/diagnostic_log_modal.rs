//! Bounded single-file diagnostic log viewer modal with level, source/extension, and keyword filters.

use std::{rc::Rc, time::Duration};

use mioclip_core::diag_log::{
    DEFAULT_LOG_READ_BYTES, DiagnosticLogLine, DiagnosticLogPage, MAX_LOG_READ_BYTES,
};
use nsh_base::{PopoverEvent, button, popover, theme};
use nsh_core::{element::input, prelude::*};

use crate::{
    backend::{AppBackend, ExtensionItem},
    i18n::{english, t_owned, tr},
    ui::{
        controls::{apple_switch, button_tooltip, choice, icon_button, modal_dialog},
        icons::{IconName, icon},
        surface::{text_muted, text_primary},
    },
};

const SEARCH_DEBOUNCE_MS: u64 = 150;

/// Shared reactive controller opening the diagnostic log modal.
#[derive(Clone, Copy)]
pub struct DiagnosticLogController {
    pub open: Signal<bool>,
    pub reload_tick: Signal<u64>,
}

impl Default for DiagnosticLogController {
    fn default() -> Self {
        Self::new()
    }
}

impl DiagnosticLogController {
    pub fn new() -> Self {
        Self {
            open: signal(false),
            reload_tick: signal(0),
        }
    }

    pub fn open_all(self) {
        self.open.set(true);
        self.reload_tick.update(|n| *n = n.wrapping_add(1));
    }

    pub fn close(self) {
        self.open.set(false);
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn line_color(level: &str) -> AdaptiveColor {
    match level {
        "ERROR" => AdaptiveColor::rgb(0xDC2626, 0xF87171),
        "WARN" => AdaptiveColor::rgb(0xB45309, 0xFBBF24),
        "DEBUG" | "RAW" => AdaptiveColor::new(rgb(0x52525B), rgb(0xA1A1AA)),
        _ => AdaptiveColor::new(rgb(0x18181B), rgb(0xF4F4F5)),
    }
}

fn level_pill(
    id: &'static str,
    label: impl Fn() -> SharedString + 'static,
    active: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let active_rc = Rc::new(active);
    let act_bg = Rc::clone(&active_rc);
    let act_txt = Rc::clone(&active_rc);
    let act_hover = Rc::clone(&active_rc);
    let act_border = Rc::clone(&active_rc);
    button()
        .test_id(id)
        .h(px(26.0))
        .px(px(10.0))
        .rounded_full()
        .border_1()
        .border_color(move || {
            if act_border() {
                theme().primary
            } else {
                theme().border
            }
        })
        .bg(move || {
            if act_bg() {
                theme().primary.opacity(0.14)
            } else {
                theme().background
            }
        })
        .hover(move |s| {
            let ah = Rc::clone(&act_hover);
            s.bg(move || {
                if ah() {
                    theme().primary.opacity(0.18)
                } else {
                    AdaptiveColor::new(rgb(0x000000).opacity(0.05), rgb(0xFFFFFF).opacity(0.08))
                }
            })
        })
        .items_center()
        .justify_center()
        .on_press(on_press)
        .child(
            text(label)
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if act_txt() {
                        theme().primary
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

fn source_items_for(exts: &[ExtensionItem]) -> Vec<(SharedString, SharedString, String)> {
    let mut ext_entries: Vec<(SharedString, SharedString, String)> = exts
        .iter()
        .filter(|e| !e.folder && !e.builtin)
        .map(|e| {
            (
                SharedString::from(format!("ext:{}", e.id)),
                t_owned(&e.name),
                e.id.to_ascii_lowercase(),
            )
        })
        .collect();
    ext_entries.sort_by_key(|a| a.1.to_lowercase());
    let mut out = Vec::with_capacity(ext_entries.len() + 2);
    out.push((
        SharedString::from("all"),
        t_owned("全部来源"),
        String::new(),
    ));
    out.push((
        SharedString::from("mioclip"),
        t_owned("系统核心"),
        "mioclip".to_owned(),
    ));
    out.extend(ext_entries);
    out
}

fn source_picker_popover<F>(
    scope_filter: Signal<SharedString>,
    get_extensions: F,
) -> impl IntoElement
where
    F: Fn() -> Vec<ExtensionItem> + Clone + 'static,
{
    let open_sig = signal(false);
    let search_sig = signal(String::new());
    let search_ref = element_ref();

    let get_exts_label = get_extensions.clone();
    let get_exts_submit = get_extensions.clone();
    let get_exts_list = get_extensions;

    let trigger_view = button()
        .test_id("diag-log-source-trigger")
        .accessibility_label(|| Some(t_owned("来源筛选")))
        .w(px(176.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .overflow_hidden()
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .hover(|s| {
            s.bg(AdaptiveColor::new(
                rgb(0x000000).opacity(0.03),
                rgb(0xFFFFFF).opacity(0.08),
            ))
        })
        .child(
            text(move || {
                let _ = crate::i18n::language();
                let cur = scope_filter.get();
                let all = source_items_for(&get_exts_label());
                all.into_iter()
                    .find(|(val, _, _)| *val == cur)
                    .map(|(_, label, _)| label)
                    .unwrap_or(cur)
            })
            .flex_1()
            .min_w(px(0.0))
            .truncate()
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(text_primary),
        )
        .child(
            view()
                .flex_shrink_0()
                .child(icon(IconName::ChevronDown, 13.0, 1.8, move || {
                    theme().muted_foreground
                })),
        );

    popover()
        .open(move || Some(open_sig.get()))
        .on_open_change(move |ev: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = ev {
                let _ = open_sig.try_set(*next);
                let _ = search_sig.try_set(String::new());
            }
        })
        .on_open(move || {
            search_ref.focus();
        })
        .placement(Placement::Bottom)
        .align(Align::Start)
        .offset(px(4.0))
        .margin(px(8.0))
        .close_on_escape(true)
        .close_on_press_outside(true)
        .popup_style(|s| {
            s.w(px(280.0))
                .max_w(px(320.0))
                .p(px(8.0))
                .rounded(px(11.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .overflow_hidden()
        })
        .trigger(trigger_view)
        .child(
            view()
                .test_id("diag-log-source-popover")
                .w_full()
                .gap(px(6.0))
                .child(
                    view()
                        .w_full()
                        .h(px(28.0))
                        .px(px(8.0))
                        .rounded(px(8.0))
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().background)
                        .child(view().flex_shrink_0().child(icon(
                            IconName::Search,
                            12.5,
                            1.8,
                            move || theme().muted_foreground,
                        )))
                        .child(
                            input()
                                .test_id("diag-log-source-search")
                                .element_ref(&search_ref)
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(12.0))
                                .text_color(text_primary)
                                .placeholder(t_owned("搜索来源或扩展…").to_string())
                                .value(move || search_sig.get())
                                .on_change(move |v: &str| {
                                    search_sig.set(v.to_owned());
                                })
                                .on_submit(move |v: &str| {
                                    let q = v.trim().to_ascii_lowercase();
                                    let first = source_items_for(&get_exts_submit())
                                        .into_iter()
                                        .find(|(_, label, raw_id)| {
                                            q.is_empty()
                                                || label.to_ascii_lowercase().contains(&q)
                                                || raw_id.contains(&q)
                                        });
                                    if let Some((val, _, _)) = first {
                                        scope_filter.set(val);
                                        open_sig.set(false);
                                        search_sig.set(String::new());
                                    }
                                }),
                        ),
                )
                .child(dynamic(move || {
                    let _ = crate::i18n::language();
                    let q = search_sig.get().trim().to_ascii_lowercase();
                    let cur = scope_filter.get();
                    let all = source_items_for(&get_exts_list());
                    let filtered: Vec<(SharedString, SharedString, String)> = all
                        .into_iter()
                        .filter(|(_, label, raw_id)| {
                            q.is_empty()
                                || label.to_ascii_lowercase().contains(&q)
                                || raw_id.contains(&q)
                        })
                        .collect();
                    untracked(move || {
                        let mut list_col = view().w_full().gap(px(2.0));
                        if filtered.is_empty() {
                            list_col = list_col.child(
                                view()
                                    .w_full()
                                    .py(px(16.0))
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        text(|| t_owned("未找到匹配来源"))
                                            .text_size(px(12.0))
                                            .text_color(text_muted),
                                    ),
                            );
                        } else {
                            for (val, label, _) in filtered {
                                let is_sel = val == cur;
                                let pick_val = val.clone();
                                list_col = list_col.child(
                                    button()
                                        .w_full()
                                        .min_h(px(28.0))
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(7.0))
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .overflow_hidden()
                                        .bg(move || {
                                            if is_sel {
                                                theme().primary.opacity(0.12)
                                            } else {
                                                AdaptiveColor::from(rgb(0x000000).opacity(0.0))
                                            }
                                        })
                                        .hover(|s| {
                                            s.bg(AdaptiveColor::new(
                                                rgb(0x000000).opacity(0.05),
                                                rgb(0xFFFFFF).opacity(0.09),
                                            ))
                                        })
                                        .on_press(move || {
                                            scope_filter.set(pick_val.clone());
                                            open_sig.set(false);
                                            search_sig.set(String::new());
                                        })
                                        .child(
                                            text(label)
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .truncate()
                                                .text_size(px(12.0))
                                                .font_weight(if is_sel {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(move || {
                                                    if is_sel {
                                                        theme().primary
                                                    } else {
                                                        theme().popover_foreground
                                                    }
                                                }),
                                        )
                                        .child(is_sel.then(|| {
                                            view().flex_shrink_0().child(icon(
                                                IconName::Check,
                                                13.0,
                                                1.9,
                                                move || theme().primary,
                                            ))
                                        })),
                                );
                            }
                        }
                        scroll()
                            .w_full()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .max_h(px(240.0))
                            .child(list_col)
                    })
                })),
        )
}

pub fn diagnostic_log_modal<F, V>(
    ctrl: DiagnosticLogController,
    backend: Rc<dyn AppBackend>,
    get_extensions: F,
    get_verbose: V,
    on_toggle_verbose: crate::ui::ChangeCallback,
) -> impl IntoElement
where
    F: Fn() -> Vec<ExtensionItem> + Clone + 'static,
    V: Fn() -> bool + Clone + 'static,
{
    let max_bytes = signal(DEFAULT_LOG_READ_BYTES);
    let min_level = signal(SharedString::from("all"));
    let scope_filter = signal(SharedString::from("all"));
    let query = signal(String::new());
    let debounced_query = signal(String::new());
    let page = signal(DiagnosticLogPage {
        path: String::new(),
        total_bytes: 0,
        loaded_bytes: 0,
        start_offset: 0,
        has_more: false,
        truncated_by_line_cap: false,
        lines: Vec::new(),
    });
    let load_err = signal(None::<String>);
    let copied = signal(false);
    let copy_gen = stored(0_u64);
    let poll_gen = stored(0_u64);
    let search_gen = stored(0_u64);
    let owner = Owner::current();

    cleanup(move || {
        let _ = poll_gen.try_with(|g| *g += 1);
        let _ = search_gen.try_with(|g| *g += 1);
    });

    let lines_memo: Memo<Rc<Vec<DiagnosticLogLine>>> =
        computed(move || Rc::new(page.with(|p| p.lines.clone())));

    let b_poll = backend.clone();
    effect(move || {
        let is_open = ctrl.open.get();
        let tok = poll_gen
            .try_with(|g| {
                *g += 1;
                *g
            })
            .unwrap_or(0);
        if !is_open {
            let _ = search_gen.try_with(|g| *g += 1);
            let _ = load_err.try_set(None);
            let _ = page.try_set(DiagnosticLogPage {
                path: String::new(),
                total_bytes: 0,
                loaded_bytes: 0,
                start_offset: 0,
                has_more: false,
                truncated_by_line_cap: false,
                lines: Vec::new(),
            });
            return;
        }
        let cur_query = untracked(|| query.try_get()).unwrap_or_default();
        if untracked(|| debounced_query.try_get()).as_deref() != Some(cur_query.as_str()) {
            let _ = debounced_query.try_set(cur_query);
        }
        let b_loop = b_poll.clone();
        let mut last_rev = b_loop.diagnostic_log_revision();
        owner.run(|| {
            spawn(async move {
                loop {
                    timer(Duration::from_millis(500)).await;
                    if !poll_gen.try_with(|g| *g == tok).unwrap_or(false)
                        || !untracked(|| ctrl.open.try_get()).unwrap_or(false)
                    {
                        break;
                    }
                    let rev = b_loop.diagnostic_log_revision();
                    if rev != last_rev {
                        last_rev = rev;
                        let next = untracked(|| ctrl.reload_tick.try_get())
                            .unwrap_or(0)
                            .wrapping_add(1);
                        let _ = ctrl.reload_tick.try_set(next);
                    }
                }
            });
        });
    });

    let b_effect = backend.clone();
    effect(move || {
        let is_open = ctrl.open.get();
        let _tick = ctrl.reload_tick.get();
        let scope = scope_filter.get();
        let level = min_level.get();
        let q = debounced_query.get();
        let window = max_bytes.get();
        if !is_open {
            return;
        }
        let scope_arg = if scope == "all" {
            None
        } else {
            Some(scope.as_ref())
        };
        match b_effect.read_diagnostic_log(
            window,
            Some(level.as_ref()),
            scope_arg,
            Some(q.as_str()),
        ) {
            Ok(p) => {
                let _ = load_err.try_set(None);
                let _ = page.try_set(p);
            }
            Err(e) => {
                let _ = load_err.try_set(Some(e));
            }
        }
    });

    modal_dialog(
        move || ctrl.open.get(),
        move || ctrl.close(),
        move || {
            let b_copy = backend.clone();
            let b_open = backend.clone();
            let b_clear = backend.clone();
            let get_exts = get_extensions.clone();
            let get_verb = get_verbose.clone();
            let on_verb = on_toggle_verbose.clone();
            let _ = crate::i18n::language();

            let header = view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(
                            text(|| t_owned("诊断日志"))
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_primary),
                        )
                        .child(
                            text(move || {
                                page.with(|p| {
                                    let loaded = format_bytes(p.loaded_bytes);
                                    let total = format_bytes(p.total_bytes);
                                    if english() {
                                        SharedString::from(format!(
                                            "{} lines · {} / {}",
                                            p.lines.len(),
                                            loaded,
                                            total
                                        ))
                                    } else {
                                        SharedString::from(format!(
                                            "共 {} 行 · 已加载 {loaded} / {total}",
                                            p.lines.len()
                                        ))
                                    }
                                })
                            })
                            .test_id("diag-log-stats")
                            .text_size(px(11.0))
                            .text_color(text_muted)
                            .number_of_lines(1),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .pr(px(8.0))
                                .mr(px(2.0))
                                .border_r_1()
                                .border_color(move || theme().border)
                                .tooltip(button_tooltip(t_owned(
                                    "开启后记录 Info/Debug、console.log、脚本 stderr 与耗时；关闭时仅记录警告与错误",
                                )))
                                .child(
                                    text(|| t_owned("详细日志"))
                                        .text_size(px(12.0))
                                        .text_color(text_muted),
                                )
                                .child(
                                    view()
                                        .test_id("diag-log-verbose-switch")
                                        .child(apple_switch(
                                            true,
                                            || t_owned("详细日志"),
                                            get_verb,
                                            false,
                                            move |next| on_verb("verboseDiagLog", "", next),
                                        )),
                                ),
                        )
                        .child(
                            icon_button(
                                IconName::RotateCw,
                                || t_owned("刷新"),
                                false,
                                false,
                                false,
                                move || {
                                    ctrl.reload_tick.update(|n| *n = n.wrapping_add(1));
                                },
                            )
                            .test_id("diag-log-refresh-btn"),
                        )
                        .child(
                            choice(
                                Some(IconName::Copy),
                                move || {
                                    if copied.get() {
                                        t_owned("已复制")
                                    } else {
                                        t_owned("复制")
                                    }
                                },
                                false,
                                false,
                                move || {
                                    let payload = page.with_untracked(|p| {
                                        p.lines
                                            .iter()
                                            .map(|l| l.text.as_str())
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    });
                                    if payload.is_empty() {
                                        return;
                                    }
                                    if b_copy.copy_text(&payload) {
                                        copied.set(true);
                                        let tok = copy_gen.with(|g| {
                                            *g += 1;
                                            *g
                                        });
                                        owner.run(|| {
                                            spawn(async move {
                                                timer(Duration::from_millis(1500)).await;
                                                if copy_gen.try_with(|g| *g == tok).unwrap_or(false)
                                                {
                                                    let _ = copied.try_set(false);
                                                }
                                            });
                                        });
                                    }
                                },
                            )
                            .test_id("diag-log-copy-btn"),
                        )
                        .child(
                            icon_button(
                                IconName::ExternalLink,
                                || t_owned("打开文件"),
                                false,
                                false,
                                false,
                                move || {
                                    let _ = b_open.open_diagnostic_log();
                                },
                            )
                            .test_id("diag-log-open-btn"),
                        )
                        .child(
                            icon_button(
                                IconName::Trash,
                                || t_owned("清空"),
                                false,
                                true,
                                false,
                                move || {
                                    if b_clear.clear_diagnostic_log().is_ok() {
                                        max_bytes.set(DEFAULT_LOG_READ_BYTES);
                                        page.update(|p| {
                                            p.total_bytes = 0;
                                            p.loaded_bytes = 0;
                                            p.start_offset = 0;
                                            p.has_more = false;
                                            p.truncated_by_line_cap = false;
                                            p.lines.clear();
                                        });
                                    }
                                },
                            )
                            .test_id("diag-log-clear-btn"),
                        )
                        .child(
                            icon_button(
                                IconName::X,
                                || t_owned("关闭"),
                                false,
                                false,
                                false,
                                move || ctrl.close(),
                            )
                            .test_id("diag-log-close-btn"),
                        ),
                );

            let filters = view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .px_4()
                .py(px(8.0))
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(level_pill(
                            "diag-log-level-all",
                            || t_owned("全部"),
                            move || min_level.get() == "all",
                            move || min_level.set(SharedString::from("all")),
                        ))
                        .child(level_pill(
                            "diag-log-level-warn",
                            || t_owned("警告+"),
                            move || min_level.get() == "warn",
                            move || min_level.set(SharedString::from("warn")),
                        ))
                        .child(level_pill(
                            "diag-log-level-error",
                            || t_owned("仅错误"),
                            move || min_level.get() == "error",
                            move || min_level.set(SharedString::from("error")),
                        )),
                )
                .child(source_picker_popover(scope_filter, get_exts))
                .child(
                    input()
                        .test_id("diag-log-search-input")
                        .flex_1()
                        .min_w(px(140.0))
                        .h(px(28.0))
                        .px(px(10.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().background)
                        .text_size(px(12.0))
                        .text_color(text_primary)
                        .placeholder(t_owned("搜索关键词…").to_string())
                        .value(move || query.get())
                        .on_change(move |v: &str| {
                            let next = v.to_owned();
                            query.set(next.clone());
                            let seq = search_gen
                                .try_with(|g| {
                                    *g = g.wrapping_add(1);
                                    *g
                                })
                                .unwrap_or(0);
                            if next.trim().is_empty() {
                                debounced_query.set(String::new());
                            } else {
                                owner.run(|| {
                                    spawn(async move {
                                        timer(Duration::from_millis(SEARCH_DEBOUNCE_MS)).await;
                                        let still_current = search_gen
                                            .try_with(|g| *g == seq)
                                            .unwrap_or(false)
                                            && untracked(|| ctrl.open.try_get()).unwrap_or(false);
                                        if still_current {
                                            let _ = debounced_query.try_set(next);
                                        }
                                    });
                                });
                            }
                        })
                        .on_submit(move |v: &str| {
                            let next = v.to_owned();
                            let _ = search_gen.try_with(|g| *g = g.wrapping_add(1));
                            query.set(next.clone());
                            debounced_query.set(next);
                        }),
                );

            let log_area = view()
                .flex_1()
                .min_h(px(0.0))
                .p_3()
                .gap(px(8.0))
                .child(when(
                    move || page.with(|p| p.has_more) && max_bytes.get() < MAX_LOG_READ_BYTES,
                    move || {
                        button()
                            .test_id("diag-log-load-earlier-btn")
                            .h(px(28.0))
                            .w_full()
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().card)
                            .hover(|s| {
                                s.bg(AdaptiveColor::new(
                                    rgb(0x000000).opacity(0.04),
                                    rgb(0xFFFFFF).opacity(0.07),
                                ))
                            })
                            .items_center()
                            .justify_center()
                            .on_press(move || {
                                let next = (max_bytes.get_untracked() * 2).min(MAX_LOG_READ_BYTES);
                                max_bytes.set(next);
                            })
                            .child(
                                text(|| t_owned("加载更早日志"))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().primary),
                            )
                    },
                ))
                .child(
                    view()
                        .flex_1()
                        .min_h(px(0.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(AdaptiveColor::new(rgb(0xF6F6F8), rgb(0x161618)))
                        .overflow_hidden()
                        .child(
                            when(
                                move || lines_memo.with(|l| l.is_empty()),
                                move || {
                                    view()
                                        .test_id("diag-log-empty")
                                        .flex_1()
                                        .items_center()
                                        .justify_center()
                                        .p_4()
                                        .child(
                                            text(move || {
                                                if let Some(err) = load_err.get() {
                                                    SharedString::from(format!(
                                                        "{}: {err}",
                                                        tr("读取失败", "Failed to load")
                                                    ))
                                                } else {
                                                    t_owned("暂无日志记录")
                                                }
                                            })
                                            .text_size(px(12.5))
                                            .text_color(move || {
                                                if load_err.get().is_some() {
                                                    theme().destructive
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                        )
                                },
                            )
                            .otherwise(move || {
                                scroll()
                                    .test_id("diag-log-list")
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .p_2()
                                    .child(
                                        list(
                                            move || lines_memo.with(|l| l.len()),
                                            move |at| {
                                                let line_memo = computed(move || {
                                                    lines_memo.with(|l| l.get(at.index()).cloned())
                                                });
                                                dynamic(move || {
                                                    let Some(line) = line_memo.get() else {
                                                        return view().into_element();
                                                    };
                                                    let col = line_color(&line.level);
                                                    view()
                                                        .w_full()
                                                        .px(px(6.0))
                                                        .py(px(1.5))
                                                        .child(
                                                            text(line.text)
                                                                .font_family("monospace")
                                                                .text_size(px(11.5))
                                                                .text_color(col),
                                                        )
                                                        .into_element()
                                                })
                                                .into_element()
                                            },
                                        )
                                        .viewport(ListViewport::Parent)
                                        .key_at(move |i| {
                                            lines_memo.with(|l| {
                                                l.get(i)
                                                    .map(|it| it.id.to_string())
                                                    .unwrap_or_default()
                                            })
                                        })
                                        .estimated_item_size(px(20.0)),
                                    )
                            }),
                        ),
                );

            view()
                .test_id("diag-log-modal")
                .w(px(760.0))
                .max_w(relative(0.94))
                .h(px(540.0))
                .max_h(relative(0.92))
                .rounded(px(14.0))
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_xl()
                .overflow_hidden()
                .child(header)
                .child(filters)
                .child(log_area)
        },
    )
}
