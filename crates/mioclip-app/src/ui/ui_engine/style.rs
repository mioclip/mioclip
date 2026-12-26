//! Theme tokens, typed `NodeStyle` application, absolute `CardRect` positioning,
//! and reactive 3-state `NodeVisibility` (`Visible` / `KeepSpace` / `Collapse`).

use mioclip_exec::{
    card::{CardColor, CardRect, NodeStyle, NodeVisibility},
    ui::ViewMeta,
};
use nsh_core::{
    element::{ImageSrc, StyleRefinement},
    prelude::*,
};

use crate::ui::icons::{IconName, icon, resolve_icon_name, valid_inline_svg};

pub(crate) fn parse_hex_color(raw: &str) -> Option<Rgba> {
    let hex = raw.trim().strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some(rgb(((r as u32) << 16) | ((g as u32) << 8) | (b as u32)))
        }
        6 => {
            let v = u32::from_str_radix(hex, 16).ok()?;
            Some(rgb(v))
        }
        8 => {
            let v = u32::from_str_radix(hex, 16).ok()?;
            let a = (v & 0xFF) as f32 / 255.0;
            Some(rgb(v >> 8).opacity(a))
        }
        _ => None,
    }
}

pub(crate) fn resolve_single_color(token: &str) -> Option<AdaptiveColor> {
    let trimmed = token.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "primary" | "accent" => Some(AdaptiveColor::rgb(0x007AFF, 0x0A84FF)),
        "muted" => Some(AdaptiveColor::rgb(0x6E6E73, 0x98989D)),
        "danger" | "error" => Some(AdaptiveColor::rgb(0xFF3B30, 0xFF453A)),
        "success" | "ok" => Some(AdaptiveColor::rgb(0x34C759, 0x30D158)),
        "warning" | "warn" => Some(AdaptiveColor::rgb(0xFF9500, 0xFF9F0A)),
        "surface" => Some(AdaptiveColor::new(
            rgb(0x000000).opacity(0.03),
            rgb(0xFFFFFF).opacity(0.05),
        )),
        "default" | "foreground" => Some(AdaptiveColor::rgb(0x1D1D1F, 0xF5F5F7)),
        _ => parse_hex_color(trimmed).map(AdaptiveColor::from),
    }
}

pub(crate) fn resolve_card_color(color: &CardColor) -> Option<AdaptiveColor> {
    match color {
        CardColor::Single(s) => resolve_single_color(s),
        CardColor::Adaptive { light, dark } => {
            let l = parse_hex_color(light)?;
            let d = parse_hex_color(dark)?;
            Some(AdaptiveColor::new(l, d))
        }
    }
}

pub(crate) fn tone_color(tone: Option<&str>) -> AdaptiveColor {
    match tone.map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("muted") => AdaptiveColor::rgb(0x6E6E73, 0x98989D),
        Some("accent" | "primary") => AdaptiveColor::rgb(0x007AFF, 0x0A84FF),
        Some("danger" | "error") => AdaptiveColor::rgb(0xFF3B30, 0xFF453A),
        Some("success" | "ok") => AdaptiveColor::rgb(0x34C759, 0x30D158),
        Some("warning" | "warn") => AdaptiveColor::rgb(0xFF9500, 0xFF9F0A),
        _ => AdaptiveColor::rgb(0x1D1D1F, 0xF5F5F7),
    }
}

pub(crate) fn font_weight_token(w: Option<&str>) -> FontWeight {
    match w.map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("bold") => FontWeight::BOLD,
        Some("semibold") => FontWeight::SEMIBOLD,
        Some("medium") => FontWeight::MEDIUM,
        _ => FontWeight::NORMAL,
    }
}

pub(crate) fn gap_px(gap: Option<&str>) -> f32 {
    match gap.map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("none") => 0.0,
        Some("xs") => 4.0,
        Some("md") => 12.0,
        Some("lg") => 16.0,
        _ => 8.0,
    }
}

pub(crate) fn text_size_px(size: Option<&str>) -> f32 {
    match size.map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("xs") => 11.0,
        Some("sm") => 12.0,
        Some("lg") => 16.0,
        Some("xl") => 20.0,
        _ => 13.5,
    }
}

pub(crate) fn resolve_node_style(
    meta: &ViewMeta,
    style: &Option<mioclip_exec::card::StyleRef>,
) -> Option<NodeStyle> {
    match style.as_ref()? {
        mioclip_exec::card::StyleRef::Inline(s) => Some((**s).clone()),
        mioclip_exec::card::StyleRef::Named(name) => meta.styles.get(name).cloned(),
    }
}

pub(crate) fn apply_box_style_refinement(
    mut s: StyleRefinement,
    st: Option<&NodeStyle>,
) -> StyleRefinement {
    let Some(st) = st else {
        return s;
    };
    if let Some(bg) = st.bg.as_ref().and_then(resolve_card_color) {
        s = s.bg(bg);
    }
    if let Some(bc) = st.border_color.as_ref().and_then(resolve_card_color) {
        s = s.border_color(bc);
    }
    if let Some(bw) = st.border_width
        && bw > 0.0
    {
        s = s.border_1();
    }
    if let Some(r) = st.radius {
        s = s.rounded(px(r));
    }
    if let Some(pad) = st.padding {
        let [t, r, b, l] = pad.to_quad();
        s = s.pt(px(t)).pr(px(r)).pb(px(b)).pl(px(l));
    }
    if let Some(w) = st.width {
        s = s.w(px(w));
    }
    if let Some(h) = st.height {
        s = s.h(px(h));
    }
    if let Some(mw) = st.min_width {
        s = s.min_w(px(mw));
    }
    if let Some(mw) = st.max_width {
        s = s.max_w(px(mw));
    }
    if let Some(mh) = st.min_height {
        s = s.min_h(px(mh));
    }
    if let Some(mh) = st.max_height {
        s = s.max_h(px(mh));
    }
    if let Some(f) = st.flex
        && f >= 1.0
    {
        s = s.flex_1().min_w(px(0.0));
    }
    if let Some(op) = st.opacity {
        s = s.opacity(op);
    }
    if let Some(a) = st.align.as_deref() {
        s = match a {
            "center" => s.items_center(),
            "end" => s.items_end(),
            "start" => s.items_start(),
            _ => s,
        };
    }
    if st.wrap == Some(true) {
        s = s.flex_wrap();
    }
    s
}

/// Applies NSH reactive `NodeStyle` (including `style: null` clear reverting cleanly
/// to defaults) and 3-state `NodeVisibility` without remounting the underlying node.
pub(crate) fn apply_reactive_style_and_visibility(
    el: View,
    meta_sig: Option<Signal<ViewMeta>>,
    node_sig: Option<Signal<mioclip_exec::card::CardNode>>,
    fallback_style: Option<NodeStyle>,
    fallback_vis: NodeVisibility,
) -> View {
    el.style_with(move |s| {
        let (st_opt, vis) = if let Some(ns) = node_sig
            && let Some(node) = ns.try_get()
        {
            let common_style = node.common().and_then(|c| c.style.clone());
            let resolved = if let Some(ms) = meta_sig
                && let Some(meta) = ms.try_get()
            {
                resolve_node_style(&meta, &common_style)
            } else {
                match common_style {
                    Some(mioclip_exec::card::StyleRef::Inline(st)) => Some(*st),
                    _ => fallback_style.clone(),
                }
            };
            (resolved, node.visibility())
        } else {
            (fallback_style.clone(), fallback_vis)
        };
        let styled = apply_box_style_refinement(s, st_opt.as_ref());
        match vis {
            NodeVisibility::Visible => styled,
            NodeVisibility::KeepSpace => styled.invisible(),
            NodeVisibility::Collapse => styled.hidden(),
        }
    })
}

pub(crate) fn wrap_rect(el: View, rect: Option<CardRect>) -> View {
    let Some(r) = rect else {
        return el;
    };
    let mut positioned = el.absolute();
    if let Some(x) = r.x {
        positioned = positioned.left(px(x));
    }
    if let Some(y) = r.y {
        positioned = positioned.top(px(y));
    }
    if let Some(right) = r.right {
        positioned = positioned.right(px(right));
    }
    if let Some(bottom) = r.bottom {
        positioned = positioned.bottom(px(bottom));
    }
    if let Some(w) = r.w {
        positioned = positioned.w(px(w));
    }
    if let Some(h) = r.h {
        positioned = positioned.h(px(h));
    }
    positioned
}

pub(crate) fn render_icon_or_svg(raw_name: &str, size_px: f32, color: AdaptiveColor) -> AnyElement {
    if let Some(markup) = valid_inline_svg(Some(raw_name)) {
        return svg(ImageSrc::svg_markup(&markup))
            .w(px(size_px))
            .h(px(size_px))
            .into_element();
    }
    let ic = resolve_icon_name(Some(raw_name)).unwrap_or(IconName::Sparkles);
    icon(ic, size_px, 1.85, color).into_element()
}

#[cfg(test)]
mod tests {
    use super::parse_hex_color;

    #[test]
    fn parse_hex_color_rejects_multibyte_three_byte_strings() {
        assert!(parse_hex_color("#红").is_none());
        assert!(parse_hex_color("#中").is_none());
        assert!(parse_hex_color("#éa").is_none());
        assert!(parse_hex_color("#abc").is_some());
        assert!(parse_hex_color("#112233").is_some());
        assert!(parse_hex_color("#11223380").is_some());
    }
}
