//! Reusable styled controls and button tooltips built on `nsh-base`.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_base::{
    ButtonElement, ComboboxElement, PopoverEvent, SelectEntry, SelectGroup, SelectItem,
    SliderValue, TooltipElement, button, combobox, dialog, number_input, popover, select, slider,
    switch, theme, tooltip,
};
use nsh_core::prelude::*;

use crate::backend::TokenChoice;
use crate::i18n::{t, t_owned};
use crate::ui::icons::{IconName, icon};
use crate::ui::surface::{is_frosted_glass, text_muted, text_primary};

/// Convert a UTF-16 code-unit offset into a valid UTF-8 byte index in `s`,
/// clamping cleanly to `s.len()` and never splitting a Unicode scalar value.
fn utf16_to_byte_index(s: &str, utf16_offset: u32) -> usize {
    let target = utf16_offset as usize;
    let mut u16_pos = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        let ch_u16 = ch.len_utf16();
        if u16_pos + ch_u16 > target {
            return byte_idx;
        }
        u16_pos += ch_u16;
        if u16_pos == target {
            return byte_idx + ch.len_utf8();
        }
    }
    s.len()
}

/// Splice `token` into `current` at the UTF-16 caret/selection range (or append
/// when `selection` is `None`). Returns `(updated_text, new_caret_utf16)`.
pub fn insert_token_at_utf16(
    current: &str,
    token: &str,
    selection: Option<(u32, u32)>,
) -> (String, u32) {
    let (start_byte, end_byte) = match selection {
        Some((a, b)) => {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            (
                utf16_to_byte_index(current, lo),
                utf16_to_byte_index(current, hi),
            )
        }
        None => (current.len(), current.len()),
    };
    let mut out = String::with_capacity(current.len() + token.len());
    out.push_str(&current[..start_byte]);
    out.push_str(token);
    out.push_str(&current[end_byte..]);
    let caret_u16 = out[..start_byte + token.len()].encode_utf16().count() as u32;
    (out, caret_u16)
}

pub fn apple_token_picker(
    tokens: Vec<TokenChoice>,
    on_insert: impl Fn(&str) + 'static,
    test_id: Option<String>,
) -> impl IntoElement {
    let open = signal(false);
    let pop_placement = signal(Placement::Bottom);
    let max_list_h = signal(280.0_f32);
    let on_insert: Rc<dyn Fn(&str)> = Rc::new(on_insert);

    let mut trigger_btn = button()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.09),
            rgb(0xFFFFFF).opacity(0.13),
        ))
        .bg(AdaptiveColor::new(
            rgb(0x000000).opacity(0.04),
            rgb(0xFFFFFF).opacity(0.08),
        ))
        .hover(|s| {
            s.bg(AdaptiveColor::new(
                rgb(0x000000).opacity(0.08),
                rgb(0xFFFFFF).opacity(0.14),
            ))
        })
        .active(|s| s.opacity(0.72))
        .focus_visible(|s| s.border_color(move || theme().primary))
        .accessibility_label(move || Some(SharedString::from(t("Insert variable"))))
        .child(icon(IconName::Plus, 11.0, 2.2, || {
            AdaptiveColor::rgb(0x007AFF, 0x64B5FF)
        }))
        .child(
            text(move || SharedString::from(t("Insert variable")))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .number_of_lines(1)
                .text_color(text_primary),
        )
        .child(icon(IconName::ChevronDown, 10.5, 2.0, || {
            AdaptiveColor::rgb(0x6E6E73, 0xB8B8BE)
        }));

    if let Some(id) = test_id {
        trigger_btn = trigger_btn.test_id(&id);
    }

    // Group tokens preserving declaration order.
    let mut groups: Vec<(Option<String>, Vec<TokenChoice>)> = Vec::new();
    for tok in tokens {
        let g = tok
            .group
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let Some((_, list)) = groups.iter_mut().find(|(name, _)| *name == g) {
            list.push(tok);
        } else {
            groups.push((g, vec![tok]));
        }
    }

    let mut content = view().gap(px(1.0));
    for (g_idx, (group_name, items)) in groups.into_iter().enumerate() {
        if g_idx > 0 {
            content = content.child(view().h(px(1.0)).mx(px(8.0)).my(px(4.0)).bg(
                AdaptiveColor::new(rgb(0x000000).opacity(0.07), rgb(0xFFFFFF).opacity(0.10)),
            ));
        }
        if let Some(name) = group_name {
            content = content.child(
                view().px(px(8.0)).pt(px(4.0)).pb(px(2.0)).child(
                    text(t_owned(&name))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_muted),
                ),
            );
        }
        for tok in items {
            let tok_val = tok.token.clone();
            let on_ins = on_insert.clone();
            let mut label_col = view().flex_1().min_w(px(0.0)).gap(px(1.0)).child(
                text(t_owned(&tok.label))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .number_of_lines(1)
                    .text_color(text_primary),
            );
            if let Some(hint) = tok.hint.as_deref().filter(|s| !s.trim().is_empty()) {
                label_col = label_col.child(
                    text(hint.to_owned())
                        .text_size(px(10.5))
                        .number_of_lines(1)
                        .text_color(text_muted),
                );
            }
            content = content.child(
                button()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .hover(|s| {
                        s.bg(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.06),
                            rgb(0xFFFFFF).opacity(0.12),
                        ))
                    })
                    .active(|s| s.opacity(0.75))
                    .on_press(move || {
                        let _ = open.try_set(false);
                        on_ins(&tok_val);
                    })
                    .child(label_col)
                    .child(
                        view()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(5.0))
                            .bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.055),
                                rgb(0xFFFFFF).opacity(0.10),
                            ))
                            .child(
                                text(tok.token)
                                    .text_size(px(10.5))
                                    .font_family("monospace")
                                    .number_of_lines(1)
                                    .text_color(AdaptiveColor::rgb(0x3A3A3C, 0xE5E5EA)),
                            ),
                    ),
            );
        }
    }

    popover()
        .open(move || Some(open.get()))
        .on_open_change(move |ev: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = ev {
                if *next {
                    let _ = pop_placement.try_set(Placement::Bottom);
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
                if *placed == Placement::Bottom {
                    let room_below = (win_h - bounds.origin.y.0 - 16.0).max(0.0);
                    let room_above = (bounds.origin.y.0 - 34.0 - 16.0).max(0.0);
                    if room_below < 260.0 && room_above > room_below {
                        let _ = pop_placement.try_set(Placement::Top);
                        let h = (room_above - 12.0).clamp(140.0, 290.0);
                        if (h - cur_max_h).abs() > 1.0 {
                            let _ = max_list_h.try_set(h);
                        }
                    } else {
                        let h = (room_below - 12.0).clamp(120.0, 290.0);
                        if (h - cur_max_h).abs() > 1.0 {
                            let _ = max_list_h.try_set(h);
                        }
                    }
                } else {
                    let room_above = (bounds.bottom().0 - 16.0).max(0.0);
                    let h = (room_above - 12.0).clamp(120.0, 290.0);
                    if (h - cur_max_h).abs() > 1.0 {
                        let _ = max_list_h.try_set(h);
                    }
                }
            }
        })
        .placement(move || pop_placement.get())
        .align(Align::End)
        .offset(px(5.0))
        .margin(px(12.0))
        .popup_style(move |s| {
            s.w(px(304.0))
                .max_h(move || px(max_list_h.get() + 12.0))
                .rounded(px(11.0))
                .p(px(5.0))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.10),
                    rgb(0xFFFFFF).opacity(0.13),
                ))
                .bg(AdaptiveColor::new(
                    rgb(0xFFFFFF).opacity(0.97),
                    rgb(0x2C2C2E).opacity(0.97),
                ))
                .shadow_lg()
        })
        .trigger(trigger_btn)
        .child(scroll().max_h(move || px(max_list_h.get())).child(content))
}

pub fn format_number_value(v: f64, integer: bool) -> String {
    if !v.is_finite() {
        return "0".to_owned();
    }
    if integer {
        return format!("{}", v.round() as i64);
    }
    let s = format!("{v:.6}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn format_value_with_unit(formatted_num: &str, unit: Option<&str>) -> String {
    let Some(u) = unit.map(str::trim).filter(|u| !u.is_empty()) else {
        return formatted_num.to_owned();
    };
    let no_space = u.starts_with('%')
        || u.starts_with('°')
        || u.starts_with('×')
        || u.starts_with('′')
        || u.starts_with('″');
    if no_space {
        format!("{formatted_num}{u}")
    } else {
        format!("{formatted_num} {u}")
    }
}

#[allow(clippy::too_many_arguments)]
pub fn apple_number_input(
    label: impl Into<SharedString>,
    placeholder: impl Into<String>,
    integer: bool,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
    unit: Option<String>,
    get_val: impl Fn() -> String + Clone + 'static,
    set_val: impl Fn(String) + Clone + 'static,
    test_id: Option<String>,
) -> impl IntoElement {
    let label_str: SharedString = label.into();
    let placeholder_str = placeholder.into();
    let effective_step = step.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
    let get_val_for_num = get_val.clone();
    let get_val_for_blur = get_val.clone();
    let get_val_for_dec_dis = get_val.clone();
    let get_val_for_inc_dis = get_val.clone();
    let set_val_for_change = set_val.clone();
    let set_val_for_submit = set_val.clone();
    let set_val_for_blur = set_val.clone();
    let normalize_bound = move |v: f64| -> String {
        let mut n = v;
        if let Some(lo) = min {
            n = n.max(lo);
        }
        if let Some(hi) = max {
            n = n.min(hi);
        }
        format_number_value(n, integer)
    };
    let dec_id = test_id.as_ref().map(|id| format!("{id}-dec"));
    let inc_id = test_id.as_ref().map(|id| format!("{id}-inc"));

    let mut dec_icon = view()
        .w_full()
        .h_full()
        .items_center()
        .justify_center()
        .child(icon(IconName::Minus, 13.0, 2.0, move || {
            let at_min = min.is_some_and(|lo| {
                get_val_for_dec_dis()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .is_some_and(|n| n <= lo)
            });
            if at_min {
                theme().muted_foreground
            } else {
                theme().foreground
            }
        }));
    if let Some(id) = dec_id {
        dec_icon = dec_icon.test_id(&id);
    }

    let mut inc_icon = view()
        .w_full()
        .h_full()
        .items_center()
        .justify_center()
        .child(icon(IconName::Plus, 13.0, 2.0, move || {
            let at_max = max.is_some_and(|hi| {
                get_val_for_inc_dis()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .is_some_and(|n| n >= hi)
            });
            if at_max {
                theme().muted_foreground
            } else {
                theme().foreground
            }
        }));
    if let Some(id) = inc_id {
        inc_icon = inc_icon.test_id(&id);
    }

    let step_btn_bg = move || {
        if is_frosted_glass() {
            AdaptiveColor::new(rgb(0x000000).opacity(0.03), rgb(0xFFFFFF).opacity(0.04))
        } else {
            AdaptiveColor::new(rgb(0x000000).opacity(0.025), rgb(0xFFFFFF).opacity(0.045))
        }
    };
    let hairline =
        move || AdaptiveColor::new(rgb(0x000000).opacity(0.08), rgb(0xFFFFFF).opacity(0.10));

    let has_unit = unit
        .as_deref()
        .map(str::trim)
        .is_some_and(|u| !u.is_empty());

    let mut el = number_input()
        .controls_right(false)
        .flex_row()
        .items_center()
        .w(px(192.0))
        .h(px(32.0))
        .rounded(px(8.0))
        .overflow_hidden()
        .border_1()
        .shadow_2xs()
        .bg(move || {
            if is_frosted_glass() {
                AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.65), rgb(0xFFFFFF).opacity(0.09))
            } else {
                AdaptiveColor::new(rgb(0xFFFFFF), rgb(0xFFFFFF).opacity(0.08))
            }
        })
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.11),
            rgb(0xFFFFFF).opacity(0.13),
        ))
        .focus_within(|s| s.border_color(move || theme().primary))
        .accessibility_label(label_str)
        .placeholder(placeholder_str)
        .min(min)
        .max(max)
        .step(effective_step)
        .value(move || {
            get_val_for_num()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
        })
        .on_change(move |next: &Option<f64>| {
            let s = next
                .map(|v| format_number_value(v, integer && v.fract() == 0.0))
                .unwrap_or_default();
            set_val_for_change(s);
        })
        .on_submit(move |next: &Option<f64>| {
            if let Some(v) = next.filter(|v| v.is_finite()) {
                let normalized = normalize_bound(v);
                set_val_for_submit(normalized);
            }
        })
        .on_blur(move || {
            let raw = get_val_for_blur();
            if let Some(v) = raw.trim().parse::<f64>().ok().filter(|v| v.is_finite()) {
                let normalized = normalize_bound(v);
                if raw.trim() != normalized {
                    set_val_for_blur(normalized);
                }
            }
        })
        .input_class(if has_unit {
            "flex-1 min-w-12 h-full pl-2.5 pr-1 text-[13px] font-medium text-right"
        } else {
            "flex-1 min-w-12 h-full px-3 text-[13px] font-medium text-right"
        })
        .input_style(|s| s.tabular_nums().text_color(text_primary))
        .decrement_button_class(
            "hover:bg-black/[0.06] dark:hover:bg-white/[0.11] active:opacity-70 disabled:opacity-30",
        )
        .decrement_button_style(move |s| {
            s.w(px(32.0))
                .h_full()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .border_r_1()
                .border_r_color(hairline)
                .bg(step_btn_bg)
        })
        .decrement_button(dec_icon)
        .increment_button_class(
            "hover:bg-black/[0.06] dark:hover:bg-white/[0.11] active:opacity-70 disabled:opacity-30",
        )
        .increment_button_style(move |s| {
            s.w(px(32.0))
                .h_full()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .border_l_1()
                .border_l_color(hairline)
                .bg(step_btn_bg)
        })
        .increment_button(inc_icon);

    if let Some(u) = unit.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        el = el.suffix(
            view()
                .h_full()
                .items_center()
                .justify_center()
                .pr(px(10.0))
                .child(
                    text(u.to_owned())
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(AdaptiveColor::rgb(0x5C5C62, 0xB8B8BE)),
                ),
        );
    }

    if let Some(id) = test_id {
        el = el.test_id(&id);
    }

    el
}

#[allow(clippy::too_many_arguments)]
pub fn apple_slider(
    label: impl Into<SharedString>,
    integer: bool,
    min: f64,
    max: f64,
    step: Option<f64>,
    unit: Option<String>,
    get_val: impl Fn() -> String + Clone + 'static,
    set_val: impl Fn(String) + Clone + 'static,
    test_id: Option<String>,
) -> View {
    let label_str: SharedString = label.into();
    let effective_max = if max >= min { max } else { min };
    let effective_step = step.filter(|s| s.is_finite() && *s > 0.0).unwrap_or({
        if integer {
            1.0
        } else if (effective_max - min) <= 2.0 {
            0.05
        } else {
            1.0
        }
    });

    let get_for_slider = get_val.clone();
    let get_for_input = get_val.clone();
    let get_for_blur = get_val;
    let set_for_slider = set_val.clone();
    let set_for_change = set_val.clone();
    let set_for_submit = set_val.clone();
    let set_for_blur = set_val;
    let parse_clamped = move |raw: &str| -> f64 {
        raw.trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .unwrap_or(min)
            .clamp(min, effective_max)
    };

    let mut sl = slider()
        .w_full()
        .min(min)
        .max(effective_max)
        .step(effective_step)
        .value(move || Some(SliderValue::Single(parse_clamped(&get_for_slider()))))
        .accessibility_label(label_str.clone())
        .on_change(move |val: &SliderValue| {
            set_for_slider(format_number_value(val.end(), integer));
        })
        .track_style(|s| s.w_full().h(px(24.0)).px(px(9.0)).justify_center())
        .indicator_style(|s| {
            s.w_full()
                .h(px(4.0))
                .rounded_full()
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.16),
                    rgb(0xFFFFFF).opacity(0.18),
                ))
        })
        .range_style(|s| s.rounded_full().bg(move || theme().primary))
        .thumb_class("hover:scale-105 data-dragging:scale-110 active:scale-110 focus-visible:border-2 focus-visible:border-primary motion-reduce:scale-100")
        .thumb_style(move |s| {
            let base = s
                .w(px(18.0))
                .h(px(18.0))
                .rounded_full()
                .bg(rgb(0xFFFFFF))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.14),
                    rgb(0xFFFFFF).opacity(0.24),
                ))
                .shadow_sm();
            if reduce_motion() {
                base.transition_none()
            } else {
                base.transition_transform().duration(120.0)
            }
        });

    let input_test_id = test_id.as_ref().map(|id| format!("{id}-input"));
    if let Some(id) = test_id {
        sl = sl.test_id(&id);
    }

    let min_caption = format_value_with_unit(&format_number_value(min, integer), unit.as_deref());
    let max_caption = format_value_with_unit(
        &format_number_value(effective_max, integer),
        unit.as_deref(),
    );
    let unit_trimmed = unit
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_owned);
    let has_unit = unit_trimmed.is_some();

    let mut num_input = number_input()
        .controls_right(false)
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .w(px(if has_unit { 90.0 } else { 76.0 }))
        .h(px(28.0))
        .rounded(px(7.0))
        .overflow_hidden()
        .border_1()
        .shadow_2xs()
        .bg(move || {
            if is_frosted_glass() {
                AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.65), rgb(0xFFFFFF).opacity(0.09))
            } else {
                AdaptiveColor::new(rgb(0xFFFFFF), rgb(0xFFFFFF).opacity(0.08))
            }
        })
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.11),
            rgb(0xFFFFFF).opacity(0.13),
        ))
        .focus_within(|s| s.border_color(move || theme().primary))
        .accessibility_label(format!("{label_str} 数值"))
        .min(Some(min))
        .max(Some(effective_max))
        .step(effective_step)
        .value(move || {
            get_for_input()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
        })
        .on_change(move |next: &Option<f64>| {
            let s = next
                .map(|v| format_number_value(v, integer && v.fract() == 0.0))
                .unwrap_or_default();
            set_for_change(s);
        })
        .on_submit(move |next: &Option<f64>| {
            let clamped = next
                .filter(|v| v.is_finite())
                .unwrap_or(min)
                .clamp(min, effective_max);
            set_for_submit(format_number_value(clamped, integer));
        })
        .on_blur(move || {
            let raw = get_for_blur();
            let clamped = parse_clamped(&raw);
            let normalized = format_number_value(clamped, integer);
            if raw.trim() != normalized {
                set_for_blur(normalized);
            }
        })
        .input_class(if has_unit {
            "flex-1 min-w-8 h-full pl-2 pr-1 text-[12px] font-semibold text-right"
        } else {
            "flex-1 min-w-8 h-full px-2 text-[12px] font-semibold text-right"
        })
        .input_style(|s| s.tabular_nums().text_color(text_primary))
        .decrement_button_style(|s| s.hidden())
        .increment_button_style(|s| s.hidden());

    if let Some(u) = unit_trimmed {
        num_input = num_input.suffix(
            view()
                .h_full()
                .items_center()
                .justify_center()
                .pr(px(7.0))
                .child(
                    text(u)
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(AdaptiveColor::rgb(0x5C5C62, 0xB8B8BE)),
                ),
        );
    }

    if let Some(id) = input_test_id {
        num_input = num_input.test_id(&id);
    }

    view()
        .flex_row()
        .items_start()
        .gap_3()
        .child(
            view().flex_1().min_w(px(0.0)).gap(px(2.0)).child(sl).child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(2.0))
                    .child(
                        text(min_caption)
                            .text_size(px(10.5))
                            .tabular_nums()
                            .text_color(text_muted),
                    )
                    .child(
                        text(max_caption)
                            .text_size(px(10.5))
                            .tabular_nums()
                            .text_color(text_muted),
                    ),
            ),
        )
        .child(num_input)
}

pub fn button_tooltip_with_delay(
    label: impl IntoReactive<SharedString>,
    delay_ms: f64,
) -> TooltipElement {
    let sc = crate::ui::surface::ui_scale();
    tooltip()
        .placement(Placement::Bottom)
        .delay(delay_ms)
        .offset(px(6.0 * sc))
        .min_h(px(26.0 * sc))
        .justify_center()
        .rounded(px(7.0 * sc))
        .px(px(9.0 * sc))
        .py(px(4.0 * sc))
        .bg(rgb(0x1A1A1C))
        .border_1()
        .border_color(rgb(0xFFFFFF).opacity(0.16))
        .shadow_md()
        .child(
            text(label)
                .whitespace_nowrap()
                .text_size(px(12.0 * sc))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(0xF0F0F2)),
        )
}

pub fn button_tooltip(label: impl IntoReactive<SharedString>) -> TooltipElement {
    button_tooltip_with_delay(label, 260.0)
}

pub fn wrapping_tooltip(label: impl IntoReactive<SharedString>) -> TooltipElement {
    let sc = crate::ui::surface::ui_scale();
    tooltip()
        .placement(Placement::Bottom)
        .delay(260.0)
        .offset(px(6.0 * sc))
        .max_w(px(320.0 * sc))
        .min_h(px(26.0 * sc))
        .justify_center()
        .rounded(px(7.0 * sc))
        .px(px(9.0 * sc))
        .py(px(4.0 * sc))
        .bg(rgb(0x1A1A1C))
        .border_1()
        .border_color(rgb(0xFFFFFF).opacity(0.16))
        .shadow_md()
        .child(
            text(label)
                .text_size(px(12.0 * sc))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(0xF0F0F2)),
        )
}

pub fn apple_switch(
    small: bool,
    a11y_label: impl IntoReactive<SharedString>,
    checked: impl IntoReactive<bool>,
    disabled: impl IntoReactive<bool>,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    let (track_w, track_h, thumb_sz, shift) = if small {
        (34.0, 20.0, 16.0, 14.0)
    } else {
        (42.0, 24.0, 20.0, 18.0)
    };
    let label_rx = a11y_label.into_reactive();
    let checked_rx = checked.into_reactive();
    let disabled_rx = disabled.into_reactive();
    let success = move || theme().color("success").unwrap_or_else(|| theme().primary);

    switch()
        .checked(move || checked_rx.get())
        .disabled(move || disabled_rx.get())
        .accessibility_label(move || Some(label_rx.get()))
        .on_change(move |val: &bool| on_change(*val))
        .track_class("disabled:opacity-45")
        .thumb_class(
            "group-active/nsh-switch:scale-x-125 motion-reduce:group-active/nsh-switch:scale-x-100",
        )
        .track_style(move |s| {
            let base = s
                .w(px(track_w))
                .h(px(track_h))
                .rounded_full()
                .p(px(2.0))
                .bg(AdaptiveColor::new(
                    rgb(0xE5E5EA),
                    rgb(0xFFFFFF).opacity(0.18),
                ))
                .checked(move |s| s.bg(success));
            if reduce_motion() {
                base.transition_none()
            } else {
                base.transition_colors().duration(200.0)
            }
        })
        .thumb_style(move |s| {
            let base = s
                .w(px(thumb_sz))
                .h(px(thumb_sz))
                .rounded_full()
                .bg(rgb(0xFFFFFF))
                .shadow_xs()
                .origin_left()
                .checked(move |s| s.origin_right().translate_x(px(shift)));
            if reduce_motion() {
                base.transition_none()
            } else {
                base.transition_transform().duration(200.0)
            }
        })
}

pub fn update_dot_color() -> AdaptiveColor {
    AdaptiveColor::new(rgb(0xFF453A).opacity(0.80), rgb(0xFF6961).opacity(0.82))
}

pub fn update_indicator_dot(size: f32) -> View {
    view()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .rounded_full()
        .bg(update_dot_color())
}

#[derive(Clone)]
pub struct SegmentedOption {
    pub value: SharedString,
    pub label: SharedString,
    pub dot: Option<Rc<dyn Fn() -> bool>>,
    pub dot_test_id: Option<&'static str>,
    pub test_id: Option<SharedString>,
}

impl SegmentedOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            dot: None,
            dot_test_id: None,
            test_id: None,
        }
    }

    pub fn with_dot(mut self, test_id: &'static str, show: impl Fn() -> bool + 'static) -> Self {
        self.dot = Some(Rc::new(show));
        self.dot_test_id = Some(test_id);
        self
    }

    pub fn with_test_id(mut self, test_id: impl Into<SharedString>) -> Self {
        self.test_id = Some(test_id.into());
        self
    }
}

pub fn apple_segmented(
    small: bool,
    width: Option<f32>,
    options: Vec<SegmentedOption>,
    selected_value: impl Fn() -> SharedString + 'static,
    disabled: impl Fn() -> bool + 'static,
    on_change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    apple_segmented_inner(
        small,
        width,
        false,
        options,
        selected_value,
        disabled,
        on_change,
    )
}

pub fn apple_segmented_auto(
    small: bool,
    options: Vec<SegmentedOption>,
    selected_value: impl Fn() -> SharedString + 'static,
    disabled: impl Fn() -> bool + 'static,
    on_change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    apple_segmented_inner(
        small,
        None,
        true,
        options,
        selected_value,
        disabled,
        on_change,
    )
}

fn apple_segmented_inner(
    small: bool,
    width: Option<f32>,
    auto_width: bool,
    options: Vec<SegmentedOption>,
    selected_value: impl Fn() -> SharedString + 'static,
    disabled: impl Fn() -> bool + 'static,
    on_change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let selected_fn: Rc<dyn Fn() -> SharedString> = Rc::new(selected_value);
    let disabled_fn: Rc<dyn Fn() -> bool> = Rc::new(disabled);
    let on_change: Rc<dyn Fn(&str)> = Rc::new(on_change);
    let options_for_pill = options.clone();

    let count = options.len();
    let seg_widths = Rc::new(RefCell::new(vec![0.0_f32; count]));
    let layout_ready = signal(0_u64);
    let pill_x = animated_value(0.0_f32);
    let pill_w = signal(0.0_f32);
    let padding = 3.0_f32;

    let selected_for_effect = selected_fn.clone();
    let seg_widths_for_effect = seg_widths.clone();
    let last_layout_rev = Rc::new(Cell::new(0_u64));
    effect(move || {
        let rev = layout_ready.get();
        let cur = selected_for_effect();
        let widths = seg_widths_for_effect.borrow();
        if widths.is_empty() || !widths.iter().all(|&w| w > 0.0) {
            return;
        }
        let idx = options_for_pill
            .iter()
            .position(|o| o.value == cur)
            .unwrap_or(0);
        let target_w = widths.get(idx).copied().unwrap_or(0.0);
        let target_x = widths.iter().take(idx).copied().sum::<f32>();
        drop(widths);

        let cur_w = pill_w.get_untracked();
        let is_first = cur_w <= 0.0;
        let layout_changed = rev != last_layout_rev.get();
        last_layout_rev.set(rev);

        if target_w > 0.0 {
            if is_first || layout_changed || reduce_motion() {
                pill_x.set(target_x);
            } else {
                let spring = Spring::from_stiffness(380.0).damping_ratio(0.86);
                let _ = pill_x.spring(target_x, spring);
            }
            if (cur_w - target_w).abs() > 0.5 || is_first {
                pill_w.set(target_w);
            }
        }
    });

    let height = if small { 30.0 } else { 34.0 };

    let mut track = view()
        .relative()
        .flex_row()
        .items_center()
        .h(px(height))
        .rounded(px(10.0))
        .p(px(padding))
        .bg(AdaptiveColor::new(
            rgb(0x000000).opacity(0.06),
            rgb(0x000000).opacity(0.28),
        ))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.04),
            rgb(0xFFFFFF).opacity(0.07),
        ));

    if auto_width {
        track = track.max_w_full();
    } else if let Some(w) = width {
        track = track.w(px(w)).max_w_full();
    }

    let disabled_style_fn = disabled_fn.clone();
    track = track.style_when(move || disabled_style_fn(), |s| s.opacity(0.55));

    let pill = view()
        .pointer_events(PointerEvents::None)
        .absolute()
        .top(px(padding))
        .bottom(px(padding))
        .left(px(padding))
        .rounded(px(7.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.05),
            rgb(0xFFFFFF).opacity(0.13),
        ))
        .shadow_xs()
        .bg(move || {
            if is_frosted_glass() {
                AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.72), rgb(0xFFFFFF).opacity(0.18))
            } else {
                AdaptiveColor::rgb(0xFFFFFF, 0x48484C)
            }
        })
        .w(move || px(pill_w.get()))
        .bind_translate_x(&pill_x);

    track = track.child(when(move || pill_w.get() > 0.0, move || pill.clone()));

    for (seg_idx, opt) in options.into_iter().enumerate() {
        let val = opt.value.clone();
        let val_active = val.clone();
        let val_press = val.clone();
        let sel_a = selected_fn.clone();
        let sel_b = selected_fn.clone();
        let dis_press = disabled_fn.clone();
        let on_ch = on_change.clone();
        let seg_widths_for_seg = seg_widths.clone();

        let is_active = move || sel_a() == val_active;
        let is_active_text = move || sel_b() == val;

        let mut seg = view()
            .min_w(px(0.0))
            .overflow_hidden()
            .flex_row()
            .gap(px(5.0))
            .h_full()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .role(AccessibilityRole::Tab)
            .accessible(true)
            .label(opt.label.clone());
        if let Some(tid) = &opt.test_id {
            seg = seg.test_id(tid.as_str());
        }
        seg = seg
            .on_layout(move |ev: &Bounds<Points>| {
                let w = ev.size.width.0;
                if !w.is_finite() || w < 0.0 {
                    return;
                }
                let changed = {
                    let mut widths = seg_widths_for_seg.borrow_mut();
                    if let Some(slot) = widths.get_mut(seg_idx) {
                        if (w - *slot).abs() > 0.5 {
                            *slot = w;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if changed && let Some(rev) = untracked(|| layout_ready.try_get()) {
                    let _ = layout_ready.try_set(rev.wrapping_add(1));
                }
            })
            .style_when(
                move || pill_w.get() <= 0.0 && is_active(),
                |s| {
                    s.bg(move || {
                        if is_frosted_glass() {
                            AdaptiveColor::new(
                                rgb(0xFFFFFF).opacity(0.72),
                                rgb(0xFFFFFF).opacity(0.18),
                            )
                        } else {
                            AdaptiveColor::rgb(0xFFFFFF, 0x3A3A3D)
                        }
                    })
                },
            )
            .on_press(move || {
                if !dis_press() {
                    on_ch(val_press.as_ref());
                }
            })
            .child(
                text(opt.label)
                    .text_size(px(if small { 12.0 } else { 13.0 }))
                    .whitespace_nowrap()
                    .min_w(px(0.0))
                    .truncate()
                    .style_with(move |s| {
                        if is_active_text() {
                            s.font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_primary())
                        } else {
                            s.font_weight(FontWeight::MEDIUM)
                                .text_color(AdaptiveColor::rgb(0x515156, 0x98989D))
                        }
                    })
                    .hover(|s| s.text_color(AdaptiveColor::rgb(0x1D1D1F, 0xF5F5F7))),
            );

        if auto_width {
            seg = seg.flex_shrink_1().px(px(if small { 10.0 } else { 14.0 }));
        } else {
            seg = seg.flex_1().px_2();
        }

        if let Some(dot_fn) = opt.dot {
            let dot_tid = opt.dot_test_id;
            seg = seg.child(when(
                move || dot_fn(),
                move || {
                    let mut d = update_indicator_dot(5.5)
                        .accessible(true)
                        .label(move || crate::i18n::t_owned("Update available"));
                    if let Some(tid) = dot_tid {
                        d = d.test_id(tid);
                    }
                    d
                },
            ));
        }

        track = track.child(seg);
    }

    track
}

pub fn apple_select(
    items: Vec<SelectItem>,
    value: impl Fn() -> SharedString + 'static,
    a11y_label: impl IntoReactive<SharedString>,
    disabled: impl IntoReactive<bool>,
    width: Option<f32>,
    on_change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    let items_title = items.clone();
    let val_fn: Rc<dyn Fn() -> SharedString> = Rc::new(value);
    let val_trigger = val_fn.clone();
    let val_prop = val_fn.clone();
    let val_item = val_fn.clone();

    let mut trigger_view = view()
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .border_1()
        .shadow_2xs()
        .overflow_hidden()
        .bg(move || {
            if is_frosted_glass() {
                AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.58), rgb(0xFFFFFF).opacity(0.10))
            } else {
                AdaptiveColor::new(rgb(0xFFFFFF), rgb(0xFFFFFF).opacity(0.11))
            }
        })
        .border_color(move || {
            if is_frosted_glass() {
                AdaptiveColor::new(rgb(0x000000).opacity(0.09), rgb(0xFFFFFF).opacity(0.13))
            } else {
                AdaptiveColor::new(rgb(0x000000).opacity(0.12), rgb(0xFFFFFF).opacity(0.13))
            }
        })
        .hover(|s| {
            s.bg(move || {
                if is_frosted_glass() {
                    AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.76), rgb(0xFFFFFF).opacity(0.15))
                } else {
                    AdaptiveColor::new(rgb(0xFAFAFC), rgb(0xFFFFFF).opacity(0.15))
                }
            })
        })
        .child(
            text(move || {
                let cur = val_trigger();
                items_title
                    .iter()
                    .find(|i| i.value == cur)
                    .map(|i| i.title.clone())
                    .unwrap_or(cur)
            })
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(text_primary)
            .flex_1()
            .min_w(px(0.0))
            .truncate(),
        )
        .child(
            view()
                .flex_shrink_0()
                .child(icon(IconName::ChevronDown, 13.0, 1.8, move || {
                    theme().muted_foreground
                })),
        );

    if let Some(w) = width {
        trigger_view = trigger_view.w(px(w));
    }

    let a11y_rx = a11y_label.into_reactive();
    let disabled_rx = disabled.into_reactive();
    let disabled_style_rx = disabled_rx.clone();
    trigger_view = trigger_view.style_with(move |s| {
        if disabled_style_rx.get() {
            s.opacity(0.55)
        } else {
            s
        }
    });

    select()
        .items(items)
        .value(move || Some(val_prop()))
        .disabled(move || disabled_rx.get())
        .accessibility_label(move || Some(a11y_rx.get()))
        .on_change(move |next: &Option<SharedString>| {
            if let Some(v) = next {
                on_change(v.as_ref());
            }
        })
        .popup_style(|s| {
            let sc = crate::ui::surface::ui_scale();
            s.rounded(px(11.0 * sc))
                .p(px(4.0 * sc))
                .min_w(px(130.0 * sc))
                .max_h(px(280.0 * sc))
                .border_1()
                .bg(AdaptiveColor::new(
                    rgb(0xFFFFFF).opacity(0.95),
                    rgb(0x2C2C2E).opacity(0.95),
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
            let val_check = val_item.clone();
            let sc = crate::ui::surface::ui_scale();
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0 * sc))
                .w_full()
                .min_w(px(0.0))
                .overflow_hidden()
                .child(
                    text(item.title.clone())
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(12.5 * sc))
                        .text_color(text_primary),
                )
                .child(when(
                    move || val_check() == item_val,
                    move || {
                        view()
                            .flex_shrink_0()
                            .child(icon(IconName::Check, 13.0 * sc, 1.8, move || {
                                theme().primary
                            }))
                    },
                ))
        })
}

#[allow(clippy::too_many_arguments)]
pub fn apple_combobox(
    items: Vec<SelectItem>,
    value: impl Fn() -> SharedString + 'static,
    placeholder: Option<SharedString>,
    empty_text: SharedString,
    a11y_label: impl IntoReactive<SharedString>,
    disabled: impl IntoReactive<bool>,
    clearable: bool,
    width: Option<f32>,
    on_change: impl Fn(&str) + 'static,
) -> ComboboxElement {
    let all_items = Rc::new(items);
    let query_sig = signal(String::new());
    let has_empty_opt = all_items.iter().any(|i| i.value.is_empty());
    let all_for_filter = Rc::clone(&all_items);
    let filtered_items = move || {
        let q = query_sig.get();
        let pq = mioclip_exec::pinyin_ops::PinyinQuery::new(&q);
        if pq.is_empty() {
            return (*all_for_filter).clone();
        }
        all_for_filter
            .iter()
            .filter(|item| {
                pq.is_match(item.title.as_ref())
                    || pq.is_match(item.value.as_ref())
                    || item.group.as_deref().is_some_and(|g| pq.is_match(g))
                    || item.keywords.iter().any(|kw| pq.is_match(kw.as_ref()))
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    let val_fn: Rc<dyn Fn() -> SharedString> = Rc::new(value);
    let val_prop = val_fn.clone();
    let val_item = val_fn.clone();
    let a11y_rx = a11y_label.into_reactive();
    let disabled_rx = disabled.into_reactive();
    let disabled_style_rx = disabled_rx.clone();
    let sc = crate::ui::surface::ui_scale();

    let mut cb = combobox()
        .items(filtered_items)
        .multiple(false)
        .filterable(false)
        .cleanable(clearable)
        .on_query_change(move |q: &SharedString| {
            query_sig.set(q.to_string());
        })
        .on_close(move || {
            query_sig.set(String::new());
        })
        .value(move || {
            let cur = val_prop();
            if cur.is_empty() && !has_empty_opt {
                Some(Vec::new())
            } else {
                Some(vec![cur])
            }
        })
        .disabled(move || disabled_rx.get())
        .accessibility_label(move || Some(a11y_rx.get()))
        .clear_button_accessibility_label(Some(t_owned("Clear selection")))
        .on_change(move |vals: &Vec<SharedString>| {
            if let Some(v) = vals.first() {
                on_change(v.as_ref());
            } else if clearable {
                on_change("");
            }
        })
        .placeholder(placeholder)
        .h(px(30.0))
        .px(px(8.0))
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .rounded(px(8.0))
        .border_1()
        .shadow_2xs()
        .bg(move || {
            if is_frosted_glass() {
                AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.58), rgb(0xFFFFFF).opacity(0.10))
            } else {
                AdaptiveColor::new(rgb(0xFFFFFF), rgb(0xFFFFFF).opacity(0.11))
            }
        })
        .border_color(move || {
            if is_frosted_glass() {
                AdaptiveColor::new(rgb(0x000000).opacity(0.09), rgb(0xFFFFFF).opacity(0.13))
            } else {
                AdaptiveColor::new(rgb(0x000000).opacity(0.12), rgb(0xFFFFFF).opacity(0.13))
            }
        })
        .hover(|s| {
            s.bg(move || {
                if is_frosted_glass() {
                    AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.76), rgb(0xFFFFFF).opacity(0.15))
                } else {
                    AdaptiveColor::new(rgb(0xFAFAFC), rgb(0xFFFFFF).opacity(0.15))
                }
            })
        })
        .focus_within(|s| s.border_color(move || theme().ring))
        .style_with(move |s| {
            if disabled_style_rx.get() {
                s.opacity(0.55)
            } else {
                s
            }
        })
        .input_class("flex-1 min-w-0 h-full px-0.5 text-[12.5px] font-normal text-foreground placeholder:text-muted-foreground")
        .clear_button_class("w-[20px] h-[20px] rounded shrink-0 flex flex-row items-center justify-center hover:bg-black/[0.06] dark:hover:bg-white/[0.10]")
        .clear_button(icon(IconName::X, 11.5, 1.8, move || theme().muted_foreground))
        .trigger_button(
            view()
                .size(px(20.0))
                .flex_shrink_0()
                .flex_row()
                .items_center()
                .justify_center()
                .child(icon(IconName::ChevronDown, 13.0, 1.8, move || {
                    theme().muted_foreground
                })),
        )
        .offset(px(4.0))
        .popup_style(move |s| {
            s.rounded(px(11.0 * sc))
                .p(px(4.0 * sc))
                .min_w(px(200.0 * sc))
                .max_h(px(280.0 * sc))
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
        .render_item(move |item: &SelectEntry| {
            let item_val = item.value.clone();
            let val_check = val_item.clone();
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0 * sc))
                .w_full()
                .min_w(px(0.0))
                .overflow_hidden()
                .child(
                    text(item.title.clone())
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(12.5 * sc))
                        .text_color(text_primary),
                )
                .child(when(
                    move || val_check() == item_val,
                    move || {
                        view()
                            .flex_shrink_0()
                            .child(icon(IconName::Check, 13.0 * sc, 1.8, move || {
                                theme().primary
                            }))
                    },
                ))
        })
        .render_group(move |g: &SelectGroup| {
            view()
                .px(px(8.0 * sc))
                .pt(px(6.0 * sc))
                .pb(px(2.0 * sc))
                .child(
                    text(g.title.clone())
                        .text_size(px(10.5 * sc))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_muted)
                        .number_of_lines(1),
                )
        })
        .empty(
            view()
                .h(px(34.0 * sc))
                .px(px(10.0 * sc))
                .flex_row()
                .items_center()
                .justify_center()
                .child(
                    text(empty_text)
                        .text_size(px(12.0 * sc))
                        .text_color(text_muted),
                ),
        );

    cb = if let Some(w) = width {
        cb.w(px(w))
    } else {
        cb.w_full()
    };
    cb
}

pub fn style_toolbar_button(b: ButtonElement) -> ButtonElement {
    b.h(px(32.0))
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.10),
            rgb(0xFFFFFF).opacity(0.13),
        ))
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.85),
            rgb(0xFFFFFF).opacity(0.09),
        ))
        .shadow_2xs()
        .hover(|s| {
            s.bg(AdaptiveColor::new(
                rgb(0x000000).opacity(0.05),
                rgb(0xFFFFFF).opacity(0.14),
            ))
        })
        .active(|s| s.opacity(0.75))
        .disabled_style(|s| s.opacity(0.35))
        .focus_visible(|s| s.border_color(move || theme().primary))
}

pub fn style_toolbar_view(v: View) -> View {
    v.h(px(32.0))
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.10),
            rgb(0xFFFFFF).opacity(0.13),
        ))
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.85),
            rgb(0xFFFFFF).opacity(0.09),
        ))
        .shadow_2xs()
        .hover(|s| {
            s.bg(AdaptiveColor::new(
                rgb(0x000000).opacity(0.05),
                rgb(0xFFFFFF).opacity(0.14),
            ))
        })
        .active(|s| s.opacity(0.75))
        .focus_visible(|s| s.border_color(move || theme().primary))
}

pub fn toolbar_icon_button(
    icon_name: IconName,
    label: impl IntoReactive<SharedString>,
    disabled: impl IntoReactive<bool>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let label_rx = label.into_reactive();
    let label_a11y = label_rx.clone();
    let label_tip = label_rx;
    let disabled_rx = disabled.into_reactive();
    style_toolbar_button(button())
        .w(px(32.0))
        .accessibility_label(move || Some(label_a11y.get()))
        .disabled(move || disabled_rx.get())
        .on_press(on_press)
        .tooltip(button_tooltip(label_tip))
        .child(icon(icon_name, 15.0, 1.9, move || theme().foreground))
}

pub fn choice(
    icon_name: Option<IconName>,
    label: impl IntoReactive<SharedString>,
    selected: impl IntoReactive<bool>,
    disabled: impl IntoReactive<bool>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let selected_rx = selected.into_reactive();
    let disabled_rx = disabled.into_reactive();
    let sel_prop = selected_rx.clone();
    let sel_bg = selected_rx.clone();
    let sel_hover = selected_rx.clone();
    let sel_icon = selected_rx.clone();
    let sel_text = selected_rx;

    button()
        .selected(move || sel_prop.get())
        .disabled(move || disabled_rx.get())
        .on_press(on_press)
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .border_1()
        .disabled_style(|s| s.opacity(0.35))
        .focus_visible(|s| s.border_color(move || theme().primary))
        .hover(move |s| {
            s.bg(move || {
                if sel_hover.get() {
                    theme().primary.opacity(0.90)
                } else {
                    theme().muted
                }
            })
        })
        .active(|s| s.opacity(0.78))
        .style_with(move |s| {
            if sel_bg.get() {
                s.bg(move || theme().primary)
                    .border_color(move || theme().primary)
            } else {
                s.border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.10),
                    rgb(0xFFFFFF).opacity(0.12),
                ))
                .bg(AdaptiveColor::new(
                    rgb(0xFFFFFF).opacity(0.80),
                    rgb(0xFFFFFF).opacity(0.08),
                ))
            }
        })
        .child(icon_name.map(move |name| {
            icon(name, 14.0, 1.8, move || {
                if sel_icon.get() {
                    theme().primary_foreground
                } else {
                    theme().muted_foreground
                }
            })
        }))
        .child(
            text(label)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if sel_text.get() {
                        theme().primary_foreground
                    } else {
                        theme().foreground
                    }
                }),
        )
}

pub fn setting_row(
    label: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    checked: impl IntoReactive<bool>,
    on_change: impl Fn(bool) + 'static,
) -> View {
    let label_rx = label.into_reactive();
    let label_a11y = label_rx.clone();
    let detail_rx = detail.into_reactive();
    let detail_vis = detail_rx.clone();
    let has_detail = untracked(|| !detail_rx.get().is_empty());
    view()
        .flex_row()
        .items_center()
        .gap_5()
        .px(px(14.0))
        .py(px(if has_detail { 10.0 } else { 8.0 }))
        .child(
            view()
                .flex_1()
                .gap_1()
                .child(
                    text(label_rx)
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                )
                .child(when(
                    move || !detail_vis.get().is_empty(),
                    move || {
                        let detail_txt = detail_rx.clone();
                        text(move || detail_txt.get())
                            .text_size(px(11.5))
                            .text_color(move || theme().muted_foreground)
                    },
                )),
        )
        .child(apple_switch(false, label_a11y, checked, false, on_change))
}

pub fn icon_button(
    icon_name: IconName,
    label: impl IntoReactive<SharedString>,
    active: impl IntoReactive<bool>,
    danger: bool,
    disabled: impl IntoReactive<bool>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    let label_rx = label.into_reactive();
    let label_a11y = label_rx.clone();
    let label_tip = label_rx.clone();
    let disabled_rx = disabled.into_reactive();
    let active_rx = active.into_reactive();

    button()
        .accessibility_label(move || Some(label_a11y.get()))
        .disabled(move || disabled_rx.get())
        .on_press(on_press)
        .tooltip(button_tooltip(label_tip))
        .w_8()
        .h_8()
        .items_center()
        .justify_center()
        .rounded_lg()
        .hover(|s| {
            s.bg(AdaptiveColor::new(
                rgb(0x000000).opacity(0.06),
                rgb(0xFFFFFF).opacity(0.10),
            ))
        })
        .active(|s| s.opacity(0.6))
        .disabled_style(|s| s.opacity(0.25))
        .focus_visible(|s| s.bg(move || theme().muted))
        .child(icon(icon_name, 15.0, 1.8, move || {
            if active_rx.get() {
                theme().primary
            } else if danger {
                theme().destructive
            } else {
                theme().muted_foreground
            }
        }))
}

pub fn modal_dialog<E: IntoElement + 'static>(
    open: impl Fn() -> bool + 'static,
    on_close: impl Fn() + 'static,
    content: impl Fn() -> E + 'static,
) -> impl IntoElement {
    let on_close: Rc<dyn Fn()> = Rc::new(on_close);
    when(open, move || {
        let close_cancel = on_close.clone();
        let close_backdrop = on_close.clone();
        dialog()
            .animation(ModalAnimation::Fade)
            .on_cancel(move || close_cancel())
            .flex_1()
            .relative()
            .items_center()
            .justify_center()
            .child(
                view()
                    .absolute()
                    .inset(px(0.0))
                    .bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.30),
                        rgb(0x000000).opacity(0.45),
                    ))
                    .on_press(move || close_backdrop()),
            )
            .child({
                let zoom_ref = element_ref();
                let zoom_ref_eff = zoom_ref;
                let zoom_ref_scroll = zoom_ref;
                let zoom_owner = Owner::current();
                effect(move || {
                    let sc = crate::ui::surface::ui_scale();
                    zoom_ref_eff.zoom_to(sc, Some(point(px(0.0), px(0.0))), false);
                    zoom_ref_eff.scroll_to(point(px(0.0), px(0.0)), false);
                    let zr_tick = zoom_ref_eff;
                    zoom_owner.run(|| {
                        spawn(async move {
                            timer(std::time::Duration::from_millis(30)).await;
                            zr_tick.zoom_to(sc, Some(point(px(0.0), px(0.0))), false);
                            zr_tick.scroll_to(point(px(0.0), px(0.0)), false);
                        });
                    });
                });
                scroll()
                    .element_ref(&zoom_ref)
                    .w_full()
                    .h_full()
                    .scrollbar(nsh_core::ScrollbarSetting::Hidden)
                    .zoom_range(1.0, 2.0)
                    .zoom(crate::ui::surface::ui_scale)
                    .content_offset(point(px(0.0), px(0.0)))
                    .zoomable(false)
                    .bounces_zoom(false)
                    .center_content(false)
                    .pointer_events(PointerEvents::BoxNone)
                    .on_scroll(move |ev: &nsh_core::element::ScrollEvent| {
                        if ev.offset.x.0.abs() > 0.5 || ev.offset.y.0.abs() > 0.5 {
                            zoom_ref_scroll.scroll_to(point(px(0.0), px(0.0)), false);
                        }
                    })
                    .child(
                        view()
                            .pointer_events(PointerEvents::BoxNone)
                            .style_with(|s| {
                                let sc = crate::ui::surface::ui_scale();
                                s.w(relative(1.0 / sc)).h(relative(1.0 / sc))
                            })
                            .items_center()
                            .justify_center()
                            .child(content()),
                    )
            })
    })
}

#[cfg(test)]
mod token_tests {
    use super::insert_token_at_utf16;

    #[test]
    fn insert_token_handles_append_caret_selection_cjk_and_emoji() {
        assert_eq!(
            insert_token_at_utf16("hello ", "{{date}}", None),
            ("hello {{date}}".into(), 14)
        );
        // CJK chars are 1 UTF-16 code unit each.
        assert_eq!(
            insert_token_at_utf16("汇报：完成", "{{time}}", Some((3, 3))),
            ("汇报：{{time}}完成".into(), 11)
        );
        // Replace selection range.
        assert_eq!(
            insert_token_at_utf16("hi foo!", "{{clipboard:trim}}", Some((3, 6))),
            ("hi {{clipboard:trim}}!".into(), 21)
        );
        // Emoji is 2 UTF-16 code units; offset inside surrogate pair snaps safely.
        let (out, caret) = insert_token_at_utf16("😀abc", "{{date}}", Some((2, 2)));
        assert_eq!(out, "😀{{date}}abc");
        assert_eq!(caret, 10);
        let (out_mid, _) = insert_token_at_utf16("😀abc", "{{x}}", Some((1, 1)));
        assert_eq!(out_mid, "{{x}}😀abc");
    }
}
