//! Expandable extension description and typed option form.

use std::{collections::HashMap, rc::Rc};

use nsh_base::{SelectItem, theme};
use nsh_core::{element::input, prelude::*};

use crate::{
    backend::{AppBackend, ExtensionField, ExtensionItem},
    i18n::t_owned,
    ui::{
        controls::{
            SegmentedOption, apple_number_input, apple_segmented, apple_select, apple_slider,
            apple_token_picker, choice, insert_token_at_utf16, setting_row,
        },
        icon_picker::IconPickerState,
        icons::IconName,
        installer::InstallerController,
        surface::{text_muted, text_primary},
    },
};

#[allow(clippy::too_many_arguments)]
pub(super) fn number_stepper_row(
    label: SharedString,
    placeholder: String,
    integer: bool,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
    unit: Option<String>,
    get_val: impl Fn() -> String + Clone + 'static,
    set_val: impl Fn(String) + Clone + 'static,
    test_id: Option<String>,
) -> impl IntoElement {
    apple_number_input(
        label,
        placeholder,
        integer,
        min,
        max,
        step,
        unit,
        get_val,
        set_val,
        test_id,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn range_slider_row(
    label: SharedString,
    integer: bool,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
    unit: Option<String>,
    get_val: impl Fn() -> String + Clone + 'static,
    set_val: impl Fn(String) + Clone + 'static,
    test_id: Option<String>,
) -> View {
    let lo = min.unwrap_or(0.0);
    let hi = max.unwrap_or(100.0).max(lo);
    apple_slider(
        label, integer, lo, hi, step, unit, get_val, set_val, test_id,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_options_panel(
    ext: ExtensionItem,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    picker_state: IconPickerState,
    _expanded_id: Signal<Option<String>>,
    drafts: Signal<HashMap<String, String>>,
    option_error: Signal<Option<String>>,
    show_description: bool,
    on_change: crate::ui::ChangeCallback,
) -> View {
    let reset_tick = signal(0_u64);
    let mut box_view = view().gap_3();
    if show_description {
        let desc_raw = ext
            .description
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&ext.id);
        box_view = box_view.child(
            text(t_owned(desc_raw))
                .text_size(px(13.0))
                .text_color(text_muted),
        );
    }

    for field in &ext.fields {
        box_view = box_view.child(render_option_field(
            field.clone(),
            backend.clone(),
            installer.clone(),
            picker_state,
            drafts,
            reset_tick,
        ));
    }

    box_view = box_view.child(when(
        move || option_error.get().is_some(),
        move || {
            text(move || option_error.get().unwrap_or_default())
                .text_size(px(11.5))
                .text_color(move || theme().destructive)
        },
    ));

    let ext_save = ext;
    box_view = box_view.child(when(
        move || !drafts.get().is_empty(),
        move || {
            let ext_for_save = ext_save.clone();
            let on_save = on_change.clone();
            view()
                .flex_row()
                .gap_2()
                .child(choice(
                    None,
                    || t_owned("保存设置"),
                    true,
                    false,
                    move || {
                        let cur = drafts.get_untracked();
                        if let Ok(payload) = serde_json::to_string(&(ext_for_save.id.clone(), cur))
                        {
                            let _ = option_error.try_set(None);
                            let _ = drafts.try_set(HashMap::new());
                            if let Some(cur_tick) = untracked(|| reset_tick.try_get()) {
                                let _ = reset_tick.try_set(cur_tick + 1);
                            }
                            on_save("options", &payload, true);
                        } else {
                            let _ = option_error.try_set(Some(t_owned("保存失败").to_string()));
                        }
                    },
                ))
                .child(choice(
                    None,
                    || t_owned("取消更改"),
                    false,
                    false,
                    move || {
                        let _ = option_error.try_set(None);
                        let _ = drafts.try_set(HashMap::new());
                        if let Some(cur_tick) = untracked(|| reset_tick.try_get()) {
                            let _ = reset_tick.try_set(cur_tick + 1);
                        }
                    },
                ))
        },
    ));

    box_view
}

fn render_description_with_links(raw: &str) -> View {
    let localized = t_owned(raw);
    let segments = parse_description_segments(&localized);
    if !segments
        .iter()
        .any(|s| matches!(s, DescSegment::Link { .. }))
    {
        return view().child(text(localized).text_size(px(12.0)).text_color(text_muted));
    }
    let mut row = view().flex_row().flex_wrap().items_center().gap_x(px(3.0));
    for seg in segments {
        match seg {
            DescSegment::Text(t) => {
                if !t.is_empty() {
                    row = row.child(text(t).text_size(px(12.0)).text_color(text_muted));
                }
            }
            DescSegment::Link { label, url } => {
                let open_target = url.clone();
                row = row.child(
                    nsh_base::button()
                        .cursor_pointer()
                        .on_press(move || {
                            drop(open_url(&open_target));
                        })
                        .child(
                            text(label)
                                .text_size(px(12.0))
                                .text_color(move || theme().primary)
                                .underline(),
                        ),
                );
            }
        }
    }
    row
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DescSegment {
    Text(String),
    Link { label: String, url: String },
}

fn parse_description_segments(raw: &str) -> Vec<DescSegment> {
    let mut out = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() {
        let md_pos = rest.find('[');
        let http_pos = rest.find("https://").or_else(|| rest.find("http://"));
        let pick_md = match (md_pos, http_pos) {
            (Some(mp), Some(hp)) => mp < hp,
            (Some(_), None) => true,
            _ => false,
        };
        if pick_md {
            let mp = md_pos.unwrap();
            if let Some(close_br) = rest[mp + 1..].find("](") {
                let label = &rest[mp + 1..mp + 1 + close_br];
                let after_paren = &rest[mp + 1 + close_br + 2..];
                if let Some(close_p) = after_paren.find(')') {
                    let url = after_paren[..close_p].trim();
                    if url.starts_with("https://") || url.starts_with("http://") {
                        if mp > 0 {
                            out.push(DescSegment::Text(rest[..mp].to_owned()));
                        }
                        out.push(DescSegment::Link {
                            label: label.to_owned(),
                            url: url.to_owned(),
                        });
                        rest = &after_paren[close_p + 1..];
                        continue;
                    }
                }
            }
            out.push(DescSegment::Text(rest[..mp + 1].to_owned()));
            rest = &rest[mp + 1..];
        } else if let Some(hp) = http_pos {
            if hp > 0 {
                out.push(DescSegment::Text(rest[..hp].to_owned()));
            }
            let after = &rest[hp..];
            let end = after
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '，' | '。' | '；'))
                .unwrap_or(after.len());
            let raw_url = &after[..end];
            let trimmed_url = raw_url.trim_end_matches(['.', ',', ';', ':']);
            out.push(DescSegment::Link {
                label: trimmed_url.to_owned(),
                url: trimmed_url.to_owned(),
            });
            let trail = &raw_url[trimmed_url.len()..];
            if !trail.is_empty() {
                out.push(DescSegment::Text(trail.to_owned()));
            }
            rest = &after[end..];
        } else {
            out.push(DescSegment::Text(rest.to_owned()));
            break;
        }
    }
    out
}

fn render_option_field(
    field: ExtensionField,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    picker_state: IconPickerState,
    drafts: Signal<HashMap<String, String>>,
    reset_tick: Signal<u64>,
) -> View {
    let fid = field.id.clone();
    let label_str: SharedString = t_owned(&field.label);
    let hint_text = field.hint.clone();

    if field.kind == "toggle" {
        let fid_get = fid.clone();
        let fid_set = fid;
        let default_v = field.value.unwrap_or_else(|| "0".to_owned());
        let detail = hint_text.as_deref().map(t_owned).unwrap_or_default();
        return view().gap_2().child(setting_row(
            label_str,
            detail,
            move || {
                drafts
                    .get()
                    .get(&fid_get)
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                    .unwrap_or_else(|| default_v == "1" || default_v.eq_ignore_ascii_case("true"))
            },
            move |checked| {
                drafts.update(|m| {
                    m.insert(fid_set.clone(), if checked { "1" } else { "0" }.to_owned());
                });
            },
        ));
    }

    let is_text_like = matches!(field.kind.as_str(), "text" | "multiline");
    let field_tokens = if is_text_like {
        field.tokens.clone().filter(|v| !v.is_empty())
    } else {
        None
    };
    let text_caret = stored(None::<(u32, u32)>);

    let header_row = if let Some(tokens) = field_tokens {
        let fid_get = fid.clone();
        let fid_set = fid.clone();
        let def_tok = field.value.clone().unwrap_or_default();
        view()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                text(label_str.clone())
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(text_primary),
            )
            .child(apple_token_picker(
                tokens,
                move |tok| {
                    let cur = drafts
                        .get_untracked()
                        .get(&fid_get)
                        .cloned()
                        .unwrap_or_else(|| def_tok.clone());
                    let (next, new_caret) = insert_token_at_utf16(&cur, tok, text_caret.get());
                    text_caret.replace(Some((new_caret, new_caret)));
                    drafts.update(|m| {
                        m.insert(fid_set.clone(), next);
                    });
                },
                Some(format!("token-picker-{fid}")),
            ))
    } else {
        view().child(
            text(label_str.clone())
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_primary),
        )
    };

    let mut col = view().gap_2().child(header_row);

    if let Some(hint) = &hint_text {
        col = col.child(render_description_with_links(hint));
    }

    match field.kind.as_str() {
        "heading" => col,

        "list" => col.child(super::list_option::render_list_option(
            field,
            backend,
            installer,
            picker_state,
            drafts,
            reset_tick,
        )),

        "number" => {
            let fid_g = fid.clone();
            let fid_s = fid.clone();
            let default_v = field.value.unwrap_or_default();
            col.child(number_stepper_row(
                label_str,
                hint_text.unwrap_or_default(),
                field.integer,
                field.min,
                field.max,
                field.step,
                field.unit,
                move || {
                    drafts
                        .get()
                        .get(&fid_g)
                        .cloned()
                        .unwrap_or_else(|| default_v.clone())
                },
                move |next| {
                    drafts.update(|m| {
                        m.insert(fid_s.clone(), next);
                    });
                },
                Some(format!("number-option-{fid}")),
            ))
        }

        "range" => {
            let fid_g = fid.clone();
            let fid_s = fid.clone();
            let default_v = field.value.unwrap_or_default();
            col.child(range_slider_row(
                label_str,
                field.integer,
                field.min,
                field.max,
                field.step,
                field.unit,
                move || {
                    drafts
                        .get()
                        .get(&fid_g)
                        .cloned()
                        .unwrap_or_else(|| default_v.clone())
                },
                move |next| {
                    drafts.update(|m| {
                        m.insert(fid_s.clone(), next);
                    });
                },
                Some(format!("range-option-{fid}")),
            ))
        }

        "choice" => {
            let choices = field.choices.unwrap_or_default();
            if choices.is_empty() {
                return col;
            }
            let use_segmented = choices.len() <= 4
                && choices
                    .iter()
                    .all(|c| t_owned(&c.label).chars().count() <= 12);
            let fid_get = fid.clone();
            let fid_set = fid;
            let default_v = field.value.unwrap_or_default();

            let control: AnyElement = if use_segmented {
                let opts: Vec<SegmentedOption> = choices
                    .into_iter()
                    .map(|c| SegmentedOption::new(c.value, t_owned(&c.label)))
                    .collect();
                apple_segmented(
                    true,
                    None,
                    opts,
                    move || {
                        SharedString::from(
                            drafts
                                .get()
                                .get(&fid_get)
                                .cloned()
                                .unwrap_or_else(|| default_v.clone()),
                        )
                    },
                    || false,
                    move |next| {
                        drafts.update(|m| {
                            m.insert(fid_set.clone(), next.to_owned());
                        });
                    },
                )
                .into_element()
            } else {
                let items: Vec<SelectItem> = choices
                    .into_iter()
                    .map(|c| SelectItem::new(c.value, t_owned(&c.label)))
                    .collect();
                apple_select(
                    items,
                    move || {
                        SharedString::from(
                            drafts
                                .get()
                                .get(&fid_get)
                                .cloned()
                                .unwrap_or_else(|| default_v.clone()),
                        )
                    },
                    label_str,
                    false,
                    None,
                    move |next| {
                        drafts.update(|m| {
                            m.insert(fid_set.clone(), next.to_owned());
                        });
                    },
                )
                .into_element()
            };

            col.child(control)
        }

        "path" => {
            let fid_get = fid.clone();
            let fid_set = fid.clone();
            let fid_browse = fid;
            let default_v = field.value.unwrap_or_default();
            let filters_json = serde_json::to_string(&field.filters.unwrap_or_default())
                .unwrap_or_else(|_| "[]".to_owned());
            col.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        input()
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(36.0))
                            .px_3()
                            .rounded_md()
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().background)
                            .text_color(text_primary)
                            .label(label_str)
                            .value(move || {
                                drafts
                                    .get()
                                    .get(&fid_get)
                                    .cloned()
                                    .unwrap_or_else(|| default_v.clone())
                            })
                            .on_change(move |v: &str| {
                                drafts.update(|m| {
                                    m.insert(fid_set.clone(), v.to_owned());
                                });
                            }),
                    )
                    .child(choice(
                        Some(IconName::Folder),
                        || t_owned("浏览"),
                        false,
                        false,
                        move || {
                            let b = backend.clone();
                            let flt = filters_json.clone();
                            let fkey = fid_browse.clone();
                            installer.spawn_shell_task(async move {
                                let picked = b.pick_file_path(flt).await;
                                let trimmed = picked.trim();
                                if !trimmed.is_empty()
                                    && let Some(mut map) = untracked(|| drafts.try_get())
                                {
                                    map.insert(fkey, trimmed.to_owned());
                                    let _ = drafts.try_set(map);
                                }
                            });
                        },
                    )),
            )
        }

        "secret" => {
            let fid_get = fid.clone();
            let fid_set = fid.clone();
            let fid_clear = fid.clone();
            let fid_hint = fid;
            let configured = field.configured;
            let mut row = view().flex_row().items_center().gap_2().child(
                input()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(36.0))
                    .px_3()
                    .rounded_md()
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().background)
                    .text_color(text_primary)
                    .masked(true)
                    .placeholder(move || {
                        if configured {
                            t_owned("已配置（留空保持不变，输入新值覆盖）").to_string()
                        } else {
                            t_owned("输入密钥...").to_string()
                        }
                    })
                    .label(label_str)
                    .value(move || drafts.get().get(&fid_get).cloned().unwrap_or_default())
                    .on_change(move |v: &str| {
                        let val = v.to_owned();
                        drafts.update(|m| {
                            if val.is_empty() {
                                m.remove(&fid_set);
                            } else {
                                m.insert(fid_set.clone(), val);
                            }
                        });
                    }),
            );
            if configured {
                row = row.child(choice(
                    None,
                    || t_owned("清除"),
                    false,
                    false,
                    move || {
                        drafts.update(|m| {
                            m.insert(fid_clear.clone(), String::new());
                        });
                    },
                ));
            }
            let clear_notice = when(
                move || configured && drafts.get().get(&fid_hint).is_some_and(|v| v.is_empty()),
                || {
                    text(|| t_owned("已标记清除，保存设置后生效。"))
                        .text_size(px(11.5))
                        .text_color(text_muted)
                },
            );
            col.child(row).child(clear_notice)
        }

        "multiline" => {
            let fid_get = fid.clone();
            let fid_set = fid;
            let default_v = field.value.unwrap_or_default();
            col.child(
                input()
                    .min_h(px(68.0))
                    .max_h(px(200.0))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().background)
                    .text_color(text_primary)
                    .multiline(true)
                    .label(label_str)
                    .value(move || {
                        drafts
                            .get()
                            .get(&fid_get)
                            .cloned()
                            .unwrap_or_else(|| default_v.clone())
                    })
                    .on_selection_change(move |sel: &nsh_core::prelude::Selection| {
                        text_caret.replace(Some((sel.start, sel.end)));
                    })
                    .on_change(move |v: &str| {
                        drafts.update(|m| {
                            m.insert(fid_set.clone(), v.to_owned());
                        });
                    }),
            )
        }

        _ => {
            let fid_get = fid.clone();
            let fid_set = fid;
            let default_v = field.value.unwrap_or_default();
            col.child(
                input()
                    .min_h(px(36.0))
                    .px_3()
                    .rounded_md()
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().background)
                    .text_color(text_primary)
                    .label(label_str)
                    .value(move || {
                        drafts
                            .get()
                            .get(&fid_get)
                            .cloned()
                            .unwrap_or_else(|| default_v.clone())
                    })
                    .on_selection_change(move |sel: &nsh_core::prelude::Selection| {
                        text_caret.replace(Some((sel.start, sel.end)));
                    })
                    .on_change(move |v: &str| {
                        drafts.update(|m| {
                            m.insert(fid_set.clone(), v.to_owned());
                        });
                    }),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_markdown_and_bare_links_in_option_descriptions() {
        let segs = parse_description_segments(
            "Get a key at [OpenAI](https://platform.openai.com) or https://example.com.",
        );
        assert_eq!(
            segs,
            vec![
                DescSegment::Text("Get a key at ".into()),
                DescSegment::Link {
                    label: "OpenAI".into(),
                    url: "https://platform.openai.com".into()
                },
                DescSegment::Text(" or ".into()),
                DescSegment::Link {
                    label: "https://example.com".into(),
                    url: "https://example.com".into()
                },
                DescSegment::Text(".".into()),
            ]
        );
    }
}
