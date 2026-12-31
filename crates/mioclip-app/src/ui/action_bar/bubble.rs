//! Result bubble sizing, markdown detection, copy/pin controls, and card rendering.

use super::*;

fn truncate_result_text(raw: &str, max_chars: usize, max_lines: usize) -> String {
    let lines: Vec<&str> = raw.lines().collect();
    let line_truncated = lines.len() > max_lines;
    let joined = if line_truncated {
        lines[..max_lines].join("\n")
    } else {
        raw.to_owned()
    };
    if joined.chars().count() <= max_chars {
        return if line_truncated {
            format!("{joined}…")
        } else {
            joined
        };
    }
    let mut out: String = joined.chars().take(max_chars).collect();
    out.push('…');
    out
}

pub(super) const RESULT_BUBBLE_SAFETY_CHARS: usize = 32_000;

#[cfg(test)]
pub(super) fn result_display_text(raw: &str) -> String {
    truncate_result_text(raw, RESULT_MAX_DISPLAY_CHARS, RESULT_MAX_DISPLAY_LINES)
}

pub(super) fn result_full_text(raw: &str) -> String {
    if raw.chars().count() <= RESULT_BUBBLE_SAFETY_CHARS {
        raw.to_owned()
    } else {
        let mut out: String = raw.chars().take(RESULT_BUBBLE_SAFETY_CHARS).collect();
        out.push('…');
        out
    }
}

/// Returns `true` when `raw` appears to contain common Markdown syntax so the
/// result bubble should render it with `nsh_base::text_view()`.
pub fn should_render_markdown(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains("```") {
        return true;
    }
    for line in trimmed.lines() {
        let l = line.trim_start();
        if l.is_empty() {
            continue;
        }
        // Thematic breaks: --- / *** / ___
        if l.len() >= 3
            && (l.chars().all(|c| c == '-' || c == ' ')
                || l.chars().all(|c| c == '*' || c == ' ')
                || l.chars().all(|c| c == '_' || c == ' '))
            && l.chars().filter(|c| !c.is_whitespace()).count() >= 3
        {
            return true;
        }
        // ATX heading: # .. ###### followed by space
        let hashes = l.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && l.as_bytes().get(hashes) == Some(&b' ') {
            return true;
        }
        // Blockquote
        if l.starts_with("> ") {
            return true;
        }
        // Unordered list item
        if let Some(rest) = l
            .strip_prefix("- ")
            .or_else(|| l.strip_prefix("* "))
            .or_else(|| l.strip_prefix("+ "))
            && !rest.trim().is_empty()
        {
            return true;
        }
        // Ordered list item: `1. foo`
        let digits = l.bytes().take_while(|b| b.is_ascii_digit()).count();
        if (1..=3).contains(&digits) && l[digits..].starts_with(". ") {
            return true;
        }
    }
    // Inline bold: **...**
    if let Some(start) = trimmed.find("**")
        && let Some(end_rel) = trimmed[start + 2..].find("**")
        && end_rel > 0
        && !trimmed[start + 2..start + 2 + end_rel].contains('\n')
    {
        return true;
    }
    // Inline code: `...`
    if let Some(start) = trimmed.find('`')
        && let Some(end_rel) = trimmed[start + 1..].find('`')
        && end_rel > 0
        && !trimmed[start + 1..start + 1 + end_rel].contains('\n')
    {
        return true;
    }
    // Inline link: [label](http://...) or [label](https://...)
    if let Some(mid) = trimmed
        .find("](http://")
        .or_else(|| trimmed.find("](https://"))
        && trimmed[..mid].contains('[')
        && trimmed[mid + 2..].contains(')')
    {
        return true;
    }
    false
}

fn result_uses_top_bar(state: &ResultBubbleState, display_text: &str, pinned: bool) -> bool {
    pinned
        || state.preview
        || (state.ok && should_render_markdown(display_text))
        || display_text.contains('\n')
        || display_text.chars().count() > 48
}

pub fn result_bubble_size(state: &ResultBubbleState) -> (f32, f32) {
    result_bubble_size_for(state, false)
}

pub fn result_bubble_size_for(state: &ResultBubbleState, detached: bool) -> (f32, f32) {
    if !state.ok && state.text.trim().is_empty() {
        return (104.0, 35.0);
    }
    if state.ok
        && let Some(card) = &state.ui_doc
    {
        let mut w = card.width.unwrap_or(420.0).clamp(240.0, 720.0);
        let mut h = card.max_height.unwrap_or(500.0).clamp(180.0, 640.0);
        if let Some([wl, _, wr, _]) = state.work_area {
            let avail_w = (wr - wl) - BAR_PAD_X * 2.0 - 24.0;
            w = w.min(avail_w.max(240.0));
        }
        if let Some([_, wt, _, wb]) = state.work_area {
            let avail_h = (wb - wt) - BAR_PAD_TOP - BAR_PAD_BOTTOM - 24.0;
            h = h.min(avail_h.max(180.0));
        }
        return (w, h);
    }
    if state.ok
        && (state.image_svg.is_some()
            || state.image_data_uri.is_some()
            || state.image_file_path.is_some())
    {
        let (raw_w, raw_h) = state.image_size.unwrap_or((220.0, 220.0));
        let mut img_w = raw_w.clamp(120.0, 640.0);
        let mut img_h = raw_h.clamp(120.0, 640.0);
        let has_caption = !state.text.trim().is_empty();
        let footer_h = if has_caption { 42.0 } else { 36.0 };
        let frame_pad = 36.0;
        let max_card_w = if let Some([wl, _, wr, _]) = state.work_area {
            let avail_w = (wr - wl) - BAR_PAD_X * 2.0 - 24.0;
            676.0_f32.min(avail_w.max(200.0))
        } else {
            676.0
        };
        let max_card_h = if let Some([_, wt, _, wb]) = state.work_area {
            let avail_h = (wb - wt) - BAR_PAD_TOP - BAR_PAD_BOTTOM - 24.0;
            720.0_f32.min(avail_h.max(180.0))
        } else {
            720.0
        };
        if img_w + 36.0 > max_card_w {
            img_w = (max_card_w - 36.0).max(100.0);
        }
        if img_h + footer_h + frame_pad > max_card_h {
            img_h = (max_card_h - footer_h - frame_pad).max(100.0);
        }
        let card_w = (img_w + 36.0).max(200.0);
        let card_h = img_h + footer_h + frame_pad;
        return (card_w, card_h);
    }
    if state.large {
        let display = truncate_result_text(&state.text, 400, 6);
        let mut max_line_px = 0.0_f32;
        let mut explicit_lines = 0usize;
        for line in display.lines() {
            explicit_lines += 1;
            let lp: f32 = line
                .chars()
                .map(|c| if (c as u32) > 127 { 36.0 } else { 21.0 })
                .sum();
            max_line_px = max_line_px.max(lp);
        }
        explicit_lines = explicit_lines.max(1);
        let card_w = (max_line_px + 128.0).ceil().clamp(280.0, 740.0);
        let content_w = (card_w - 128.0).max(120.0);
        let mut wrapped = 0usize;
        for line in display.lines() {
            let lp: f32 = line
                .chars()
                .map(|c| if (c as u32) > 127 { 36.0 } else { 21.0 })
                .sum();
            wrapped += ((lp / content_w).ceil() as usize).max(1);
        }
        let total = wrapped.max(explicit_lines).clamp(1, 6);
        let card_h = (total as f32 * 48.0 + 44.0).max(88.0);
        return (card_w, card_h);
    }

    let is_md = state.ok && should_render_markdown(&state.text);
    let (max_chars, max_lines, max_w, base_max_h): (usize, usize, f32, f32) =
        if state.preview || is_md {
            (
                PREVIEW_MAX_DISPLAY_CHARS,
                PREVIEW_MAX_DISPLAY_LINES,
                if is_md { 520.0 } else { 480.0 },
                440.0,
            )
        } else {
            (
                RESULT_MAX_DISPLAY_CHARS,
                RESULT_MAX_DISPLAY_LINES,
                400.0,
                320.0,
            )
        };
    let display = truncate_result_text(&state.text, max_chars, max_lines);
    let mut max_line_px = 0.0_f32;
    let mut explicit_lines = 0usize;
    for line in display.lines() {
        explicit_lines += 1;
        let line_px: f32 = line
            .chars()
            .map(|c| if (c as u32) > 127 { 14.5 } else { 8.4 })
            .sum();
        max_line_px = max_line_px.max(line_px);
    }
    explicit_lines = explicit_lines.max(1);
    let has_top_bar = result_uses_top_bar(state, &state.text, detached);
    let extra_w = if has_top_bar {
        if state.ok {
            if state.pastable { 114.0 } else { 102.0 }
        } else {
            96.0
        }
    } else if state.ok {
        if state.pastable { 138.0 } else { 110.0 }
    } else {
        96.0
    };
    let mut min_w = 176.0_f32;
    if detached {
        let min_detached_w: f32 = if state.pastable { 256.0 } else { 232.0 };
        let avail_max_w = state
            .work_area
            .map(|[wl, _, wr, _]| (wr - wl) - BAR_PAD_X * 2.0 - 24.0)
            .unwrap_or(max_w);
        min_w = min_w.max(min_detached_w.min(avail_max_w.max(176.0)));
    }
    let card_w = (max_line_px + extra_w).ceil().clamp(min_w, max_w);
    let content_w = (card_w - extra_w).max(80.0);
    let wrap_w = (content_w * 0.88).max(80.0);
    let mut wrapped_lines = 0usize;
    for line in display.lines() {
        let line_px: f32 = line
            .chars()
            .map(|c| if (c as u32) > 127 { 14.5 } else { 8.4 })
            .sum();
        wrapped_lines += ((line_px / wrap_w).ceil() as usize).max(1);
    }
    let total_lines = wrapped_lines.max(explicit_lines).max(1);
    let natural_h = if has_top_bar {
        (total_lines as f32 * 22.0 + 24.0 + 36.0).max(84.0)
    } else if total_lines == 1 {
        BAR_HEIGHT
    } else {
        (total_lines as f32 * 22.0 + 24.0).max(BAR_HEIGHT)
    };
    let max_card_h = if let Some([_, wt, _, wb]) = state.work_area {
        let avail = (wb - wt) - BAR_PAD_TOP - BAR_PAD_BOTTOM - 24.0;
        base_max_h.min(avail.max(160.0))
    } else {
        base_max_h
    };
    (card_w, natural_h.min(max_card_h))
}

fn bubble_icon_btn(
    ic: IconName,
    tip: SharedString,
    tid: &'static str,
    on_press: impl Fn() + 'static,
) -> View {
    view().child(
        button()
            .test_id(tid)
            .accessibility_label(tip.clone())
            .tooltip(button_tooltip(tip))
            .w(px(26.0))
            .h(px(26.0))
            .flex_row()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .hover(|s| {
                s.bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.07),
                    rgb(0xFFFFFF).opacity(0.12),
                ))
            })
            .active(|s| {
                s.bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.13),
                    rgb(0xFFFFFF).opacity(0.18),
                ))
            })
            .on_press(on_press)
            .child(icon(ic, 14.5, 2.0, move || theme().popover_foreground)),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResultCopyPayload {
    Text(String),
    Image {
        svg: Option<String>,
        data_uri: Option<String>,
        file_path: Option<String>,
        size: Option<(f32, f32)>,
    },
}

fn pin_toggle_btn(
    always_on_top: Signal<bool>,
    dark_surface: bool,
    on_toggle_top: Rc<dyn Fn()>,
) -> View {
    let tip_pin: SharedString = t("Always on top").into();
    let tip_unpin: SharedString = t("Unpin (keep window)").into();
    let hover_bg = if dark_surface {
        AdaptiveColor::from(rgb(0xFFFFFF).opacity(0.14))
    } else {
        AdaptiveColor::new(rgb(0x000000).opacity(0.07), rgb(0xFFFFFF).opacity(0.12))
    };
    let active_bg = if dark_surface {
        AdaptiveColor::from(rgb(0xFFFFFF).opacity(0.20))
    } else {
        AdaptiveColor::new(rgb(0x000000).opacity(0.13), rgb(0xFFFFFF).opacity(0.18))
    };
    view().child(
        button()
            .test_id("result-pin-btn")
            .accessibility_label(move || {
                if always_on_top.get() {
                    tip_unpin.clone()
                } else {
                    tip_pin.clone()
                }
            })
            .w(px(26.0))
            .h(px(26.0))
            .flex_row()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .style_with(move |s| {
                if always_on_top.get() {
                    s.bg(move || {
                        theme()
                            .primary
                            .opacity(if dark_surface { 0.28 } else { 0.14 })
                    })
                } else {
                    s
                }
            })
            .hover(move |s| s.bg(hover_bg))
            .active(move |s| s.bg(active_bg))
            .on_press(move || on_toggle_top())
            .child(icon(IconName::Pin, 14.5, 2.0, move || {
                if always_on_top.get() {
                    theme().primary
                } else if dark_surface {
                    rgb(0xFFFFFF).into()
                } else {
                    theme().popover_foreground
                }
            })),
    )
}

pub fn result_bubble(
    state: ResultBubbleState,
    on_copy: impl Fn(ResultCopyPayload) + 'static,
    on_paste: impl Fn(String) + 'static,
    on_pin: impl Fn(ResultBubbleState) + 'static,
    on_close: impl Fn() + 'static,
    anim: Option<&Motion>,
) -> View {
    render_result_bubble_inner(
        state,
        false,
        None,
        None,
        None,
        None,
        None,
        Rc::new(on_copy),
        Rc::new(on_paste),
        Some(Rc::new(on_pin)),
        None,
        Rc::new(on_close),
        anim,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn result_bubble_with_ui(
    state: ResultBubbleState,
    card_doc_sig: Option<Signal<mioclip_exec::ui::UiDoc>>,
    card_cbs: Option<crate::ui::ui_engine::UiCallbacks>,
    on_copy: impl Fn(ResultCopyPayload) + 'static,
    on_paste: impl Fn(String) + 'static,
    on_pin: impl Fn(ResultBubbleState) + 'static,
    on_close: impl Fn() + 'static,
    anim: Option<&Motion>,
) -> View {
    render_result_bubble_inner(
        state,
        false,
        None,
        None,
        card_doc_sig,
        None,
        card_cbs,
        Rc::new(on_copy),
        Rc::new(on_paste),
        Some(Rc::new(on_pin)),
        None,
        Rc::new(on_close),
        anim,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn result_bubble_with_session(
    state: ResultBubbleState,
    ui_session: Option<crate::ui::ui_engine::UiSessionHandle>,
    card_cbs: Option<crate::ui::ui_engine::UiCallbacks>,
    on_copy: impl Fn(ResultCopyPayload) + 'static,
    on_paste: impl Fn(String) + 'static,
    on_pin: impl Fn(ResultBubbleState) + 'static,
    on_close: impl Fn() + 'static,
    anim: Option<&Motion>,
) -> View {
    render_result_bubble_inner(
        state,
        false,
        None,
        None,
        None,
        ui_session,
        card_cbs,
        Rc::new(on_copy),
        Rc::new(on_paste),
        Some(Rc::new(on_pin)),
        None,
        Rc::new(on_close),
        anim,
    )
}

pub fn pinned_result_bubble(
    state: ResultBubbleState,
    feedback: Signal<Option<SharedString>>,
    always_on_top: Signal<bool>,
    on_toggle_top: impl Fn() + 'static,
    on_copy: impl Fn(ResultCopyPayload) + 'static,
    on_paste: impl Fn(String) + 'static,
    on_close: impl Fn() + 'static,
) -> View {
    render_result_bubble_inner(
        state,
        true,
        Some(feedback),
        Some(always_on_top),
        None,
        None,
        None,
        Rc::new(on_copy),
        Rc::new(on_paste),
        None,
        Some(Rc::new(on_toggle_top)),
        Rc::new(on_close),
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn pinned_ui_bubble(
    state: ResultBubbleState,
    feedback: Signal<Option<SharedString>>,
    always_on_top: Signal<bool>,
    on_toggle_top: impl Fn() + 'static,
    card_doc_sig: Signal<mioclip_exec::ui::UiDoc>,
    card_cbs: crate::ui::ui_engine::UiCallbacks,
    on_copy: impl Fn(ResultCopyPayload) + 'static,
    on_paste: impl Fn(String) + 'static,
    on_close: impl Fn() + 'static,
) -> View {
    render_result_bubble_inner(
        state,
        true,
        Some(feedback),
        Some(always_on_top),
        Some(card_doc_sig),
        None,
        Some(card_cbs),
        Rc::new(on_copy),
        Rc::new(on_paste),
        None,
        Some(Rc::new(on_toggle_top)),
        Rc::new(on_close),
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn pinned_ui_session(
    state: ResultBubbleState,
    feedback: Signal<Option<SharedString>>,
    always_on_top: Signal<bool>,
    on_toggle_top: impl Fn() + 'static,
    ui_session: crate::ui::ui_engine::UiSessionHandle,
    card_cbs: crate::ui::ui_engine::UiCallbacks,
    on_copy: impl Fn(ResultCopyPayload) + 'static,
    on_paste: impl Fn(String) + 'static,
    on_close: impl Fn() + 'static,
) -> View {
    render_result_bubble_inner(
        state,
        true,
        Some(feedback),
        Some(always_on_top),
        None,
        Some(ui_session),
        Some(card_cbs),
        Rc::new(on_copy),
        Rc::new(on_paste),
        None,
        Some(Rc::new(on_toggle_top)),
        Rc::new(on_close),
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_result_bubble_inner(
    state: ResultBubbleState,
    detached: bool,
    feedback: Option<Signal<Option<SharedString>>>,
    always_on_top: Option<Signal<bool>>,
    card_doc_sig: Option<Signal<mioclip_exec::ui::UiDoc>>,
    card_session_opt: Option<crate::ui::ui_engine::UiSessionHandle>,
    card_cbs: Option<crate::ui::ui_engine::UiCallbacks>,
    on_copy: Rc<dyn Fn(ResultCopyPayload)>,
    on_paste: Rc<dyn Fn(String)>,
    on_pin: Option<Rc<dyn Fn(ResultBubbleState)>>,
    on_toggle_top: Option<Rc<dyn Fn()>>,
    on_close: Rc<dyn Fn()>,
    anim: Option<&Motion>,
) -> View {
    let (card_w, card_h) = result_bubble_size_for(&state, detached);
    let copy_tip: SharedString = t("Copy").into();
    let paste_tip: SharedString = t("Click to paste").into();
    let pin_tip: SharedString = t("Pin").into();
    let pinned_lbl: SharedString = t("Pinned").into();
    let detached_lbl: SharedString = t("Detached").into();
    let result_lbl: SharedString = t("Result").into();
    let close_tip: SharedString = t("Close").into();
    let allow_pin_btn = state.window.allow_pin_button(detached);
    let is_fail_pill = !state.ok && state.text.trim().is_empty();
    let is_large = state.large && state.ok;
    let is_image = state.ok
        && (state.image_svg.is_some()
            || state.image_data_uri.is_some()
            || state.image_file_path.is_some());
    let state_for_pin = state.clone();
    let image_svg = state.image_svg.clone();
    let image_data_uri = state.image_data_uri.clone();
    let image_file_path = state.image_file_path.clone();
    let image_size = state.image_size;
    let display_text = if is_large {
        truncate_result_text(&state.text, 400, 6)
    } else {
        result_full_text(&state.text)
    };
    let text_to_copy = state.text.clone();
    let text_to_paste = state.text.clone();

    let shake_motion = motion();
    if !state.ok && !reduce_motion() {
        let spec = MotionSpec::new(KeyframeTiming::new(320.0).easing(Easing::EaseOut)).values(
            MotionChannel::TranslateX,
            [0.0, -7.0, 7.0, -5.0, 5.0, -2.0, 0.0],
        );
        let _ = shake_motion.play(spec);
    }

    let mut v = if is_fail_pill {
        let fail_lbl: SharedString = t("Failed").into();
        view()
            .test_id("result-bubble")
            .h(px(35.0))
            .px(px(12.0))
            .rounded_full()
            .bg(AdaptiveColor::new(
                rgb(0xFFFFFF).opacity(0.97),
                rgb(0x242426).opacity(0.96),
            ))
            .border_1()
            .border_color(AdaptiveColor::new(
                rgb(0xFF3B30).opacity(0.24),
                rgb(0xFF453A).opacity(0.32),
            ))
            .shadow_xl()
            .flex_row()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                view()
                    .w(px(18.0))
                    .h(px(18.0))
                    .rounded_full()
                    .bg(AdaptiveColor::rgb(0xFF3B30, 0xFF453A))
                    .items_center()
                    .justify_center()
                    .child(icon(IconName::X, 11.5, 3.0, rgb(0xFFFFFF))),
            )
            .child(
                text(fail_lbl)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .letter_spacing(px(-0.13))
                    .text_color(move || theme().destructive),
            )
    } else if state.ok
        && let Some(card_initial) = state.ui_doc.clone()
    {
        let session = card_session_opt.unwrap_or_else(|| {
            let doc_sig = card_doc_sig.unwrap_or_else(|| signal(card_initial.clone()));
            let s = crate::ui::ui_engine::UiSessionHandle::new(
                mioclip_exec::ui::WindowId(state.bubble_id),
                doc_sig.get_untracked(),
            );
            let seen_doc = stored(doc_sig.get_untracked());
            let s_sync = s.clone();
            effect(move || {
                let next = doc_sig.get();
                let changed = seen_doc
                    .try_with(|prev| {
                        if *prev != next {
                            *prev = next.clone();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if changed {
                    s_sync.sync_top_doc_preserving_identity(next);
                }
            });
            s
        });
        let fallback_cbs = card_cbs.unwrap_or_else(|| {
            let on_cp = Rc::clone(&on_copy);
            let on_ps = Rc::clone(&on_paste);
            let on_cl = Rc::clone(&on_close);
            let on_pn = on_pin.clone();
            let on_tg = on_toggle_top.clone();
            let st_pn = state_for_pin.clone();
            let sess_pn = session.clone();
            crate::ui::ui_engine::UiCallbacks {
                on_copy: Rc::new(move |t| on_cp(ResultCopyPayload::Text(t))),
                on_paste: Rc::new(move |t| on_ps(t)),
                on_pin: Rc::new(move || {
                    if let Some(tg) = &on_tg {
                        tg();
                    } else if let Some(cb) = &on_pn {
                        let mut snap = st_pn.clone();
                        snap.ui_doc = Some(sess_pn.top_doc_snapshot());
                        cb(snap);
                    }
                }),
                on_close: Rc::new(move || on_cl()),
                ..Default::default()
            }
        });
        let is_resizable = detached && state.window.is_resizable();
        let source_for_card = card_initial
            .source
            .clone()
            .unwrap_or_else(|| state.text.clone());
        let on_open_settings_cb = Rc::clone(&fallback_cbs.on_open_settings);
        let card_body = if is_resizable {
            crate::ui::ui_engine::render_ui_session_fill(
                session.clone(),
                source_for_card,
                detached,
                fallback_cbs,
            )
        } else {
            let max_body_h = if card_initial.frameless {
                Some((card_h - 46.0).max(80.0))
            } else {
                Some((card_h - 57.0).max(80.0))
            };
            crate::ui::ui_engine::render_ui_session(
                session.clone(),
                source_for_card,
                detached,
                max_body_h,
                fallback_cbs,
            )
        };
        let pin_state_card = state_for_pin.clone();
        let sess_for_pin = session.clone();
        let sess_for_copy = session.clone();
        let sess_for_title = session.clone();
        let sess_for_back = session.clone();
        let sess_for_back_vis = session.clone();
        let on_copy_card = Rc::clone(&on_copy);
        let on_pin_card = on_pin.clone();
        let on_tog_card = on_toggle_top.clone();
        let on_close_card = Rc::clone(&on_close);
        let default_copy_card = card_initial.copy_text.is_some()
            || card_initial
                .source
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || !state.text.trim().is_empty();
        let has_copy_txt = state.window.allow_copy_button(default_copy_card);
        let copy_fallback = state.text.clone();
        let card_title_fallback = result_lbl;
        let pinned_lbl_c = pinned_lbl.clone();
        let detached_lbl_c = detached_lbl.clone();
        let header_title_fn = move || {
            let meta = sess_for_title.top_meta_sig.get();
            if detached {
                if sess_for_title.stack_depth_sig.get() > 1
                    && let Some(t) = meta.title
                {
                    return SharedString::from(t);
                }
                if always_on_top.is_some_and(|s| s.get()) {
                    pinned_lbl_c.clone()
                } else {
                    detached_lbl_c.clone()
                }
            } else {
                meta.title
                    .map(SharedString::from)
                    .unwrap_or_else(|| card_title_fallback.clone())
            }
        };
        let back_tip: SharedString = t("Back").into();
        let back_btn_el = when(
            move || sess_for_back_vis.stack_depth_sig.get() > 1,
            move || {
                let s_b = sess_for_back.clone();
                bubble_icon_btn(
                    IconName::ChevronLeft,
                    back_tip.clone(),
                    "result-back-btn",
                    move || {
                        s_b.pop_view_user();
                    },
                )
            },
        );
        let pin_btn_el = if !allow_pin_btn {
            None
        } else if detached {
            always_on_top
                .zip(on_tog_card)
                .map(|(sig, tg)| pin_toggle_btn(sig, false, tg))
        } else {
            on_pin_card.map(|cb| {
                bubble_icon_btn(IconName::Pin, pin_tip, "result-pin-btn", move || {
                    let mut snap = pin_state_card.clone();
                    snap.ui_doc = Some(sess_for_pin.top_doc_snapshot());
                    cb(snap);
                })
            })
        };
        let show_settings_btn = state.window.allow_settings_button();
        let settings_tip: SharedString = t("Settings").into();
        let sess_for_help = session.clone();
        let help_label: SharedString = t("Help").into();
        let help_btn_el = dynamic(move || {
            let help_opt = sess_for_help
                .top_meta_sig
                .get()
                .help
                .filter(|s| !s.trim().is_empty());
            let Some(help_text) = help_opt else {
                return view().into_element();
            };
            let tip = SharedString::from(help_text);
            view()
                .child(
                    button()
                        .test_id("result-help-btn")
                        .accessibility_label(help_label.clone())
                        .tooltip(crate::ui::controls::wrapping_tooltip(tip))
                        .w(px(26.0))
                        .h(px(26.0))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0))
                        .hover(|s| {
                            s.bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.07),
                                rgb(0xFFFFFF).opacity(0.12),
                            ))
                        })
                        .active(|s| {
                            s.bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.13),
                                rgb(0xFFFFFF).opacity(0.18),
                            ))
                        })
                        .child(icon(IconName::Info, 14.5, 1.9, move || {
                            theme().muted_foreground
                        })),
                )
                .into_element()
        });
        let card_icon_opt = card_initial.icon.clone();
        let top_controls = view()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
            .child(help_btn_el)
            .child(has_copy_txt.then(|| {
                bubble_icon_btn(IconName::Copy, copy_tip, "result-copy-btn", move || {
                    let meta = sess_for_copy.top_meta_snapshot();
                    let cp_str = meta
                        .copy_text
                        .or(meta.source)
                        .unwrap_or_else(|| copy_fallback.clone());
                    on_copy_card(ResultCopyPayload::Text(cp_str));
                })
            }))
            .child(show_settings_btn.then(|| {
                bubble_icon_btn(
                    IconName::Settings,
                    settings_tip,
                    "result-settings-btn",
                    move || on_open_settings_cb(),
                )
            }))
            .child(pin_btn_el)
            .child(bubble_icon_btn(
                IconName::X,
                close_tip,
                "result-close-btn",
                move || on_close_card(),
            ));

        if card_initial.frameless {
            let mut shell = view().test_id("result-bubble").relative();
            if is_resizable {
                shell = shell.w_full().h_full().min_w(px(220.0)).min_h(px(160.0));
            } else {
                shell = shell.w(px(card_w)).max_h(px(card_h));
            }
            shell
                .rounded(px(14.0))
                .bg(AdaptiveColor::new(
                    rgb(0xFFFFFF).opacity(0.97),
                    rgb(0x1E1E20).opacity(0.96),
                ))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.09),
                    rgb(0xFFFFFF).opacity(0.14),
                ))
                .shadow_xl()
                .overflow_hidden()
                .child(
                    view()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .pt(px(6.0))
                        .gap(px(6.0))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .h(px(22.0))
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .window_drag(detached)
                                .child(back_btn_el)
                                .child(card_icon_opt.as_deref().map(|ic| {
                                    crate::ui::ui_engine::render_icon_or_svg(
                                        ic,
                                        18.0,
                                        AdaptiveColor::rgb(0x007AFF, 0x0A84FF),
                                    )
                                }))
                                .child((detached && card_icon_opt.is_none()).then(|| {
                                    icon(IconName::Pin, 11.5, 2.0, move || {
                                        if always_on_top.is_some_and(|s| s.get()) {
                                            theme().primary
                                        } else {
                                            theme().muted_foreground
                                        }
                                    })
                                }))
                                .child(
                                    text(move || {
                                        feedback.and_then(|sig| sig.get()).unwrap_or_else(|| {
                                            if detached && card_icon_opt.is_none() {
                                                header_title_fn()
                                            } else {
                                                SharedString::from("")
                                            }
                                        })
                                    })
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || {
                                        if feedback.and_then(|sig| sig.get()).is_some() {
                                            theme().primary
                                        } else {
                                            theme().muted_foreground
                                        }
                                    })
                                    .number_of_lines(1)
                                    .truncate(),
                                ),
                        )
                        .child(top_controls),
                )
                .child({
                    let mut body_wrap = view()
                        .w_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .flex_shrink_1()
                        .px(px(12.0))
                        .pb(px(12.0))
                        .pt(px(4.0))
                        .child(card_body);
                    if is_resizable {
                        body_wrap = body_wrap.flex_1();
                    }
                    body_wrap
                })
        } else {
            let mut shell = view().test_id("result-bubble");
            if is_resizable {
                shell = shell.w_full().h_full().min_w(px(220.0)).min_h(px(160.0));
            } else {
                shell = shell.w(px(card_w)).max_h(px(card_h));
            }
            shell
                .rounded(px(14.0))
                .bg(AdaptiveColor::new(
                    rgb(0xFFFFFF).opacity(0.97),
                    rgb(0x1E1E20).opacity(0.96),
                ))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.09),
                    rgb(0xFFFFFF).opacity(0.14),
                ))
                .shadow_xl()
                .overflow_hidden()
                .child(
                    view()
                        .flex_shrink_0()
                        .h(px(34.0))
                        .px(px(10.0))
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .border_b_1()
                        .border_color(move || theme().border.opacity(0.6))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .h_full()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .window_drag(detached)
                                .child(back_btn_el)
                                .child(card_icon_opt.as_deref().map(|ic| {
                                    crate::ui::ui_engine::render_icon_or_svg(
                                        ic,
                                        16.0,
                                        AdaptiveColor::rgb(0x007AFF, 0x0A84FF),
                                    )
                                }))
                                .child((detached && card_icon_opt.is_none()).then(|| {
                                    icon(IconName::Pin, 12.0, 2.0, move || {
                                        if always_on_top.is_some_and(|s| s.get()) {
                                            theme().primary
                                        } else {
                                            theme().muted_foreground
                                        }
                                    })
                                }))
                                .child(
                                    text(move || {
                                        feedback
                                            .and_then(|sig| sig.get())
                                            .unwrap_or_else(&header_title_fn)
                                    })
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || {
                                        if feedback.and_then(|sig| sig.get()).is_some() {
                                            theme().primary
                                        } else {
                                            theme().muted_foreground
                                        }
                                    })
                                    .number_of_lines(1)
                                    .truncate(),
                                ),
                        )
                        .child(top_controls),
                )
                .child({
                    let mut body_wrap = view()
                        .w_full()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .flex_shrink_1()
                        .px(px(12.0))
                        .py(px(10.0))
                        .child(card_body);
                    if is_resizable {
                        body_wrap = body_wrap.flex_1();
                    }
                    body_wrap
                })
        }
    } else if is_large {
        let on_copy_lg = Rc::clone(&on_copy);
        let on_pin_lg = on_pin.clone();
        let on_tog_lg = on_toggle_top.clone();
        let on_close_lg = Rc::clone(&on_close);
        let pin_state_lg = state_for_pin.clone();
        let show_copy_lg = state.window.allow_copy_button(state.ok);
        let pin_btn_lg = if !allow_pin_btn {
            None
        } else if detached {
            always_on_top
                .zip(on_tog_lg)
                .map(|(sig, tg)| pin_toggle_btn(sig, true, tg))
        } else {
            on_pin_lg.map(|cb| {
                view().child(
                    button()
                        .test_id("result-pin-btn")
                        .accessibility_label(pin_tip.clone())
                        .tooltip(button_tooltip(pin_tip))
                        .w(px(28.0))
                        .h(px(28.0))
                        .items_center()
                        .justify_center()
                        .rounded(px(7.0))
                        .hover(|s| s.bg(rgb(0xFFFFFF).opacity(0.14)))
                        .on_press(move || cb(pin_state_lg.clone()))
                        .child(icon(IconName::Pin, 14.5, 2.0, || {
                            AdaptiveColor::from(rgb(0xFFFFFF))
                        })),
                )
            })
        };
        view()
            .test_id("result-bubble")
            .w(px(card_w))
            .min_h(px(card_h))
            .px(px(24.0))
            .py(px(18.0))
            .rounded(px(18.0))
            .bg(rgb(0x161618).opacity(0.94))
            .border_1()
            .border_color(rgb(0xFFFFFF).opacity(0.16))
            .shadow_2xl()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .child(view().w(px(28.0)).flex_shrink_0())
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .window_drag(detached)
                    .items_center()
                    .justify_center()
                    .child(
                        text(display_text)
                            .text_size(px(34.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(|| AdaptiveColor::from(rgb(0xFFFFFF))),
                    ),
            )
            .child(
                view()
                    .w(px(28.0))
                    .flex_shrink_0()
                    .gap(px(4.0))
                    .items_center()
                    .child(show_copy_lg.then(|| {
                        button()
                            .test_id("result-copy-btn")
                            .accessibility_label(copy_tip.clone())
                            .tooltip(button_tooltip(copy_tip))
                            .w(px(28.0))
                            .h(px(28.0))
                            .items_center()
                            .justify_center()
                            .rounded(px(7.0))
                            .hover(|s| s.bg(rgb(0xFFFFFF).opacity(0.14)))
                            .on_press(move || {
                                on_copy_lg(ResultCopyPayload::Text(text_to_copy.clone()))
                            })
                            .child(icon(IconName::Copy, 14.5, 2.0, || {
                                AdaptiveColor::from(rgb(0xFFFFFF))
                            }))
                    }))
                    .child(pin_btn_lg)
                    .child(
                        button()
                            .test_id("result-close-btn")
                            .accessibility_label(close_tip.clone())
                            .tooltip(button_tooltip(close_tip))
                            .w(px(28.0))
                            .h(px(28.0))
                            .items_center()
                            .justify_center()
                            .rounded(px(7.0))
                            .hover(|s| s.bg(rgb(0xFFFFFF).opacity(0.14)))
                            .on_press(move || on_close_lg())
                            .child(icon(IconName::X, 14.5, 2.0, || {
                                AdaptiveColor::from(rgb(0xFFFFFF))
                            })),
                    ),
            )
    } else if is_image {
        let (raw_w, raw_h) = image_size.unwrap_or((220.0, 220.0));
        let max_img_w = (card_w - 36.0).max(100.0);
        let max_img_h = (card_h - 74.0).max(100.0);
        let img_w = raw_w.clamp(120.0, 640.0).min(max_img_w);
        let img_h = raw_h.clamp(120.0, 640.0).min(max_img_h);
        let is_svg_media = image_svg.is_some();
        let copy_svg = image_svg.clone();
        let copy_data_uri = image_data_uri.clone();
        let copy_file_path = image_file_path.clone();
        let copy_img_tip: SharedString = t("Copy image").into();
        let caption_text = truncate_result_text(&text_to_copy, 120, 1);
        let on_copy_img = Rc::clone(&on_copy);
        let on_pin_img = on_pin.clone();
        let on_tog_img = on_toggle_top.clone();
        let on_close_img = Rc::clone(&on_close);
        let pin_state_img = state_for_pin.clone();
        let show_copy_img = state.window.allow_copy_button(true);
        let pin_btn_img = if !allow_pin_btn {
            None
        } else if detached {
            always_on_top
                .zip(on_tog_img)
                .map(|(sig, tg)| pin_toggle_btn(sig, false, tg))
        } else {
            on_pin_img.map(|cb| {
                bubble_icon_btn(IconName::Pin, pin_tip, "result-pin-btn", move || {
                    cb(pin_state_img.clone());
                })
            })
        };
        let media_el: AnyElement = if let Some(markup) = image_svg {
            svg(ImageSrc::svg_markup(&markup))
                .w(px(img_w))
                .h(px(img_h))
                .into_element()
        } else if let Some(path) = image_file_path {
            image(ImageSrc::from(SharedString::from(path)))
                .w(px(img_w))
                .h(px(img_h))
                .object_fit(ResizeMode::Contain)
                .into_element()
        } else if let Some(uri) = image_data_uri {
            image(ImageSrc::from(SharedString::from(uri)))
                .w(px(img_w))
                .h(px(img_h))
                .object_fit(ResizeMode::Contain)
                .into_element()
        } else {
            view().into_element()
        };
        let drag_header = detached.then(|| {
            let p_lbl = pinned_lbl.clone();
            let d_lbl = detached_lbl.clone();
            view()
                .w_full()
                .min_w(px(0.0))
                .overflow_hidden()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .window_drag(true)
                .pb(px(2.0))
                .child(icon(IconName::Pin, 12.0, 2.0, move || {
                    if always_on_top.is_some_and(|s| s.get()) {
                        theme().primary
                    } else {
                        theme().muted_foreground
                    }
                }))
                .child(
                    text(move || {
                        feedback.and_then(|sig| sig.get()).unwrap_or_else(|| {
                            if always_on_top.is_some_and(|s| s.get()) {
                                p_lbl.clone()
                            } else {
                                d_lbl.clone()
                            }
                        })
                    })
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if feedback.and_then(|sig| sig.get()).is_some() {
                            theme().primary
                        } else {
                            theme().muted_foreground
                        }
                    })
                    .number_of_lines(1)
                    .truncate(),
                )
        });
        view()
            .test_id("result-bubble")
            .w(px(card_w))
            .min_h(px(card_h))
            .p(px(12.0))
            .gap(px(8.0))
            .rounded(px(14.0))
            .bg(move || theme().popover)
            .border_1()
            .border_color(move || theme().border)
            .shadow_xl()
            .child(drag_header)
            .child(
                view()
                    .w_full()
                    .p(px(6.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(move || theme().border.opacity(0.6))
                    .items_center()
                    .justify_center()
                    .style_with(move |s| {
                        if is_svg_media {
                            s.bg(rgb(0xFFFFFF))
                        } else {
                            s.bg(move || theme().muted.opacity(0.5))
                        }
                    })
                    .child(media_el),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        text(caption_text)
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().muted_foreground)
                            .truncate(),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(2.0))
                            .child(show_copy_img.then(|| {
                                bubble_icon_btn(
                                    IconName::Copy,
                                    copy_img_tip,
                                    "result-copy-btn",
                                    move || {
                                        on_copy_img(ResultCopyPayload::Image {
                                            svg: copy_svg.clone(),
                                            data_uri: copy_data_uri.clone(),
                                            file_path: copy_file_path.clone(),
                                            size: image_size,
                                        });
                                    },
                                )
                            }))
                            .child(pin_btn_img)
                            .child(bubble_icon_btn(
                                IconName::X,
                                close_tip,
                                "result-close-btn",
                                move || on_close_img(),
                            )),
                    ),
            )
    } else {
        let use_top_bar = result_uses_top_bar(&state, &display_text, detached);
        let use_md = state.ok && should_render_markdown(&display_text);
        let body_el: AnyElement = if use_md {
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
            text_view()
                .test_id("result-markdown-view")
                .markdown(SharedString::from(display_text))
                .options(md_opts)
                .selectable(true)
                .links(TextViewLinks::Open)
                .into_element()
        } else {
            text(display_text)
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(14.0))
                .font_weight(FontWeight::NORMAL)
                .style_with(move |s| {
                    if state.ok {
                        s.text_color(text_primary)
                    } else {
                        s.text_color(move || theme().destructive)
                    }
                })
                .into_element()
        };

        let on_paste_btn = Rc::clone(&on_paste);
        let on_copy_btn = Rc::clone(&on_copy);
        let on_close_btn = Rc::clone(&on_close);
        let on_tog_txt = on_toggle_top.clone();
        let pin_state_btn = state_for_pin.clone();
        let show_copy_txt = state.window.allow_copy_button(state.ok);
        let pin_btn_txt = if !state.ok || !allow_pin_btn {
            None
        } else if detached {
            always_on_top
                .zip(on_tog_txt)
                .map(|(sig, tg)| pin_toggle_btn(sig, false, tg))
        } else {
            on_pin.map(|cb| {
                bubble_icon_btn(IconName::Pin, pin_tip, "result-pin-btn", move || {
                    cb(pin_state_btn.clone());
                })
            })
        };

        let action_buttons = view()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
            .child((state.ok && state.pastable).then(|| {
                bubble_icon_btn(
                    IconName::Clipboard,
                    paste_tip,
                    "result-paste-btn",
                    move || on_paste_btn(text_to_paste.clone()),
                )
            }))
            .child(show_copy_txt.then(|| {
                bubble_icon_btn(IconName::Copy, copy_tip, "result-copy-btn", move || {
                    on_copy_btn(ResultCopyPayload::Text(text_to_copy.clone()));
                })
            }))
            .child(pin_btn_txt)
            .child(bubble_icon_btn(
                IconName::X,
                close_tip,
                "result-close-btn",
                move || on_close_btn(),
            ));

        if use_top_bar {
            let max_body_h = (card_h - 38.0).max(40.0);
            let p_lbl = pinned_lbl.clone();
            let d_lbl = detached_lbl.clone();
            let r_lbl = result_lbl.clone();
            let header_row = view()
                .h(px(34.0))
                .px(px(10.0))
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .border_b_1()
                .border_color(move || theme().border.opacity(0.6))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .h_full()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .window_drag(detached)
                        .child(if !state.ok {
                            view()
                                .w(px(14.0))
                                .h(px(14.0))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(AdaptiveColor::rgb(0xFF3B30, 0xFF453A))
                                .items_center()
                                .justify_center()
                                .child(icon(IconName::X, 9.0, 2.8, rgb(0xFFFFFF)))
                                .into_element()
                        } else if detached {
                            icon(IconName::Pin, 12.0, 2.0, move || {
                                if always_on_top.is_some_and(|s| s.get()) {
                                    theme().primary
                                } else {
                                    theme().muted_foreground
                                }
                            })
                            .into_element()
                        } else {
                            view().into_element()
                        })
                        .child(
                            text(move || {
                                feedback.and_then(|sig| sig.get()).unwrap_or_else(|| {
                                    if detached {
                                        if always_on_top.is_some_and(|s| s.get()) {
                                            p_lbl.clone()
                                        } else {
                                            d_lbl.clone()
                                        }
                                    } else {
                                        r_lbl.clone()
                                    }
                                })
                            })
                            .test_id("result-header-title")
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                if feedback.and_then(|sig| sig.get()).is_some() {
                                    theme().primary
                                } else {
                                    theme().muted_foreground
                                }
                            })
                            .number_of_lines(1)
                            .truncate(),
                        ),
                )
                .child(action_buttons);

            view()
                .test_id("result-bubble")
                .w(px(card_w))
                .min_h(px(BAR_HEIGHT + 34.0))
                .max_h(px(card_h))
                .rounded(px(12.0))
                .bg(AdaptiveColor::new(
                    rgb(0xFFFFFF).opacity(0.96),
                    rgb(0x242426).opacity(0.95),
                ))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.08),
                    rgb(0xFFFFFF).opacity(0.13),
                ))
                .shadow_xl()
                .overflow_hidden()
                .child(header_row)
                .child(
                    scroll()
                        .w_full()
                        .min_w(px(0.0))
                        .max_h(px(max_body_h))
                        .px(px(12.0))
                        .py(px(8.0))
                        .child(body_el),
                )
        } else {
            let max_text_h = (card_h - 14.0).max(24.0);
            let text_scroll = scroll()
                .flex_1()
                .min_w(px(0.0))
                .max_h(px(max_text_h))
                .child(body_el);

            view()
                .test_id("result-bubble")
                .w(px(card_w))
                .min_h(px(BAR_HEIGHT))
                .max_h(px(card_h))
                .px(px(12.0))
                .py(px(7.0))
                .rounded(px(11.0))
                .bg(AdaptiveColor::new(
                    rgb(0xFFFFFF).opacity(0.96),
                    rgb(0x242426).opacity(0.95),
                ))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.08),
                    rgb(0xFFFFFF).opacity(0.13),
                ))
                .shadow_xl()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child((!state.ok).then(|| {
                    view()
                        .w(px(16.0))
                        .h(px(16.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(AdaptiveColor::rgb(0xFF3B30, 0xFF453A))
                        .items_center()
                        .justify_center()
                        .child(icon(IconName::X, 10.0, 2.8, rgb(0xFFFFFF)))
                }))
                .child(text_scroll)
                .child(action_buttons)
        }
    };

    if !state.ok {
        v = v.bind_motion(&shake_motion);
    } else if let Some(m) = anim {
        v = v.bind_motion(m);
    }
    v
}
