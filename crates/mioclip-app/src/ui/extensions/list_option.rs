//! Generic schema-driven editor for `type: list` extension options.

use std::{collections::HashMap, rc::Rc};

use mioclip_ext::{
    list_item::{list_item_is_enabled, resolve_list_item_display},
    model::{ListFieldDef, ListFieldKind},
};
use nsh_base::{SelectItem, button, theme};
use nsh_core::{element::input, prelude::*};
use serde_json::{Map, Value};

use crate::{
    backend::{AppBackend, ExtensionField, ListSubField},
    i18n::{t_owned, tr},
    ui::{
        action_bar::custom_text_caption,
        controls::{
            SegmentedOption, apple_segmented, apple_select, apple_switch, choice, icon_button,
            setting_row,
        },
        icon_picker::{IconPickerState, IconPickerTarget},
        icons::{IconName, icon, resolve_icon_name, svg_icon, valid_inline_svg},
        installer::InstallerController,
        surface::{text_muted, text_primary},
    },
};

fn parse_list_items(raw: &str) -> Vec<Map<String, Value>> {
    serde_json::from_str::<Vec<Map<String, Value>>>(raw).unwrap_or_default()
}

fn read_list_items(
    fid: &str,
    default_json: &str,
    drafts: Signal<HashMap<String, String>>,
) -> Vec<Map<String, Value>> {
    let raw = drafts
        .get()
        .get(fid)
        .cloned()
        .unwrap_or_else(|| default_json.to_owned());
    parse_list_items(&raw)
}

fn read_list_items_untracked(
    fid: &str,
    default_json: &str,
    drafts: Signal<HashMap<String, String>>,
) -> Vec<Map<String, Value>> {
    let raw = untracked(|| drafts.try_get())
        .and_then(|m| m.get(fid).cloned())
        .unwrap_or_else(|| default_json.to_owned());
    parse_list_items(&raw)
}

fn mutate_list_items(
    fid: &str,
    default_json: &str,
    drafts: Signal<HashMap<String, String>>,
    f: impl FnOnce(&mut Vec<Map<String, Value>>),
) {
    let Some(mut map) = untracked(|| drafts.try_get()) else {
        return;
    };
    let raw = map
        .get(fid)
        .cloned()
        .unwrap_or_else(|| default_json.to_owned());
    let mut items = parse_list_items(&raw);
    f(&mut items);
    if let Ok(serialized) = serde_json::to_string(&items) {
        map.insert(fid.to_owned(), serialized);
        let _ = drafts.try_set(map);
    }
}

fn to_ext_fields(sub_fields: &[ListSubField]) -> Vec<ListFieldDef> {
    sub_fields
        .iter()
        .map(|f| {
            let kind = match f.kind.as_str() {
                "toggle" => ListFieldKind::Boolean,
                "choice" => {
                    let choices = f.choices.as_deref().unwrap_or(&[]);
                    ListFieldKind::Multiple {
                        values: choices.iter().map(|c| c.value.clone()).collect(),
                        labels: choices.iter().map(|c| c.label.clone()).collect(),
                    }
                }
                "path" => ListFieldKind::Path {
                    filters: f.filters.clone().unwrap_or_default(),
                },
                "icon" => ListFieldKind::Icon {
                    fallback_field: f.fallback_field.clone(),
                },
                "number" => ListFieldKind::Number {
                    integer: f.integer,
                    min: f.min,
                    max: f.max,
                    step: f.step,
                    unit: f.unit.clone(),
                },
                "range" => ListFieldKind::Range {
                    integer: f.integer,
                    min: f.min.unwrap_or(0.0),
                    max: f.max.unwrap_or(100.0),
                    step: f.step,
                    unit: f.unit.clone(),
                },
                "multiline" => ListFieldKind::String {
                    multiline: true,
                    tokens: Vec::new(),
                },
                _ => ListFieldKind::String {
                    multiline: false,
                    tokens: Vec::new(),
                },
            };
            ListFieldDef {
                identifier: f.id.clone(),
                label: Some(f.label.clone()),
                placeholder: f.placeholder.clone(),
                default_value: f.default_value.clone(),
                required: f.required,
                kind,
            }
        })
        .collect()
}

fn default_row_map(sub_fields: &[ListSubField]) -> Map<String, Value> {
    let mut row = Map::new();
    row.insert("enabled".to_owned(), Value::Bool(true));
    for f in sub_fields {
        let val = match f.kind.as_str() {
            "toggle" => Value::String(f.default_value.clone().unwrap_or_else(|| "0".to_owned())),
            "choice" => {
                let first = f
                    .default_value
                    .clone()
                    .or_else(|| {
                        f.choices
                            .as_ref()
                            .and_then(|c| c.first().map(|x| x.value.clone()))
                    })
                    .unwrap_or_default();
                Value::String(first)
            }
            "range" => Value::String(f.default_value.clone().unwrap_or_else(|| {
                crate::ui::controls::format_number_value(f.min.unwrap_or(0.0), f.integer)
            })),
            _ => Value::String(f.default_value.clone().unwrap_or_default()),
        };
        row.insert(f.id.clone(), val);
    }
    row
}

fn row_string(row: Option<&Map<String, Value>>, key: &str, default_val: Option<&str>) -> String {
    row.and_then(|m| m.get(key))
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Bool(b) => Some(if *b { "1" } else { "0" }.to_owned()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| default_val.unwrap_or("").to_owned())
}

fn render_item_glyph(
    ext_fields: &[ListFieldDef],
    row: &Map<String, Value>,
    row_idx: usize,
    icon_sub_id: &str,
) -> (AnyElement, String, Option<String>, Option<String>) {
    let raw_icon = row_string(Some(row), icon_sub_id, None).trim().to_owned();
    let (resolved_icon, tooltip_title) =
        resolve_list_item_display(ext_fields, row, None, row_idx, Some(icon_sub_id), None);

    let custom_icon = (!raw_icon.is_empty()).then_some(raw_icon.clone());
    // When no explicit icon is saved, default preview is the auto-derived caption (`text:...`).
    let default_icon = if custom_icon.is_some() {
        let mut without_icon = row.clone();
        without_icon.insert(icon_sub_id.to_owned(), Value::String(String::new()));
        let (fallback, _) = resolve_list_item_display(
            ext_fields,
            &without_icon,
            None,
            row_idx,
            Some(icon_sub_id),
            None,
        );
        fallback
    } else {
        resolved_icon.clone()
    };

    let glyph: AnyElement = if !raw_icon.is_empty() {
        if let Some(svg_raw) = valid_inline_svg(Some(&raw_icon)) {
            svg_icon(svg_raw, 15.0, text_primary).into_element()
        } else if let Some((prefix, name)) =
            crate::backend::iconify::parse_iconify_id(Some(&raw_icon))
        {
            if let Some(svg_raw) = crate::backend::iconify::get_cached_svg(&prefix, &name) {
                svg_icon(svg_raw, 15.0, text_primary).into_element()
            } else {
                crate::backend::iconify::prefetch_iconify_icon(&prefix, &name);
                let fallback_name = resolve_icon_name(Some(&raw_icon));
                dynamic(move || {
                    let _ = crate::backend::iconify::icon_cache_revision();
                    if let Some(svg_raw) = crate::backend::iconify::get_cached_svg(&prefix, &name) {
                        svg_icon(svg_raw, 15.0, text_primary).into_element()
                    } else if let Some(name) = fallback_name {
                        icon(name, 15.0, 2.0, text_primary).into_element()
                    } else {
                        text("Aa")
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_muted)
                            .into_element()
                    }
                })
                .into_element()
            }
        } else if let Some(cap) = custom_text_caption(Some(&raw_icon)) {
            text(SharedString::from(cap))
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_primary)
                .number_of_lines(1)
                .into_element()
        } else if let Some(name) = resolve_icon_name(Some(&raw_icon)) {
            icon(name, 15.0, 2.0, text_primary).into_element()
        } else {
            text("Aa")
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_muted)
                .into_element()
        }
    } else if let Some(cap) = resolved_icon
        .as_deref()
        .and_then(|s| custom_text_caption(Some(s)))
        .filter(|cap| !cap.starts_with('#'))
    {
        text(SharedString::from(cap))
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text_primary)
            .number_of_lines(1)
            .into_element()
    } else {
        text("Aa")
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text_muted)
            .into_element()
    };

    (glyph, tooltip_title, custom_icon, default_icon)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_list_option(
    field: ExtensionField,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    picker_state: IconPickerState,
    drafts: Signal<HashMap<String, String>>,
    reset_tick: Signal<u64>,
) -> View {
    let fid = field.id.clone();
    let default_json = field.value.clone().unwrap_or_else(|| "[]".to_owned());
    let sub_fields = Rc::new(field.list_fields.clone().unwrap_or_default());
    let ext_fields = Rc::new(to_ext_fields(&sub_fields));
    let item_label_str = field
        .item_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| t_owned(s).to_string())
        .unwrap_or_else(|| tr("条目", "Item").to_owned());

    let struct_rev = signal(0_u64);
    let icon_sub_field = sub_fields.iter().find(|f| f.kind == "icon").cloned();

    let fid_list = fid.clone();
    let def_list = default_json.clone();
    let subs_list = Rc::clone(&sub_fields);
    let exts_list = Rc::clone(&ext_fields);
    let lbl_list = item_label_str.clone();

    let list_body = dynamic(move || {
        let _ = struct_rev.get();
        let _ = reset_tick.get();
        let items = read_list_items_untracked(&fid_list, &def_list, drafts);

        if items.is_empty() {
            let empty_lbl = lbl_list.clone();
            return view()
                .px_3()
                .py_3()
                .rounded_md()
                .border_1()
                .border_color(move || theme().border)
                .child(
                    text(move || {
                        SharedString::from(format!("{} {}", tr("暂无", "No"), empty_lbl.as_str()))
                    })
                    .text_size(px(12.0))
                    .text_color(text_muted),
                )
                .into_element();
        }

        let item_count = items.len();
        let mut stack = view().gap_2();

        for row_idx in 0..item_count {
            let fid_en_chk = fid_list.clone();
            let def_en_chk = def_list.clone();
            let row_enabled = move || {
                let cur = read_list_items(&fid_en_chk, &def_en_chk, drafts);
                cur.get(row_idx).is_none_or(list_item_is_enabled)
            };
            let row_enabled_style = row_enabled.clone();
            let mut card = view()
                .p_3()
                .gap_2()
                .rounded(px(10.0))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.08),
                    rgb(0xFFFFFF).opacity(0.10),
                ))
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.02),
                    rgb(0xFFFFFF).opacity(0.03),
                ))
                .style_when(move || !row_enabled_style(), |s| s.opacity(0.60));

            // Header bar: optional live icon tile + row title/index + reorder/delete buttons
            let mut header = view().flex_row().items_center().justify_between().gap_2();
            let mut left = view().flex_row().items_center().gap_2();

            if let Some(icon_sub) = &icon_sub_field {
                let icon_sub_id = icon_sub.id.clone();
                let icon_sub_id_press = icon_sub.id.clone();
                let fid_glyph = fid_list.clone();
                let def_glyph = def_list.clone();
                let exts_glyph = Rc::clone(&exts_list);
                let fid_pick = fid_list.clone();
                let def_pick = def_list.clone();
                let exts_pick = Rc::clone(&exts_list);
                let lbl_pick = lbl_list.clone();

                let icon_btn = button()
                    .test_id(&format!("list-item-icon-{fid_list}-{row_idx}"))
                    .w(px(30.0))
                    .h(px(30.0))
                    .rounded(px(8.0))
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.08),
                        rgb(0xFFFFFF).opacity(0.12),
                    ))
                    .bg(move || theme().background)
                    .hover(|s| {
                        s.border_color(move || theme().primary.opacity(0.45))
                            .bg(move || theme().primary.opacity(0.06))
                    })
                    .active(|s| s.opacity(0.75))
                    .accessibility_label(move || {
                        Some(SharedString::from(tr(
                            "点击更换图标，留空自动使用摘要文字",
                            "Click to choose icon; leave empty to use summary text",
                        )))
                    })
                    .on_press(move || {
                        let cur_items = read_list_items_untracked(&fid_pick, &def_pick, drafts);
                        let Some(cur_row) = cur_items.get(row_idx) else {
                            return;
                        };
                        let raw_icon = row_string(Some(cur_row), &icon_sub_id_press, None)
                            .trim()
                            .to_owned();
                        let (_, title, custom_icon, default_icon) =
                            render_item_glyph(&exts_pick, cur_row, row_idx, &icon_sub_id_press);
                        let target_title = if title.is_empty() {
                            format!("{lbl_pick} #{}", row_idx + 1)
                        } else {
                            title
                        };
                        let fid_cb = fid_pick.clone();
                        let def_cb = def_pick.clone();
                        let icon_id_cb = icon_sub_id_press.clone();
                        picker_state.open_with_callback(
                            IconPickerTarget {
                                id: format!("list:{fid_cb}:{row_idx}"),
                                title: target_title,
                                icon: (!raw_icon.is_empty()).then_some(raw_icon),
                                custom_icon,
                                default_icon,
                            },
                            Rc::new(move |next_val| {
                                mutate_list_items(&fid_cb, &def_cb, drafts, |rows| {
                                    if let Some(target_row) = rows.get_mut(row_idx) {
                                        target_row
                                            .insert(icon_id_cb.clone(), Value::String(next_val));
                                    }
                                });
                                if let Some(v) = untracked(|| struct_rev.try_get()) {
                                    let _ = struct_rev.try_set(v.wrapping_add(1));
                                }
                            }),
                        );
                    })
                    .child(dynamic(move || {
                        let cur_items = read_list_items(&fid_glyph, &def_glyph, drafts);
                        let empty_row = Map::new();
                        let row_ref = cur_items.get(row_idx).unwrap_or(&empty_row);
                        let (glyph, _, _, _) =
                            render_item_glyph(&exts_glyph, row_ref, row_idx, &icon_sub_id);
                        glyph
                    }));
                left = left.child(icon_btn);
            }

            left = left.child(
                text(SharedString::from(format!("{lbl_list} #{}", row_idx + 1)))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text_muted),
            );

            let fid_tog = fid_list.clone();
            let def_tog = def_list.clone();
            let lbl_tog = lbl_list.clone();
            let fid_up = fid_list.clone();
            let def_up = def_list.clone();
            let fid_dn = fid_list.clone();
            let def_dn = def_list.clone();
            let fid_rm = fid_list.clone();
            let def_rm = def_list.clone();

            let actions = view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(apple_switch(
                    true,
                    move || {
                        SharedString::from(format!(
                            "{} {} #{}",
                            tr("启用", "Enable"),
                            lbl_tog.as_str(),
                            row_idx + 1
                        ))
                    },
                    row_enabled,
                    false,
                    move |checked| {
                        mutate_list_items(&fid_tog, &def_tog, drafts, |rows| {
                            if let Some(r) = rows.get_mut(row_idx) {
                                r.insert("enabled".to_owned(), Value::Bool(checked));
                            }
                        });
                    },
                ))
                .child(
                    icon_button(
                        IconName::ArrowUp,
                        move || SharedString::from(tr("上移", "Move up")),
                        false,
                        false,
                        row_idx == 0,
                        move || {
                            if row_idx > 0 {
                                mutate_list_items(&fid_up, &def_up, drafts, |rows| {
                                    if row_idx < rows.len() {
                                        rows.swap(row_idx - 1, row_idx);
                                    }
                                });
                                struct_rev.update(|v| *v += 1);
                            }
                        },
                    )
                    .test_id(&format!("list-item-up-{fid_list}-{row_idx}")),
                )
                .child(
                    icon_button(
                        IconName::ArrowDown,
                        move || SharedString::from(tr("下移", "Move down")),
                        false,
                        false,
                        row_idx + 1 >= item_count,
                        move || {
                            mutate_list_items(&fid_dn, &def_dn, drafts, |rows| {
                                if row_idx + 1 < rows.len() {
                                    rows.swap(row_idx, row_idx + 1);
                                }
                            });
                            struct_rev.update(|v| *v += 1);
                        },
                    )
                    .test_id(&format!("list-item-down-{fid_list}-{row_idx}")),
                )
                .child(
                    icon_button(
                        IconName::Trash,
                        move || t_owned("删除"),
                        false,
                        true,
                        false,
                        move || {
                            mutate_list_items(&fid_rm, &def_rm, drafts, |rows| {
                                if row_idx < rows.len() {
                                    rows.remove(row_idx);
                                }
                            });
                            struct_rev.update(|v| *v += 1);
                        },
                    )
                    .test_id(&format!("list-item-del-{fid_list}-{row_idx}")),
                );

            header = header.child(left).child(actions);
            card = card.child(header);

            // Render each non-icon sub-field from the schema
            for sub in subs_list.iter() {
                if sub.kind == "icon" {
                    continue;
                }
                let sub_id = sub.id.clone();
                let sub_label: SharedString = t_owned(&sub.label);
                let sub_placeholder = sub
                    .placeholder
                    .as_deref()
                    .map(|p| t_owned(p).to_string())
                    .unwrap_or_default();
                let sub_def = sub.default_value.clone();
                let fid_sub = fid_list.clone();
                let def_sub = def_list.clone();

                let control: View = match sub.kind.as_str() {
                    "toggle" => {
                        let fid_g = fid_sub.clone();
                        let def_g = def_sub.clone();
                        let sid_g = sub_id.clone();
                        let dval_g = sub_def.clone();
                        let fid_s = fid_sub;
                        let def_s = def_sub;
                        let sid_s = sub_id;
                        view().child(setting_row(
                            sub_label,
                            sub_placeholder,
                            move || {
                                let cur = read_list_items(&fid_g, &def_g, drafts);
                                let raw = row_string(cur.get(row_idx), &sid_g, dval_g.as_deref());
                                raw == "1" || raw.eq_ignore_ascii_case("true")
                            },
                            move |checked| {
                                let next = if checked { "1" } else { "0" }.to_owned();
                                mutate_list_items(&fid_s, &def_s, drafts, |rows| {
                                    if let Some(r) = rows.get_mut(row_idx) {
                                        r.insert(sid_s.clone(), Value::String(next));
                                    }
                                });
                            },
                        ))
                    }
                    "choice" => {
                        let choices = sub.choices.clone().unwrap_or_default();
                        let use_segmented = choices.len() <= 4
                            && choices
                                .iter()
                                .all(|c| t_owned(&c.label).chars().count() <= 12);
                        let fid_g = fid_sub.clone();
                        let def_g = def_sub.clone();
                        let sid_g = sub_id.clone();
                        let dval_g = sub_def.clone();
                        let fid_s = fid_sub;
                        let def_s = def_sub;
                        let sid_s = sub_id;

                        let picker: AnyElement = if use_segmented {
                            let opts: Vec<SegmentedOption> = choices
                                .into_iter()
                                .map(|c| SegmentedOption::new(c.value, t_owned(&c.label)))
                                .collect();
                            apple_segmented(
                                true,
                                None,
                                opts,
                                move || {
                                    let cur = read_list_items(&fid_g, &def_g, drafts);
                                    SharedString::from(row_string(
                                        cur.get(row_idx),
                                        &sid_g,
                                        dval_g.as_deref(),
                                    ))
                                },
                                || false,
                                move |next| {
                                    mutate_list_items(&fid_s, &def_s, drafts, |rows| {
                                        if let Some(r) = rows.get_mut(row_idx) {
                                            r.insert(sid_s.clone(), Value::String(next.to_owned()));
                                        }
                                    });
                                },
                            )
                            .into_element()
                        } else {
                            let items_sel: Vec<SelectItem> = choices
                                .into_iter()
                                .map(|c| SelectItem::new(c.value, t_owned(&c.label)))
                                .collect();
                            apple_select(
                                items_sel,
                                move || {
                                    let cur = read_list_items(&fid_g, &def_g, drafts);
                                    SharedString::from(row_string(
                                        cur.get(row_idx),
                                        &sid_g,
                                        dval_g.as_deref(),
                                    ))
                                },
                                sub_label.clone(),
                                false,
                                None,
                                move |next| {
                                    mutate_list_items(&fid_s, &def_s, drafts, |rows| {
                                        if let Some(r) = rows.get_mut(row_idx) {
                                            r.insert(sid_s.clone(), Value::String(next.to_owned()));
                                        }
                                    });
                                },
                            )
                            .into_element()
                        };
                        view()
                            .gap_1()
                            .child(
                                text(sub_label)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_muted),
                            )
                            .child(picker)
                    }
                    "path" => {
                        let fid_g = fid_sub.clone();
                        let def_g = def_sub.clone();
                        let sid_g = sub_id.clone();
                        let dval_g = sub_def.clone();
                        let fid_s = fid_sub.clone();
                        let def_s = def_sub.clone();
                        let sid_s = sub_id.clone();
                        let filters_json =
                            serde_json::to_string(&sub.filters.clone().unwrap_or_default())
                                .unwrap_or_else(|_| "[]".to_owned());
                        let b = backend.clone();
                        let inst = installer.clone();
                        let sid_b = sub_id;
                        view()
                            .gap_1()
                            .child(
                                text(sub_label.clone())
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_muted),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        input()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .min_h(px(34.0))
                                            .px_3()
                                            .rounded_md()
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .bg(move || theme().background)
                                            .text_color(text_primary)
                                            .placeholder(sub_placeholder)
                                            .label(sub_label)
                                            .value(move || {
                                                let cur = read_list_items(&fid_g, &def_g, drafts);
                                                row_string(
                                                    cur.get(row_idx),
                                                    &sid_g,
                                                    dval_g.as_deref(),
                                                )
                                            })
                                            .on_change(move |v: &str| {
                                                mutate_list_items(&fid_s, &def_s, drafts, |rows| {
                                                    if let Some(r) = rows.get_mut(row_idx) {
                                                        r.insert(
                                                            sid_s.clone(),
                                                            Value::String(v.to_owned()),
                                                        );
                                                    }
                                                });
                                            }),
                                    )
                                    .child(choice(
                                        Some(IconName::Folder),
                                        || t_owned("浏览"),
                                        false,
                                        false,
                                        move || {
                                            let b = b.clone();
                                            let flt = filters_json.clone();
                                            let fkey = fid_sub.clone();
                                            let dflt = def_sub.clone();
                                            let skey = sid_b.clone();
                                            inst.spawn_shell_task(async move {
                                                let picked = b.pick_file_path(flt).await;
                                                let trimmed = picked.trim();
                                                if !trimmed.is_empty() {
                                                    mutate_list_items(
                                                        &fkey,
                                                        &dflt,
                                                        drafts,
                                                        |rows| {
                                                            if let Some(r) = rows.get_mut(row_idx) {
                                                                r.insert(
                                                                    skey,
                                                                    Value::String(
                                                                        trimmed.to_owned(),
                                                                    ),
                                                                );
                                                            }
                                                        },
                                                    );
                                                }
                                            });
                                        },
                                    )),
                            )
                    }
                    "number" => {
                        let fid_g = fid_sub.clone();
                        let def_g = def_sub.clone();
                        let sid_g = sub_id.clone();
                        let dval_g = sub_def.clone();
                        let fid_s = fid_sub;
                        let def_s = def_sub;
                        let sid_s = sub_id;
                        view()
                            .gap_1()
                            .child(
                                text(sub_label.clone())
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_muted),
                            )
                            .child(super::options::number_stepper_row(
                                sub_label,
                                sub_placeholder,
                                sub.integer,
                                sub.min,
                                sub.max,
                                sub.step,
                                sub.unit.clone(),
                                move || {
                                    let cur = read_list_items(&fid_g, &def_g, drafts);
                                    row_string(cur.get(row_idx), &sid_g, dval_g.as_deref())
                                },
                                move |next| {
                                    mutate_list_items(&fid_s, &def_s, drafts, |rows| {
                                        if let Some(r) = rows.get_mut(row_idx) {
                                            r.insert(sid_s.clone(), Value::String(next));
                                        }
                                    });
                                },
                                Some(format!("list-item-field-{fid_list}-{row_idx}-{}", sub.id)),
                            ))
                    }
                    "range" => {
                        let fid_g = fid_sub.clone();
                        let def_g = def_sub.clone();
                        let sid_g = sub_id.clone();
                        let dval_g = sub_def.clone();
                        let fid_s = fid_sub;
                        let def_s = def_sub;
                        let sid_s = sub_id;
                        view()
                            .gap_1()
                            .child(
                                text(sub_label.clone())
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_muted),
                            )
                            .child(super::options::range_slider_row(
                                sub_label,
                                sub.integer,
                                sub.min,
                                sub.max,
                                sub.step,
                                sub.unit.clone(),
                                move || {
                                    let cur = read_list_items(&fid_g, &def_g, drafts);
                                    row_string(cur.get(row_idx), &sid_g, dval_g.as_deref())
                                },
                                move |next| {
                                    mutate_list_items(&fid_s, &def_s, drafts, |rows| {
                                        if let Some(r) = rows.get_mut(row_idx) {
                                            r.insert(sid_s.clone(), Value::String(next));
                                        }
                                    });
                                },
                                Some(format!("list-item-field-{fid_list}-{row_idx}-{}", sub.id)),
                            ))
                    }
                    kind => {
                        let is_multi = kind == "multiline";
                        let fid_g = fid_sub.clone();
                        let def_g = def_sub.clone();
                        let sid_g = sub_id.clone();
                        let dval_g = sub_def.clone();
                        let fid_tok = fid_sub.clone();
                        let def_tok = def_sub.clone();
                        let sid_tok = sub_id.clone();
                        let dval_tok = sub_def.clone();
                        let fid_s = fid_sub;
                        let def_s = def_sub;
                        let sid_s = sub_id;
                        let sub_caret = stored(None::<(u32, u32)>);
                        let mut inp = input()
                            .test_id(&format!("list-item-field-{fid_list}-{row_idx}-{}", sub.id))
                            .min_h(px(if is_multi { 60.0 } else { 34.0 }))
                            .px_3()
                            .rounded_md()
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().background)
                            .text_color(text_primary)
                            .placeholder(sub_placeholder)
                            .label(sub_label.clone())
                            .value(move || {
                                let cur = read_list_items(&fid_g, &def_g, drafts);
                                row_string(cur.get(row_idx), &sid_g, dval_g.as_deref())
                            })
                            .on_selection_change(move |sel: &nsh_core::prelude::Selection| {
                                sub_caret.replace(Some((sel.start, sel.end)));
                            })
                            .on_change(move |v: &str| {
                                mutate_list_items(&fid_s, &def_s, drafts, |rows| {
                                    if let Some(r) = rows.get_mut(row_idx) {
                                        r.insert(sid_s.clone(), Value::String(v.to_owned()));
                                    }
                                });
                            });
                        if is_multi {
                            inp = inp.max_h(px(160.0)).py_2().multiline(true);
                        }
                        let show_sub_label =
                            subs_list.iter().filter(|f| f.kind != "icon").count() > 1;
                        let sub_tokens = sub.tokens.clone().filter(|v| !v.is_empty());
                        let mut wrap = view().gap_1();
                        if let Some(tokens) = sub_tokens {
                            let picker = crate::ui::controls::apple_token_picker(
                                tokens,
                                move |tok| {
                                    let cur_rows =
                                        read_list_items_untracked(&fid_tok, &def_tok, drafts);
                                    let cur = row_string(
                                        cur_rows.get(row_idx),
                                        &sid_tok,
                                        dval_tok.as_deref(),
                                    );
                                    let (next, new_caret) =
                                        crate::ui::controls::insert_token_at_utf16(
                                            &cur,
                                            tok,
                                            sub_caret.get(),
                                        );
                                    sub_caret.replace(Some((new_caret, new_caret)));
                                    mutate_list_items(&fid_tok, &def_tok, drafts, |rows| {
                                        if let Some(r) = rows.get_mut(row_idx) {
                                            r.insert(sid_tok.clone(), Value::String(next));
                                        }
                                    });
                                },
                                Some(format!("list-token-picker-{fid_list}-{row_idx}-{}", sub.id)),
                            );
                            let mut hdr =
                                view().flex_row().items_center().justify_between().gap_2();
                            if show_sub_label {
                                hdr = hdr.child(
                                    text(sub_label)
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(text_muted),
                                );
                            } else {
                                hdr = hdr.child(view().flex_1());
                            }
                            wrap = wrap.child(hdr.child(picker));
                        } else if show_sub_label {
                            wrap = wrap.child(
                                text(sub_label)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_muted),
                            );
                        }
                        wrap.child(inp)
                    }
                };
                card = card.child(control);
            }

            stack = stack.child(card);
        }

        stack.into_element()
    });

    let fid_add = fid.clone();
    let def_add = default_json;
    let subs_add = sub_fields;
    let lbl_add = item_label_str;

    view().gap_2().child(list_body).child(
        view().flex_row().child(
            choice(
                Some(IconName::Plus),
                move || SharedString::from(format!("{}{}", tr("添加", "Add "), lbl_add.as_str())),
                false,
                false,
                move || {
                    mutate_list_items(&fid_add, &def_add, drafts, |rows| {
                        if rows.len() < 50 {
                            rows.push(default_row_map(&subs_add));
                        }
                    });
                    struct_rev.update(|v| *v += 1);
                },
            )
            .test_id(&format!("list-add-{fid}")),
        ),
    )
}
