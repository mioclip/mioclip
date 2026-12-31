//! Native inline/split/result Diff renderer shared by `mioclip.showDiff` and `ui.diff`.

use std::sync::atomic::{AtomicU8, Ordering};

use mioclip_exec::ui::{NodeKey, UiNode};
use nsh_base::theme;
use nsh_core::prelude::*;

use super::interaction::ViewCtx;
use super::style::{apply_reactive_style_and_visibility, resolve_node_style, wrap_rect};
use crate::i18n::{t, t_owned};
use crate::ui::controls::{SegmentedOption, apple_segmented_auto};
use crate::ui::surface::{text_muted, text_primary};

const MAX_TOKEN_LCS_CELLS: usize = 250_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DiffKind {
    Equal,
    Delete,
    Insert,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DiffSegment {
    pub kind: DiffKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct DiffStats {
    pub added_chars: usize,
    pub deleted_chars: usize,
    pub has_changes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffMode {
    Inline,
    Split,
    Result,
}

const LAST_MODE_INLINE: u8 = 0;
const LAST_MODE_SPLIT: u8 = 1;
static LAST_USER_DIFF_MODE: AtomicU8 = AtomicU8::new(LAST_MODE_INLINE);

fn remembered_diff_mode() -> DiffMode {
    match LAST_USER_DIFF_MODE.load(Ordering::Relaxed) {
        LAST_MODE_SPLIT => DiffMode::Split,
        _ => DiffMode::Inline,
    }
}

fn remember_user_diff_mode(mode: DiffMode) {
    match mode {
        DiffMode::Inline => LAST_USER_DIFF_MODE.store(LAST_MODE_INLINE, Ordering::Relaxed),
        DiffMode::Split => LAST_USER_DIFF_MODE.store(LAST_MODE_SPLIT, Ordering::Relaxed),
        DiffMode::Result => {}
    }
}

impl DiffMode {
    fn from_explicit(raw: Option<&str>) -> Option<Self> {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("inline") => Some(Self::Inline),
            Some("split") => Some(Self::Split),
            Some("result") => Some(Self::Result),
            _ => None,
        }
    }

    fn resolve_initial(raw: Option<&str>) -> Self {
        Self::from_explicit(raw).unwrap_or_else(remembered_diff_mode)
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Inline => "inline",
            Self::Split => "split",
            Self::Result => "result",
        }
    }
}

fn is_cjk_or_fullwidth(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x3000..=0x303F // CJK symbols & punctuation
            | 0x3040..=0x309F // Hiragana
            | 0x30A0..=0x30FF // Katakana
            | 0x3400..=0x4DBF // CJK Unified Ext A
            | 0x4E00..=0x9FFF // CJK Unified
            | 0xAC00..=0xD7AF // Hangul
            | 0xF900..=0xFAFF // CJK Compatibility
            | 0xFF00..=0xFFEF // Halfwidth & Fullwidth forms
    )
}

fn is_ascii_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '\''
}

pub(super) fn tokenize_for_diff(input: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut iter = input.char_indices().peekable();
    while let Some((start, ch)) = iter.next() {
        if ch == '\r' {
            let mut end = start + ch.len_utf8();
            if let Some(&(next_idx, '\n')) = iter.peek() {
                end = next_idx + 1;
                iter.next();
            }
            tokens.push(&input[start..end]);
        } else if ch == '\n' || is_cjk_or_fullwidth(ch) {
            tokens.push(&input[start..start + ch.len_utf8()]);
        } else if is_ascii_word_char(ch) {
            let mut end = start + ch.len_utf8();
            while let Some(&(next_idx, next_ch)) = iter.peek() {
                if is_ascii_word_char(next_ch) {
                    end = next_idx + next_ch.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
            tokens.push(&input[start..end]);
        } else if ch == ' ' || ch == '\t' {
            let mut end = start + ch.len_utf8();
            while let Some(&(next_idx, next_ch)) = iter.peek() {
                if next_ch == ' ' || next_ch == '\t' {
                    end = next_idx + next_ch.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
            tokens.push(&input[start..end]);
        } else {
            tokens.push(&input[start..start + ch.len_utf8()]);
        }
    }
    tokens
}

fn split_lines_keep_newline(input: &str) -> Vec<&str> {
    if input.is_empty() {
        return Vec::new();
    }
    input.split_inclusive('\n').collect()
}

fn push_segment(out: &mut Vec<DiffSegment>, kind: DiffKind, s: &str) {
    if s.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.kind == kind
    {
        last.text.push_str(s);
    } else {
        out.push(DiffSegment {
            kind,
            text: s.to_owned(),
        });
    }
}

fn lcs_diff_slices<'a>(a: &[&'a str], b: &[&'a str], out: &mut Vec<DiffSegment>) {
    let mut prefix = 0usize;
    let max_pre = a.len().min(b.len());
    while prefix < max_pre && a[prefix] == b[prefix] {
        prefix += 1;
    }
    for tok in &a[..prefix] {
        push_segment(out, DiffKind::Equal, tok);
    }

    let mut a_end = a.len();
    let mut b_end = b.len();
    while a_end > prefix && b_end > prefix && a[a_end - 1] == b[b_end - 1] {
        a_end -= 1;
        b_end -= 1;
    }

    let a_mid = &a[prefix..a_end];
    let b_mid = &b[prefix..b_end];
    let m = a_mid.len();
    let n = b_mid.len();

    if m == 0 {
        for tok in b_mid {
            push_segment(out, DiffKind::Insert, tok);
        }
    } else if n == 0 {
        for tok in a_mid {
            push_segment(out, DiffKind::Delete, tok);
        }
    } else if m.saturating_mul(n) <= MAX_TOKEN_LCS_CELLS {
        let cols = n + 1;
        let mut dp = vec![0u32; (m + 1) * cols];
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                dp[i * cols + j] = if a_mid[i] == b_mid[j] {
                    dp[(i + 1) * cols + (j + 1)] + 1
                } else {
                    dp[(i + 1) * cols + j].max(dp[i * cols + (j + 1)])
                };
            }
        }
        let mut i = 0usize;
        let mut j = 0usize;
        while i < m && j < n {
            if a_mid[i] == b_mid[j] {
                push_segment(out, DiffKind::Equal, a_mid[i]);
                i += 1;
                j += 1;
            } else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
                push_segment(out, DiffKind::Delete, a_mid[i]);
                i += 1;
            } else {
                push_segment(out, DiffKind::Insert, b_mid[j]);
                j += 1;
            }
        }
        while i < m {
            push_segment(out, DiffKind::Delete, a_mid[i]);
            i += 1;
        }
        while j < n {
            push_segment(out, DiffKind::Insert, b_mid[j]);
            j += 1;
        }
    } else {
        for tok in a_mid {
            push_segment(out, DiffKind::Delete, tok);
        }
        for tok in b_mid {
            push_segment(out, DiffKind::Insert, tok);
        }
    }

    for tok in &a[a_end..] {
        push_segment(out, DiffKind::Equal, tok);
    }
}

pub(super) fn compute_diff_segments(
    original: &str,
    modified: &str,
) -> (Vec<DiffSegment>, DiffStats) {
    if original == modified {
        let segs = if original.is_empty() {
            Vec::new()
        } else {
            vec![DiffSegment {
                kind: DiffKind::Equal,
                text: original.to_owned(),
            }]
        };
        return (segs, DiffStats::default());
    }

    let a_tokens = tokenize_for_diff(original);
    let b_tokens = tokenize_for_diff(modified);

    let mut prefix = 0usize;
    let max_pre = a_tokens.len().min(b_tokens.len());
    while prefix < max_pre && a_tokens[prefix] == b_tokens[prefix] {
        prefix += 1;
    }
    let mut a_end = a_tokens.len();
    let mut b_end = b_tokens.len();
    while a_end > prefix && b_end > prefix && a_tokens[a_end - 1] == b_tokens[b_end - 1] {
        a_end -= 1;
        b_end -= 1;
    }

    let mut segments = Vec::new();
    let mid_cells = (a_end - prefix).saturating_mul(b_end - prefix);
    if mid_cells <= MAX_TOKEN_LCS_CELLS {
        lcs_diff_slices(&a_tokens, &b_tokens, &mut segments);
    } else {
        let a_lines = split_lines_keep_newline(original);
        let b_lines = split_lines_keep_newline(modified);
        lcs_diff_slices(&a_lines, &b_lines, &mut segments);
    }

    let mut stats = DiffStats::default();
    for seg in &segments {
        match seg.kind {
            DiffKind::Equal => {}
            DiffKind::Delete => {
                stats.deleted_chars += seg.text.chars().count();
                stats.has_changes = true;
            }
            DiffKind::Insert => {
                stats.added_chars += seg.text.chars().count();
                stats.has_changes = true;
            }
        }
    }
    (segments, stats)
}

fn delete_bg() -> AdaptiveColor {
    AdaptiveColor::new(rgb(0xFF3B30).opacity(0.14), rgb(0xFF453A).opacity(0.24))
}

fn delete_fg() -> AdaptiveColor {
    AdaptiveColor::rgb(0xC62828, 0xFF7B72)
}

fn insert_bg() -> AdaptiveColor {
    AdaptiveColor::new(rgb(0x34C759).opacity(0.16), rgb(0x30D158).opacity(0.24))
}

fn insert_fg() -> AdaptiveColor {
    AdaptiveColor::rgb(0x1B7F3B, 0x56D364)
}

fn diff_panel_card(child: View) -> View {
    view()
        .rounded(px(10.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.75),
            rgb(0xFFFFFF).opacity(0.045),
        ))
        .overflow_hidden()
        .child(child)
}

fn build_diff_paragraph(segments: &[DiffSegment], mode: DiffMode, is_mono: bool) -> Text {
    let mut root = text("")
        .text_size(px(if is_mono { 12.5 } else { 13.5 }))
        .line_height(px(if is_mono { 20.0 } else { 22.0 }))
        .font_weight(FontWeight::NORMAL)
        .text_color(text_primary)
        .selectable(true);
    if is_mono {
        root = root.font_family("monospace");
    }
    for seg in segments {
        let should_include = match (mode, seg.kind) {
            (DiffMode::Inline, _) => true,
            (DiffMode::Split, _) => true,
            (DiffMode::Result, DiffKind::Equal | DiffKind::Insert) => true,
            (DiffMode::Result, DiffKind::Delete) => false,
        };
        if !should_include {
            continue;
        }
        let span = match seg.kind {
            DiffKind::Equal => text(SharedString::from(seg.text.clone())).text_color(text_primary),
            DiffKind::Delete => text(SharedString::from(seg.text.clone()))
                .line_through()
                .text_color(delete_fg())
                .bg(delete_bg()),
            DiffKind::Insert => {
                if mode == DiffMode::Result {
                    text(SharedString::from(seg.text.clone())).text_color(text_primary)
                } else {
                    text(SharedString::from(seg.text.clone()))
                        .text_color(insert_fg())
                        .bg(insert_bg())
                }
            }
        };
        root = root.child(span);
    }
    root
}

fn build_split_side_paragraph(segments: &[DiffSegment], show_deletes: bool, is_mono: bool) -> Text {
    let mut root = text("")
        .text_size(px(if is_mono { 12.5 } else { 13.5 }))
        .line_height(px(if is_mono { 20.0 } else { 22.0 }))
        .font_weight(FontWeight::NORMAL)
        .text_color(text_primary)
        .selectable(true);
    if is_mono {
        root = root.font_family("monospace");
    }
    for seg in segments {
        match seg.kind {
            DiffKind::Equal => {
                root =
                    root.child(text(SharedString::from(seg.text.clone())).text_color(text_primary));
            }
            DiffKind::Delete if show_deletes => {
                root = root.child(
                    text(SharedString::from(seg.text.clone()))
                        .line_through()
                        .text_color(delete_fg())
                        .bg(delete_bg()),
                );
            }
            DiffKind::Insert if !show_deletes => {
                root = root.child(
                    text(SharedString::from(seg.text.clone()))
                        .text_color(insert_fg())
                        .bg(insert_bg()),
                );
            }
            _ => {}
        }
    }
    root
}

pub(super) fn render_diff_node(key: NodeKey, node: &UiNode, ctx: &ViewCtx, in_row: bool) -> View {
    let UiNode::Diff {
        common,
        original: init_orig,
        modified: init_mod,
        mode: init_mode,
        original_label: init_orig_label,
        modified_label: init_mod_label,
        show_mode_switch,
        mono,
    } = node
    else {
        return view();
    };

    let meta = ctx.session.view_meta_snapshot(ctx.view_id);
    let meta_sig_opt = ctx
        .session
        .root_signals(ctx.view_id)
        .map(|(_, _, _, m, _, _)| m);
    let node_sig_opt = ctx.session.node_sig(ctx.view_id, key);
    let st = resolve_node_style(&meta, &common.style);
    let init_vis = common.hidden;
    let nid = common.id.clone().unwrap_or_else(|| "diff".to_owned());
    let is_mono_init = st.as_ref().and_then(|s| s.mono).unwrap_or(*mono);
    let show_switch = *show_mode_switch;
    let orig_lbl_fb = init_orig_label.clone();
    let mod_lbl_fb = init_mod_label.clone();
    let orig_fb = init_orig.clone();
    let mod_fb = init_mod.clone();

    let mode_sig = signal(DiffMode::resolve_initial(init_mode.as_deref()));
    let last_ext_mode = stored(init_mode.clone());
    if let Some(ns) = node_sig_opt {
        effect(move || {
            let ext_mode = ns.try_get().and_then(|n| match n {
                UiNode::Diff { mode, .. } => mode,
                _ => None,
            });
            let changed = last_ext_mode
                .try_with(|prev| {
                    if *prev != ext_mode {
                        *prev = ext_mode.clone();
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if changed && let Some(m) = DiffMode::from_explicit(ext_mode.as_deref()) {
                let _ = mode_sig.try_set(m);
            }
        });
    }

    let diff_memo = computed(move || {
        let (cur_orig, cur_mod, cur_mono, cur_orig_lbl, cur_mod_lbl) = node_sig_opt
            .and_then(|s| s.try_get())
            .and_then(|n| match n {
                UiNode::Diff {
                    original,
                    modified,
                    mono,
                    original_label,
                    modified_label,
                    ..
                } => Some((original, modified, mono, original_label, modified_label)),
                _ => None,
            })
            .unwrap_or_else(|| {
                (
                    orig_fb.clone(),
                    mod_fb.clone(),
                    is_mono_init,
                    orig_lbl_fb.clone(),
                    mod_lbl_fb.clone(),
                )
            });
        let (segments, stats) = compute_diff_segments(&cur_orig, &cur_mod);
        (segments, stats, cur_mono, cur_orig_lbl, cur_mod_lbl)
    });

    let flex_fill = !in_row && st.as_ref().and_then(|s| s.flex).is_some_and(|f| f >= 1.0);
    let mut container = view()
        .test_id(&format!("card-diff-{nid}"))
        .flex_col()
        .gap(px(8.0))
        .min_w(px(0.0));
    if flex_fill {
        container = container.flex_1().min_h(px(120.0)).w_full();
    } else if !in_row && common.rect.is_none() {
        container = container.w_full();
    }

    if show_switch {
        let stats_el = dynamic(move || {
            let stats = diff_memo.with(|(_, st, _, _, _)| *st);
            if !stats.has_changes {
                return text(move || SharedString::from(t("No changes")))
                    .text_size(px(11.5))
                    .text_color(text_muted)
                    .into_element();
            }
            let mut row = view().flex_row().items_center().gap(px(6.0));
            if stats.deleted_chars > 0 {
                row = row.child(
                    view()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(5.0))
                        .bg(delete_bg())
                        .child(
                            text(format!("−{}", stats.deleted_chars))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(delete_fg()),
                        ),
                );
            }
            if stats.added_chars > 0 {
                row = row.child(
                    view()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(5.0))
                        .bg(insert_bg())
                        .child(
                            text(format!("+{}", stats.added_chars))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(insert_fg()),
                        ),
                );
            }
            row.into_element()
        });

        let nid_switch = nid.clone();
        let switch_el = dynamic(move || {
            let _ = crate::i18n::language();
            let nid_in = nid_switch.clone();
            untracked(move || {
                let make_opt = |value: &'static str, label: SharedString| {
                    let opt = SegmentedOption::new(value, label);
                    if nid_in.is_empty() {
                        opt
                    } else {
                        opt.with_test_id(format!("card-diff-{nid_in}-mode-{value}"))
                    }
                };
                apple_segmented_auto(
                    true,
                    vec![
                        make_opt("inline", t_owned("Inline")),
                        make_opt("split", t_owned("Split")),
                        make_opt("result", t_owned("Result")),
                    ],
                    move || SharedString::from(mode_sig.get().as_str()),
                    || false,
                    move |next| {
                        if let Some(m) = DiffMode::from_explicit(Some(next)) {
                            remember_user_diff_mode(m);
                            let _ = mode_sig.try_set(m);
                        }
                    },
                )
            })
        });

        container = container.child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .flex_shrink_0()
                .child(stats_el)
                .child(switch_el),
        );
    }

    let nid_body = nid.clone();
    let body = dynamic(move || {
        let mode = mode_sig.get();
        let (segments, _stats, is_mono, orig_lbl, mod_lbl) = diff_memo.get();
        match mode {
            DiffMode::Inline => {
                let para = build_diff_paragraph(&segments, DiffMode::Inline, is_mono);
                let mut sc = scroll()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(view().p(px(12.0)).w_full().child(para));
                if !flex_fill {
                    sc = sc.max_h(px(320.0));
                }
                let mut card = diff_panel_card(view().flex_1().min_h(px(0.0)).child(sc));
                if flex_fill {
                    card = card.flex_1().min_h(px(0.0));
                }
                card.into_element()
            }
            DiffMode::Result => {
                let para = build_diff_paragraph(&segments, DiffMode::Result, is_mono);
                let mut sc = scroll()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(view().p(px(12.0)).w_full().child(para));
                if !flex_fill {
                    sc = sc.max_h(px(320.0));
                }
                let mut card = diff_panel_card(view().flex_1().min_h(px(0.0)).child(sc));
                if flex_fill {
                    card = card.flex_1().min_h(px(0.0));
                }
                card.into_element()
            }
            DiffMode::Split => {
                let left_title = orig_lbl
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| t_owned("Original").to_string());
                let right_title = mod_lbl
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| t_owned("Modified").to_string());

                let side_card = |label: String,
                                 is_right: bool,
                                 para: Text,
                                 side_test_id: Option<String>| {
                    let dot_color = if is_right { insert_fg() } else { delete_fg() };
                    let mut sc = scroll()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .child(view().p(px(10.0)).w_full().child(para));
                    if !flex_fill {
                        sc = sc.max_h(px(300.0));
                    }
                    let inner = view()
                        .flex_col()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .px(px(10.0))
                                .py(px(6.0))
                                .border_b_1()
                                .border_color(move || theme().border)
                                .flex_shrink_0()
                                .child(view().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot_color))
                                .child(
                                    text(SharedString::from(label))
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(text_muted),
                                ),
                        )
                        .child(sc);
                    let mut card = diff_panel_card(inner).flex_1().min_w(px(0.0));
                    if let Some(tid) = side_test_id {
                        card = card.test_id(&tid);
                    }
                    if flex_fill {
                        card = card.min_h(px(0.0));
                    }
                    card
                };

                let orig_tid =
                    (!nid_body.is_empty()).then(|| format!("card-diff-{nid_body}-split-orig"));
                let mod_tid =
                    (!nid_body.is_empty()).then(|| format!("card-diff-{nid_body}-split-mod"));
                let mut row = view()
                    .flex_row()
                    .gap(px(10.0))
                    .w_full()
                    .min_w(px(0.0))
                    .child(side_card(
                        left_title,
                        false,
                        build_split_side_paragraph(&segments, true, is_mono),
                        orig_tid,
                    ))
                    .child(side_card(
                        right_title,
                        true,
                        build_split_side_paragraph(&segments, false, is_mono),
                        mod_tid,
                    ));
                if flex_fill {
                    row = row.flex_1().min_h(px(0.0));
                }
                row.into_element()
            }
        }
    });

    container = container.child(body);
    apply_reactive_style_and_visibility(
        wrap_rect(container, common.rect),
        meta_sig_opt,
        node_sig_opt,
        st,
        init_vis,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_english_word_diff() {
        let (segs, stats) = compute_diff_segments(
            "I went to the big store today.",
            "I went to the small shop today.",
        );
        assert!(stats.has_changes);
        assert_eq!(stats.deleted_chars, "big".len() + "store".len());
        assert_eq!(stats.added_chars, "small".len() + "shop".len());
        let reconstructed_old: String = segs
            .iter()
            .filter(|s| s.kind != DiffKind::Insert)
            .map(|s| s.text.as_str())
            .collect();
        let reconstructed_new: String = segs
            .iter()
            .filter(|s| s.kind != DiffKind::Delete)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(reconstructed_old, "I went to the big store today.");
        assert_eq!(reconstructed_new, "I went to the small shop today.");
    }

    #[test]
    fn computes_cjk_char_and_mixed_diff() {
        let orig = "我昨天去吃了一顿非常好吃的晚饭，感觉很开行。";
        let modi = "我昨天吃了一顿非常美味的晚饭，感觉很开心。";
        let (segs, stats) = compute_diff_segments(orig, modi);
        assert!(stats.has_changes);
        let dels: Vec<&str> = segs
            .iter()
            .filter(|s| s.kind == DiffKind::Delete)
            .map(|s| s.text.as_str())
            .collect();
        let ins: Vec<&str> = segs
            .iter()
            .filter(|s| s.kind == DiffKind::Insert)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(dels, vec!["去", "好吃", "行"]);
        assert_eq!(ins, vec!["美味", "心"]);
    }

    #[test]
    fn handles_identical_and_pure_insert_or_delete() {
        let (eq_segs, eq_stats) = compute_diff_segments("same", "same");
        assert!(!eq_stats.has_changes);
        assert_eq!(eq_segs.len(), 1);
        assert_eq!(eq_segs[0].kind, DiffKind::Equal);

        let (ins_segs, ins_stats) = compute_diff_segments("", "hello");
        assert!(ins_stats.has_changes);
        assert_eq!(ins_stats.added_chars, 5);
        assert_eq!(ins_stats.deleted_chars, 0);
        assert_eq!(ins_segs[0].kind, DiffKind::Insert);

        let (del_segs, del_stats) = compute_diff_segments("bye", "");
        assert!(del_stats.has_changes);
        assert_eq!(del_stats.deleted_chars, 3);
        assert_eq!(del_stats.added_chars, 0);
        assert_eq!(del_segs[0].kind, DiffKind::Delete);
    }

    #[test]
    fn falls_back_to_line_diff_for_huge_inputs() {
        let old = (0..600)
            .map(|i| format!("token{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let new = (0..600)
            .map(|i| format!("other{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let (segs, stats) = compute_diff_segments(&old, &new);
        assert!(stats.has_changes);
        let reconstructed_new: String = segs
            .iter()
            .filter(|s| s.kind != DiffKind::Delete)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(reconstructed_new, new);
    }

    #[test]
    fn remembers_last_user_diff_mode_excluding_result() {
        remember_user_diff_mode(DiffMode::Inline);
        assert_eq!(DiffMode::resolve_initial(None), DiffMode::Inline);

        // Explicit mode overrides without overwriting remembered preference.
        assert_eq!(DiffMode::resolve_initial(Some("split")), DiffMode::Split);
        assert_eq!(DiffMode::resolve_initial(None), DiffMode::Inline);

        // User switching to split is remembered; result does not overwrite it.
        remember_user_diff_mode(DiffMode::Split);
        assert_eq!(DiffMode::resolve_initial(None), DiffMode::Split);
        remember_user_diff_mode(DiffMode::Result);
        assert_eq!(DiffMode::resolve_initial(None), DiffMode::Split);

        // Explicit inline still overrides remembered split.
        assert_eq!(DiffMode::resolve_initial(Some("inline")), DiffMode::Inline);

        remember_user_diff_mode(DiffMode::Inline);
    }
}
