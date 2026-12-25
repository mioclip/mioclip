//! Floating action bar buttons, preview bar, confirmation pill & overlay transitions.

use std::{cell::RefCell, rc::Rc, time::Duration};

use nsh_base::{MarkdownOptions, TextViewLinks, button, text_view, theme};
use nsh_core::canvas::LineCap;
use nsh_core::element::{AnimatedValue, ImageSrc, Painter, Radians};
use nsh_core::prelude::*;

use crate::backend::iconify::{
    get_cached_svg, icon_cache_revision, parse_iconify_id, resolve_cached_svg,
};
use crate::backend::{ActionOffer, MenuEntry};
use crate::i18n::{english, t_owned};
use crate::ui::controls::{button_tooltip, button_tooltip_with_delay};
use crate::ui::icons::{IconName, icon, resolve_icon_name, svg_icon, valid_inline_svg};
use crate::ui::surface::text_primary;

pub const BAR_HEIGHT: f32 = 40.0;
pub const BAR_PAD_X: f32 = 16.0;
pub const BAR_PAD_TOP: f32 = 12.0;
pub const BAR_PAD_BOTTOM: f32 = 18.0;
pub const CONFIRM_PILL_MIN_WIDTH: f32 = 136.0;

/// Dimensional metrics for a toolbar display size preset.
/// Spacing, padding, margins, separator width, and `DROP_GAP` stay constant across presets;
/// `icon_btn_w - icon_size` stays at `12.0` so icon-to-icon gaps never grow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarMetrics {
    pub bar_h: f32,
    pub btn_h: f32,
    pub icon_btn_w: f32,
    pub min_text_btn_w: f32,
    pub icon_size: f32,
    pub font_size: f32,
    pub pill_radius: f32,
    pub btn_radius: f32,
    pub sep_h: f32,
    pub scale: f32,
}

impl BarMetrics {
    pub const fn for_size(raw: u8) -> Self {
        Self::for_size_scaled(raw, 1.0)
    }

    pub const fn for_size_scaled(raw: u8, scale: f32) -> Self {
        let base = match raw {
            0 => Self {
                bar_h: 36.0,
                btn_h: 30.0,
                icon_btn_w: 28.0,
                min_text_btn_w: 32.0,
                icon_size: 16.0,
                font_size: 11.5,
                pill_radius: 9.5,
                btn_radius: 7.0,
                sep_h: 15.0,
                scale: 1.0,
            },
            2 => Self {
                bar_h: 44.0,
                btn_h: 38.0,
                icon_btn_w: 32.0,
                min_text_btn_w: 32.0,
                icon_size: 20.0,
                font_size: 13.5,
                pill_radius: 11.5,
                btn_radius: 8.5,
                sep_h: 19.0,
                scale: 1.0,
            },
            3 => Self {
                bar_h: 48.0,
                btn_h: 42.0,
                icon_btn_w: 34.0,
                min_text_btn_w: 32.0,
                icon_size: 22.0,
                font_size: 14.5,
                pill_radius: 12.5,
                btn_radius: 9.0,
                sep_h: 21.0,
                scale: 1.0,
            },
            _ => Self {
                bar_h: 40.0,
                btn_h: 34.0,
                icon_btn_w: 30.0,
                min_text_btn_w: 32.0,
                icon_size: 18.0,
                font_size: 12.5,
                pill_radius: 10.5,
                btn_radius: 8.0,
                sep_h: 17.0,
                scale: 1.0,
            },
        };
        Self {
            bar_h: base.bar_h * scale,
            btn_h: base.btn_h * scale,
            icon_btn_w: base.icon_btn_w * scale,
            min_text_btn_w: base.min_text_btn_w * scale,
            icon_size: base.icon_size * scale,
            font_size: base.font_size * scale,
            pill_radius: base.pill_radius * scale,
            btn_radius: base.btn_radius * scale,
            sep_h: base.sep_h * scale,
            scale,
        }
    }
}

impl Default for BarMetrics {
    fn default() -> Self {
        Self::for_size(1)
    }
}

pub const DROP_GAP: f32 = 4.0;
const SCREEN_MARGIN: f32 = 8.0;
/// Logical distance (DIP) outside the toolbar's visual AABB beyond which the
/// bar auto-dismisses after [`BAR_AWAY_DISMISS_MS`].
pub const BAR_AWAY_DISMISS_DISTANCE_DIP: f32 = 150.0;
/// Delay before auto-dismissing when the cursor stays beyond
/// [`BAR_AWAY_DISMISS_DISTANCE_DIP`].
pub const BAR_AWAY_DISMISS_MS: u64 = 500;

/// Returns the visible bounding box `[left, top, right, bottom]` in logical DIP
/// covering the main pill and any expanded submenu panels (excluding shadow padding).
pub fn overlay_visual_aabb(layout: &OverlayLayout) -> [f32; 4] {
    [
        layout.win_x + BAR_PAD_X,
        layout.win_y + BAR_PAD_TOP,
        layout.win_x + layout.win_w - BAR_PAD_X,
        layout.win_y + layout.win_h - BAR_PAD_BOTTOM,
    ]
}

/// Euclidean distance in logical DIP from `(cx, cy)` to `aabb` (`0.0` when inside).
pub fn aabb_distance_dip(cx: f32, cy: f32, aabb: [f32; 4]) -> f32 {
    let [left, top, right, bottom] = aabb;
    let dx = (left - cx).max(0.0).max(cx - right);
    let dy = (top - cy).max(0.0).max(cy - bottom);
    dx.hypot(dy)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarPlace {
    Above,
    Below,
}

impl BarPlace {
    pub fn parse(raw: Option<&str>) -> Self {
        if raw == Some("above") {
            Self::Above
        } else {
            Self::Below
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionBarState {
    pub x: f64,
    pub y: f64,
    pub rev: u32,
    pub place: BarPlace,
    pub labels: Vec<ActionOffer>,
    pub work_area: Option<[f32; 4]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResultBubbleState {
    pub x: f64,
    pub y: f64,
    pub rev: u32,
    pub place: BarPlace,
    pub text: String,
    pub ok: bool,
    pub pastable: bool,
    pub large: bool,
    pub preview: bool,
    pub image_svg: Option<String>,
    pub image_data_uri: Option<String>,
    pub image_file_path: Option<String>,
    pub image_size: Option<(f32, f32)>,
    pub bubble_id: u64,
    pub window: mioclip_exec::BubbleWindowOpts,
    pub card: Option<mioclip_exec::card::ResultCardDoc>,
    pub work_area: Option<[f32; 4]>,
}

impl Default for ActionBarState {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            rev: 0,
            place: BarPlace::Below,
            labels: Vec::new(),
            work_area: None,
        }
    }
}

pub fn custom_text_caption(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if !trimmed
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("text:"))
    {
        return None;
    }
    let rest = &trimmed[5..];
    let label: String = rest.trim().chars().take(16).collect();
    (!label.is_empty()).then_some(label)
}

fn is_text_forced(raw: Option<&str>) -> bool {
    let Some(trimmed) = raw.map(str::trim) else {
        return false;
    };
    trimmed.eq_ignore_ascii_case("text")
        || trimmed.eq_ignore_ascii_case("none")
        || custom_text_caption(raw).is_some()
}

fn icon_for(action: &ActionOffer) -> Option<IconName> {
    if is_text_forced(action.icon.as_deref()) {
        None
    } else {
        resolve_icon_name(action.icon.as_deref())
    }
}

fn has_vector_icon(action: &ActionOffer) -> bool {
    valid_inline_svg(action.icon.as_deref()).is_some()
        || parse_iconify_id(action.icon.as_deref()).is_some()
        || icon_for(action).is_some()
}

fn action_caption(action: &ActionOffer) -> String {
    if let Some(cap) = custom_text_caption(action.icon.as_deref()) {
        return cap;
    }
    match action.icon.as_deref().map(str::trim) {
        Some("upper") => "AB".into(),
        Some("lower") => "ab".into(),
        _ => action.title.clone(),
    }
}

pub fn action_width_for(action: &ActionOffer, m: BarMetrics) -> f32 {
    if has_vector_icon(action) {
        m.icon_btn_w
    } else {
        let cap = action_caption(action);
        let text_w: f32 = cap
            .chars()
            .map(|c| {
                if (c as u32) > 127 {
                    13.5 * m.scale
                } else {
                    7.8 * m.scale
                }
            })
            .sum();
        (10.0 * m.scale + text_w)
            .round()
            .clamp(m.min_text_btn_w, 132.0 * m.scale)
    }
}

pub fn action_width(action: &ActionOffer) -> f32 {
    action_width_for(action, BarMetrics::default())
}

pub fn bar_width_for(items: &[ActionOffer], m: BarMetrics) -> f32 {
    items.iter().fold(6.0, |w, a| {
        w + action_width_for(a, m) + if a.separator { 5.0 } else { 0.0 }
    })
}

pub fn bar_width(items: &[ActionOffer]) -> f32 {
    bar_width_for(items, BarMetrics::default())
}

/// Returns `(offset_x, width)` of button `idx` inside the main pill.
pub fn button_x_range_for(items: &[ActionOffer], idx: usize, m: BarMetrics) -> (f32, f32) {
    let mut x = 3.0_f32; // 1px border + 2px px
    for (i, a) in items.iter().enumerate() {
        if a.separator {
            x += 5.0;
        }
        let w = action_width_for(a, m);
        if i == idx {
            return (x, w);
        }
        x += w;
    }
    (3.0, m.icon_btn_w)
}

pub fn button_x_range(items: &[ActionOffer], idx: usize) -> (f32, f32) {
    button_x_range_for(items, idx, BarMetrics::default())
}

fn menu_entry_caption(entry: &MenuEntry) -> String {
    if let Some(cap) = custom_text_caption(entry.icon.as_deref()) {
        return cap;
    }
    match entry.icon.as_deref().map(str::trim) {
        Some("upper") => "AB".into(),
        Some("lower") => "ab".into(),
        _ => entry.title.clone(),
    }
}

fn entry_has_vector_icon(raw: Option<&str>) -> bool {
    valid_inline_svg(raw).is_some()
        || parse_iconify_id(raw).is_some()
        || (!is_text_forced(raw) && resolve_icon_name(raw).is_some())
}

pub fn menu_entry_width_for(entry: &MenuEntry, m: BarMetrics) -> f32 {
    if entry_has_vector_icon(entry.icon.as_deref()) {
        m.icon_btn_w
    } else {
        let cap = menu_entry_caption(entry);
        let text_w: f32 = cap
            .chars()
            .map(|c| {
                if (c as u32) > 127 {
                    13.5 * m.scale
                } else {
                    7.8 * m.scale
                }
            })
            .sum();
        (10.0 * m.scale + text_w)
            .round()
            .clamp(m.min_text_btn_w, 132.0 * m.scale)
    }
}

pub fn menu_entry_width(entry: &MenuEntry) -> f32 {
    menu_entry_width_for(entry, BarMetrics::default())
}

pub fn menu_bar_width_for(items: &[MenuEntry], m: BarMetrics) -> f32 {
    items.iter().fold(6.0, |w, a| {
        w + menu_entry_width_for(a, m) + if a.separator { 5.0 } else { 0.0 }
    })
}

pub fn menu_bar_width(items: &[MenuEntry]) -> f32 {
    menu_bar_width_for(items, BarMetrics::default())
}

/// Returns `(offset_x, width)` of entry `idx` inside a horizontal dropdown pill.
pub fn menu_entry_x_range_for(items: &[MenuEntry], idx: usize, m: BarMetrics) -> (f32, f32) {
    let mut x = 3.0_f32; // 1px border + 2px px
    for (i, a) in items.iter().enumerate() {
        if a.separator {
            x += 5.0;
        }
        let w = menu_entry_width_for(a, m);
        if i == idx {
            return (x, w);
        }
        x += w;
    }
    (3.0, m.icon_btn_w)
}

pub fn menu_entry_x_range(items: &[MenuEntry], idx: usize) -> (f32, f32) {
    menu_entry_x_range_for(items, idx, BarMetrics::default())
}

pub fn dropdown_size_for(items: &[MenuEntry], m: BarMetrics) -> (f32, f32) {
    (menu_bar_width_for(items, m), m.bar_h)
}

pub fn dropdown_size(items: &[MenuEntry]) -> (f32, f32) {
    dropdown_size_for(items, BarMetrics::default())
}

#[derive(Debug, Clone, PartialEq)]
pub struct DropdownPanelRect {
    pub level: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub opens_upward: bool,
    pub bridge: (f32, f32, f32, f32),
    pub items: Vec<MenuEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverlayLayout {
    pub win_x: f32,
    pub win_y: f32,
    pub win_w: f32,
    pub win_h: f32,
    pub pill_x: f32,
    pub pill_y: f32,
    pub pill_w: f32,
    pub panels: Vec<DropdownPanelRect>,
}

fn level1_items(state: &ActionBarState, top_idx: usize) -> Vec<MenuEntry> {
    state
        .labels
        .get(top_idx)
        .map(|a| a.submenu.clone())
        .unwrap_or_default()
}

/// Computes exact screen coordinates for the stationary main pill and all open
/// PopClip-style horizontal dropdown pill bars stacked downward (auto-flipping
/// upward against `work_area`).
pub fn compute_overlay_layout_for(
    state: &ActionBarState,
    open_path: &[usize],
    bar_size: u8,
) -> OverlayLayout {
    compute_overlay_layout_scaled(state, open_path, bar_size, 1.0)
}

pub fn compute_overlay_layout_scaled(
    state: &ActionBarState,
    open_path: &[usize],
    bar_size: u8,
    ui_scale: f32,
) -> OverlayLayout {
    let m = BarMetrics::for_size_scaled(bar_size, ui_scale);
    let pill_w = bar_width_for(&state.labels, m);
    let pill_left = (state.x - f64::from(pill_w) / 2.0).round() as f32;
    let pill_top = state.y.round() as f32;
    let pill_right = pill_left + pill_w;
    let pill_bottom = pill_top + m.bar_h;

    let min_left = (state.x - f64::from(CONFIRM_PILL_MIN_WIDTH) / 2.0).round() as f32;
    let min_right = min_left + CONFIRM_PILL_MIN_WIDTH;

    let mut min_x = pill_left.min(min_left);
    let mut max_x = pill_right.max(min_right);
    let mut min_y = pill_top;
    let mut max_y = pill_bottom;

    let mut panels: Vec<DropdownPanelRect> = Vec::new();
    if let Some(&top_idx) = open_path.first() {
        let mut chain: Vec<(usize, Vec<MenuEntry>)> = Vec::new();
        let lvl0 = level1_items(state, top_idx);
        if !lvl0.is_empty() {
            chain.push((top_idx, lvl0));
            for &child_idx in open_path.iter().skip(1).take(3) {
                let Some(parent_entry) = chain.last().and_then(|(_, items)| items.get(child_idx))
                else {
                    break;
                };
                if parent_entry.children.is_empty() {
                    break;
                }
                chain.push((child_idx, parent_entry.children.clone()));
            }
        }

        if !chain.is_empty() {
            // Choose a single coherent vertical direction for the entire cascade so a deeper
            // level never flips back over its parent bar or the main toolbar.
            let total_stack_h = chain.len() as f32 * (DROP_GAP + m.bar_h);
            let stack_upward = match state.work_area {
                Some([_wl, wt, _wr, wb]) => {
                    let space_below = (wb - SCREEN_MARGIN) - pill_bottom;
                    let space_above = pill_top - (wt + SCREEN_MARGIN);
                    if space_below >= total_stack_h {
                        false
                    } else if space_above >= total_stack_h {
                        true
                    } else {
                        space_above > space_below
                    }
                }
                None => state.place == BarPlace::Above,
            };

            let (first_idx, first_items) = chain[0].clone();
            let (drop_w, drop_h) = dropdown_size_for(&first_items, m);
            let (btn_off_x, btn_w) = button_x_range_for(&state.labels, first_idx, m);
            // Left-align dropdown with the triggering button (offset 3px for 1px border + 2px padding);
            // only shift left when the right edge of the work area lacks space.
            let mut drop_x = (pill_left + btn_off_x - 3.0).round();
            if let Some([wl, _wt, wr, _wb]) = state.work_area {
                drop_x = drop_x.clamp(wl + SCREEN_MARGIN, (wr - SCREEN_MARGIN - drop_w).max(wl));
            }
            let mut drop_y = if stack_upward {
                (pill_top - DROP_GAP - drop_h).round()
            } else {
                (pill_bottom + DROP_GAP).round()
            };
            if let Some([_wl, wt, _wr, wb]) = state.work_area {
                drop_y = drop_y.clamp(wt + SCREEN_MARGIN, (wb - SCREEN_MARGIN - drop_h).max(wt));
            }
            let bx = drop_x.max(pill_left);
            let bw = ((drop_x + drop_w).min(pill_right) - bx).max(btn_w);
            let bridge = if stack_upward {
                (bx, drop_y + drop_h - 1.0, bw, DROP_GAP + 2.0)
            } else {
                (bx, pill_bottom - 1.0, bw, DROP_GAP + 2.0)
            };
            min_x = min_x.min(drop_x);
            max_x = max_x.max(drop_x + drop_w);
            min_y = min_y.min(drop_y);
            max_y = max_y.max(drop_y + drop_h);
            panels.push(DropdownPanelRect {
                level: 0,
                x: drop_x,
                y: drop_y,
                w: drop_w,
                h: drop_h,
                opens_upward: stack_upward,
                bridge,
                items: first_items,
            });

            // Deeper cascades (levels 1..=3): horizontal pill bars continuing monotonically.
            for (child_idx, child_items) in chain.into_iter().skip(1) {
                let Some(parent) = panels.last() else {
                    break;
                };
                let (cw, ch) = dropdown_size_for(&child_items, m);
                let (c_off_x, c_btn_w) = menu_entry_x_range_for(&parent.items, child_idx, m);
                // Left-align nested dropdown with its parent folder button (shift left only near right edge).
                let mut cx = (parent.x + c_off_x - 3.0).round();
                if let Some([wl, _wt, wr, _wb]) = state.work_area {
                    cx = cx.clamp(wl + SCREEN_MARGIN, (wr - SCREEN_MARGIN - cw).max(wl));
                }
                let mut cy = if stack_upward {
                    (parent.y - DROP_GAP - ch).round()
                } else {
                    (parent.y + parent.h + DROP_GAP).round()
                };
                if let Some([_wl, wt, _wr, wb]) = state.work_area {
                    cy = cy.clamp(wt + SCREEN_MARGIN, (wb - SCREEN_MARGIN - ch).max(wt));
                }
                let p_right = parent.x + parent.w;
                let cbx = cx.max(parent.x);
                let cbw = ((cx + cw).min(p_right) - cbx).max(c_btn_w);
                let bridge = if stack_upward {
                    (cbx, cy + ch - 1.0, cbw, DROP_GAP + 2.0)
                } else {
                    (cbx, parent.y + parent.h - 1.0, cbw, DROP_GAP + 2.0)
                };
                min_x = min_x.min(cx);
                max_x = max_x.max(cx + cw);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy + ch);
                panels.push(DropdownPanelRect {
                    level: panels.len(),
                    x: cx,
                    y: cy,
                    w: cw,
                    h: ch,
                    opens_upward: stack_upward,
                    bridge,
                    items: child_items,
                });
            }
        }
    }

    let win_x = (min_x - BAR_PAD_X).round();
    let win_y = (min_y - BAR_PAD_TOP).round();
    let win_w = (max_x - min_x + BAR_PAD_X * 2.0).ceil();
    let win_h = (max_y - min_y + BAR_PAD_TOP + BAR_PAD_BOTTOM).ceil();
    OverlayLayout {
        win_x,
        win_y,
        win_w,
        win_h,
        pill_x: pill_left - win_x,
        pill_y: pill_top - win_y,
        pill_w,
        panels,
    }
}

pub fn compute_overlay_layout(state: &ActionBarState, open_path: &[usize]) -> OverlayLayout {
    compute_overlay_layout_for(state, open_path, 1)
}

/// Minimum overlay window width (unscaled DIP) while the loading pill is visible.
pub const LOADING_PILL_MIN_WIN_W: f32 = 220.0;

/// Computes centered overlay bounds for the compact loading pill, guaranteeing enough
/// horizontal room for the spinner, truncated action label, and cancel button.
pub fn loading_pill_window_bounds(
    state: &ActionBarState,
    bar_size: u8,
    ui_scale: f32,
) -> (f32, f32, f32, f32) {
    let layout = compute_overlay_layout_scaled(state, &[], bar_size, ui_scale);
    let min_w = (LOADING_PILL_MIN_WIN_W * ui_scale).ceil();
    if layout.win_w >= min_w {
        return (layout.win_x, layout.win_y, layout.win_w, layout.win_h);
    }
    let mut win_x = (state.x - f64::from(min_w) * 0.5).round() as f32;
    if let Some([wl, _wt, wr, _wb]) = state.work_area {
        win_x = win_x.clamp(wl, (wr - min_w).max(wl));
    }
    (win_x, layout.win_y, min_w, layout.win_h)
}

fn find_in_entries(entries: &[MenuEntry], id: u32) -> Option<(String, Option<String>, bool)> {
    for e in entries {
        if e.id == id {
            return Some((e.title.clone(), e.icon.clone(), e.deferred_wait));
        }
        if let Some(found) = find_in_entries(&e.children, id) {
            return Some(found);
        }
    }
    None
}

/// Resolves `(title, icon, deferred_wait)` for any top-level button or nested/dynamic menu entry.
pub fn find_menu_action(state: &ActionBarState, id: u32) -> Option<(String, Option<String>, bool)> {
    if let Some(top) = state.labels.get(id as usize)
        && (!top.has_submenu || top.primary_action)
    {
        return Some((top.title.clone(), top.icon.clone(), top.deferred_wait));
    }
    for top in &state.labels {
        if let Some(found) = find_in_entries(&top.submenu, id) {
            return Some(found);
        }
    }
    None
}

/// Returns the maximum safe toolbar width inside `work_area` after screen margins.
pub fn work_area_max_bar_width(work_area: Option<[f32; 4]>) -> Option<f32> {
    work_area.map(|[wl, _, wr, _]| (wr - wl - 2.0 * SCREEN_MARGIN).max(160.0))
}

fn chunk_overflow_entries(
    entries: Vec<MenuEntry>,
    max_width: f32,
    metrics: BarMetrics,
    depth: usize,
    more_label: &str,
) -> Vec<MenuEntry> {
    if depth >= 2 || entries.len() <= 2 || menu_bar_width_for(&entries, metrics) <= max_width {
        return entries;
    }
    let more_w = metrics.icon_btn_w;
    let mut keep = entries.len() - 1;
    while keep > 1 && menu_bar_width_for(&entries[..keep], metrics) + more_w > max_width {
        keep -= 1;
    }
    let mut head = entries[..keep].to_vec();
    let mut tail = entries[keep..].to_vec();
    if let Some(first) = tail.first_mut() {
        first.separator = false;
    }
    let nested = chunk_overflow_entries(tail, max_width, metrics, depth + 1, more_label);
    head.push(MenuEntry {
        id: u32::MAX,
        title: more_label.to_owned(),
        icon: Some("more-horizontal".to_owned()),
        separator: false,
        deferred_wait: false,
        primary_action: false,
        children: nested,
    });
    head
}

/// Pure overflow folding helper accepting an explicit localized label for `...`.
pub fn collapse_overflow_actions_with_label(
    labels: &[ActionOffer],
    max_items: u32,
    max_width: Option<f32>,
    metrics: BarMetrics,
    more_label: &str,
) -> Vec<ActionOffer> {
    if labels.len() <= 1 {
        return labels.to_vec();
    }
    let exceeds_count = max_items > 0 && labels.len() > max_items as usize;
    let exceeds_width = max_width.is_some_and(|mw| bar_width_for(labels, metrics) > mw);
    if !exceeds_count && !exceeds_width {
        return labels.to_vec();
    }
    let mut keep = if max_items > 0 {
        (max_items as usize).saturating_sub(1).min(labels.len() - 1)
    } else {
        labels.len() - 1
    };
    if let Some(mw) = max_width {
        while keep > 1 && bar_width_for(&labels[..keep], metrics) + metrics.icon_btn_w > mw {
            keep -= 1;
        }
    }
    keep = keep.max(1);

    let overflow_entries: Vec<MenuEntry> = labels[keep..]
        .iter()
        .enumerate()
        .map(|(rel_idx, offer)| MenuEntry {
            id: (keep + rel_idx) as u32,
            title: offer.title.clone(),
            icon: offer.icon.clone(),
            separator: rel_idx > 0 && offer.separator,
            deferred_wait: offer.deferred_wait,
            primary_action: offer.primary_action,
            children: offer.submenu.clone(),
        })
        .collect();
    let submenu = if let Some(mw) = max_width {
        chunk_overflow_entries(overflow_entries, mw, metrics, 0, more_label)
    } else {
        overflow_entries
    };

    let mut out = labels[..keep].to_vec();
    out.push(ActionOffer {
        title: more_label.to_owned(),
        icon: Some("more-horizontal".to_owned()),
        separator: false,
        deferred_wait: false,
        has_submenu: true,
        primary_action: false,
        submenu,
    });
    out
}

/// Folds overflowing toolbar items into a trailing `...` horizontal submenu when
/// `max_items` or `max_width` is exceeded, preserving original action IDs.
pub fn collapse_overflow_actions(
    labels: &[ActionOffer],
    max_items: u32,
    max_width: Option<f32>,
    metrics: BarMetrics,
) -> Vec<ActionOffer> {
    collapse_overflow_actions_with_label(
        labels,
        max_items,
        max_width,
        metrics,
        crate::i18n::tr("更多", "More"),
    )
}

pub fn confirm_label_for(action: Option<&ActionOffer>) -> String {
    let en = english();
    let Some(action) = action else {
        return if en { "Done" } else { "已完成" }.into();
    };
    let icon = action.icon.as_deref().unwrap_or("").to_ascii_lowercase();
    let title_low = action.title.trim().to_ascii_lowercase();
    if icon == "copy" || title_low == "复制" || title_low == "copy" {
        return if en { "Copied" } else { "已复制" }.into();
    }
    if icon == "cut" || icon == "scissors" || title_low == "剪切" || title_low == "cut" {
        return if en { "Cut" } else { "已剪切" }.into();
    }
    if icon == "paste" || title_low == "粘贴" || title_low == "paste" {
        return if en { "Pasted" } else { "已粘贴" }.into();
    }
    if icon == "search" || title_low == "搜索" || title_low == "search" {
        return if en { "Searched" } else { "已搜索" }.into();
    }
    if icon == "link" || title_low == "打开链接" || title_low == "open link" {
        return if en { "Opened" } else { "已打开" }.into();
    }
    if icon == "mail" || title_low == "发邮件" || title_low == "send email" {
        return if en { "Composing" } else { "已撰写" }.into();
    }
    if icon == "upper" || title_low == "大写" || title_low == "uppercase" {
        return if en { "Uppercased" } else { "已转大写" }.into();
    }
    if icon == "lower" || title_low == "小写" || title_low == "lowercase" {
        return if en { "Lowercased" } else { "已转小写" }.into();
    }
    if icon == "translate"
        || icon == "st"
        || action.title.contains("翻译")
        || title_low.contains("translate")
    {
        return if en { "Translating" } else { "已发送翻译" }.into();
    }
    if en { "Done" } else { "已完成" }.into()
}

pub fn loading_label_for(action: Option<&ActionOffer>) -> String {
    let en = english();
    let Some(action) = action else {
        return if en { "Working…" } else { "处理中…" }.into();
    };
    let icon = action.icon.as_deref().unwrap_or("").to_ascii_lowercase();
    let title_low = action.title.trim().to_ascii_lowercase();
    if icon == "translate"
        || icon == "st"
        || action.title.contains("翻译")
        || title_low.contains("translate")
    {
        return if en { "Translating…" } else { "翻译中…" }.into();
    }
    if icon == "search" || action.title.contains("搜索") || title_low.contains("search") {
        return if en { "Searching…" } else { "搜索中…" }.into();
    }
    let trimmed = action.title.trim().trim_end_matches(['…', '.']).trim();
    if !trimmed.is_empty() && trimmed.chars().count() <= 10 {
        return if en {
            format!("{trimmed}…")
        } else {
            format!("{trimmed}中…")
        };
    }
    if en { "Working…" } else { "处理中…" }.into()
}

pub fn loading_pill(
    label: impl IntoReactive<SharedString>,
    on_cancel: impl Fn() + 'static,
    anim: Option<&Motion>,
) -> View {
    let cancel_tip: SharedString = if english() { "Cancel" } else { "取消" }.into();
    let mut v = view()
        .test_id("loading-pill")
        .h(px(35.0))
        .pl(px(12.0))
        .pr(px(8.0))
        .rounded_full()
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.97),
            rgb(0x242426).opacity(0.96),
        ))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.08),
            rgb(0xFFFFFF).opacity(0.14),
        ))
        .shadow_xl()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(7.0))
        .child(action_spinner())
        .child(
            text(label)
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(-0.13))
                .text_color(text_primary)
                .max_w(px(140.0))
                .truncate(),
        )
        .child(
            button()
                .test_id("loading-pill-cancel")
                .accessibility_label(cancel_tip.clone())
                .tooltip(button_tooltip_with_delay(cancel_tip, 350.0))
                .w(px(20.0))
                .h(px(20.0))
                .flex_shrink_0()
                .rounded_full()
                .items_center()
                .justify_center()
                .hover(|s| {
                    s.bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.08),
                        rgb(0xFFFFFF).opacity(0.14),
                    ))
                })
                .on_press(on_cancel)
                .child(icon(IconName::X, 10.0, 2.2, || theme().muted_foreground)),
        );
    if let Some(m) = anim {
        v = v.bind_motion(m);
    }
    v
}

pub fn confirmation_pill(label: impl IntoReactive<SharedString>, anim: Option<&Motion>) -> View {
    let mut v = view()
        .h(px(35.0))
        .px(px(12.0))
        .rounded_full()
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.97),
            rgb(0x242426).opacity(0.96),
        ))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.08),
            rgb(0xFFFFFF).opacity(0.14),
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
                .bg(AdaptiveColor::rgb(0x34C759, 0x30D158))
                .items_center()
                .justify_center()
                .child(icon(IconName::Check, 11.5, 3.0, rgb(0xFFFFFF))),
        )
        .child(
            text(label)
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(-0.13))
                .text_color(text_primary),
        );
    if let Some(m) = anim {
        v = v.bind_motion(m);
    }
    v
}

const RESULT_MAX_DISPLAY_CHARS: usize = 800;
const RESULT_MAX_DISPLAY_LINES: usize = 16;
const PREVIEW_MAX_DISPLAY_CHARS: usize = 2400;
const PREVIEW_MAX_DISPLAY_LINES: usize = 18;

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

const RESULT_BUBBLE_SAFETY_CHARS: usize = 32_000;

#[cfg(test)]
fn result_display_text(raw: &str) -> String {
    truncate_result_text(raw, RESULT_MAX_DISPLAY_CHARS, RESULT_MAX_DISPLAY_LINES)
}

fn result_full_text(raw: &str) -> String {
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
        && let Some(card) = &state.card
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
    let tip_pin: SharedString = if english() {
        "Always on top"
    } else {
        "置顶窗口"
    }
    .into();
    let tip_unpin: SharedString = if english() {
        "Unpin (keep window)"
    } else {
        "取消置顶"
    }
    .into();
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
pub fn result_bubble_with_card(
    state: ResultBubbleState,
    card_doc_sig: Option<Signal<mioclip_exec::card::ResultCardDoc>>,
    card_cbs: Option<crate::ui::card_view::CardCallbacks>,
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
    card_session: Option<crate::ui::card_view::CardSessionHandle>,
    card_cbs: Option<crate::ui::card_view::CardCallbacks>,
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
        card_session,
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
pub fn pinned_card_bubble(
    state: ResultBubbleState,
    feedback: Signal<Option<SharedString>>,
    always_on_top: Signal<bool>,
    on_toggle_top: impl Fn() + 'static,
    card_doc_sig: Signal<mioclip_exec::card::ResultCardDoc>,
    card_cbs: crate::ui::card_view::CardCallbacks,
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
pub fn pinned_card_session(
    state: ResultBubbleState,
    feedback: Signal<Option<SharedString>>,
    always_on_top: Signal<bool>,
    on_toggle_top: impl Fn() + 'static,
    card_session: crate::ui::card_view::CardSessionHandle,
    card_cbs: crate::ui::card_view::CardCallbacks,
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
        Some(card_session),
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
    card_doc_sig: Option<Signal<mioclip_exec::card::ResultCardDoc>>,
    card_session_opt: Option<crate::ui::card_view::CardSessionHandle>,
    card_cbs: Option<crate::ui::card_view::CardCallbacks>,
    on_copy: Rc<dyn Fn(ResultCopyPayload)>,
    on_paste: Rc<dyn Fn(String)>,
    on_pin: Option<Rc<dyn Fn(ResultBubbleState)>>,
    on_toggle_top: Option<Rc<dyn Fn()>>,
    on_close: Rc<dyn Fn()>,
    anim: Option<&Motion>,
) -> View {
    let (card_w, card_h) = result_bubble_size_for(&state, detached);
    let en = english();
    let copy_tip: SharedString = if en { "Copy" } else { "复制" }.into();
    let paste_tip: SharedString = if en {
        "Click to paste"
    } else {
        "点击直接粘贴"
    }
    .into();
    let pin_tip: SharedString = if en { "Pin" } else { "钉住" }.into();
    let pinned_lbl: SharedString = if en { "Pinned" } else { "已置顶" }.into();
    let detached_lbl: SharedString = if en { "Detached" } else { "独立窗口" }.into();
    let result_lbl: SharedString = if en { "Result" } else { "结果" }.into();
    let close_tip: SharedString = if en { "Close" } else { "关闭" }.into();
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
        let fail_lbl: SharedString = if en { "Failed" } else { "操作失败" }.into();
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
        && let Some(card_initial) = state.card.clone()
    {
        let session = card_session_opt.unwrap_or_else(|| {
            let doc_sig = card_doc_sig.unwrap_or_else(|| signal(card_initial.clone()));
            let s = crate::ui::card_view::CardSessionHandle::new(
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
            crate::ui::card_view::CardCallbacks {
                on_copy: Rc::new(move |t| on_cp(ResultCopyPayload::Text(t))),
                on_paste: Rc::new(move |t| on_ps(t)),
                on_pin: Rc::new(move || {
                    if let Some(tg) = &on_tg {
                        tg();
                    } else if let Some(cb) = &on_pn {
                        let mut snap = st_pn.clone();
                        snap.card = Some(sess_pn.top_doc_snapshot());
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
            crate::ui::card_view::render_card_session_fill(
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
            crate::ui::card_view::render_card_session(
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
        let back_tip: SharedString = if en { "Back" } else { "返回" }.into();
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
                    snap.card = Some(sess_for_pin.top_doc_snapshot());
                    cb(snap);
                })
            })
        };
        let show_settings_btn = state.window.allow_settings_button();
        let settings_tip: SharedString = if en { "Settings" } else { "设置" }.into();
        let card_icon_opt = card_initial.icon.clone();
        let top_controls = view()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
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
                                    crate::ui::card_view::render_icon_or_svg(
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
                                    crate::ui::card_view::render_icon_or_svg(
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
        let copy_img_tip: SharedString = if en { "Copy image" } else { "复制图片" }.into();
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
                .font_weight(FontWeight::MEDIUM)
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

pub fn action_spinner() -> CanvasView {
    let angle: AnimatedValue = animated_value(0.0);
    let alive = stored(true);
    let owner = Owner::current();

    if !reduce_motion() {
        owner.run(|| {
            spawn(async move {
                while alive.try_with(|v| *v).unwrap_or(false) {
                    angle.set(0.0);
                    if !angle
                        .timing(std::f32::consts::TAU, 750.0, Easing::Linear)
                        .await
                    {
                        break;
                    }
                }
            });
        });
    }
    cleanup(move || {
        let _ = alive.try_with(|v| *v = false);
    });

    canvas(move || {
        let head = color(theme().primary);
        let track = head.opacity(0.22);
        Painter::new()
            .line_width(2.0)
            .line_cap(LineCap::Round)
            .stroke_color(track)
            .begin_path()
            .arc(8.0, 8.0, 5.8, Radians(0.0), Radians(std::f32::consts::TAU))
            .stroke()
            .stroke_color(head)
            .translate(8.0, 8.0)
            .rotate(&angle)
            .begin_path()
            .arc(
                0.0,
                0.0,
                5.8,
                Radians(-std::f32::consts::FRAC_PI_2),
                Radians(-std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * 0.32),
            )
            .stroke()
    })
    .size(px(16.0))
}

pub type PendingActionState = (Signal<Option<usize>>, Signal<Option<usize>>);

#[allow(clippy::too_many_arguments)]
pub fn action_button(
    index: usize,
    action: ActionOffer,
    metrics: BarMetrics,
    pending_state: Option<PendingActionState>,
    tooltip_delay_ms: Option<f64>,
    is_open: impl Fn() -> bool + 'static,
    show_confirm: impl Fn() -> bool + 'static,
    on_hover_enter: Option<Rc<dyn Fn()>>,
    on_hover_leave: Option<Rc<dyn Fn()>>,
    on_context_menu: Option<Rc<dyn Fn()>>,
    on_press: impl Fn() + 'static,
) -> View {
    let press_motion = motion();
    let confirmed = signal(false);
    let pressing = stored(false);
    let confirm_token = stored(0_u64);
    let deferred_wait = action.deferred_wait;
    let has_submenu = action.has_submenu;
    let primary_action = action.primary_action;
    let is_pure_submenu = has_submenu && !primary_action;
    let w = action_width_for(&action, metrics);
    let has_sep = action.separator;
    let inline_svg = resolve_cached_svg(action.icon.as_deref());
    let pending_iconify = if inline_svg.is_none() {
        parse_iconify_id(action.icon.as_deref())
    } else {
        None
    };
    let resolved_icon = icon_for(&action);
    let is_vec = inline_svg.is_some() || pending_iconify.is_some() || resolved_icon.is_some();
    let cap = action_caption(&action);
    let title: SharedString = t_owned(&action.title);
    let check_size = (metrics.icon_size - 0.5).max(14.0);

    let pending_sig = pending_state.map(|(p, _)| p);
    let loading_sig = pending_state.map(|(_, l)| l);
    let is_any_pending = move || pending_sig.is_some_and(|s| s.try_get().flatten().is_some());
    let is_any_pending_untracked =
        move || pending_sig.is_some_and(|s| untracked(|| s.try_get()).flatten().is_some());
    let is_this_loading = move || loading_sig.is_some_and(|s| s.try_get().flatten() == Some(index));
    let is_other_loading = move || {
        loading_sig
            .and_then(|s| s.try_get().flatten())
            .is_some_and(|active| active != index)
    };

    let normal_inner = move || -> AnyElement {
        if is_vec {
            let svg_for_branch = inline_svg.clone();
            let pending_for_branch = pending_iconify.clone();
            when(
                move || confirmed.get(),
                move || {
                    icon(IconName::Check, check_size, 2.5, move || {
                        theme().primary_foreground
                    })
                },
            )
            .otherwise(move || {
                if let Some(svg_str) = &svg_for_branch {
                    svg_icon(svg_str.clone(), metrics.icon_size, move || {
                        theme().popover_foreground
                    })
                    .into_element()
                } else if let Some((prefix, name)) = pending_for_branch.clone() {
                    dynamic(move || {
                        let _ = icon_cache_revision();
                        if let Some(svg_str) = get_cached_svg(&prefix, &name) {
                            svg_icon(svg_str, metrics.icon_size, move || {
                                theme().popover_foreground
                            })
                            .into_element()
                        } else {
                            icon(
                                resolved_icon.unwrap_or(IconName::Code),
                                metrics.icon_size,
                                2.0,
                                move || theme().popover_foreground,
                            )
                            .into_element()
                        }
                    })
                    .into_element()
                } else if let Some(name) = resolved_icon {
                    icon(name, metrics.icon_size, 2.0, move || {
                        theme().popover_foreground
                    })
                    .into_element()
                } else {
                    view().into_element()
                }
            })
            .into_element()
        } else {
            text(cap.clone())
                .text_size(px(metrics.font_size))
                .number_of_lines(1)
                .style_with(move |s| {
                    if confirmed.get() {
                        s.font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || theme().primary_foreground)
                    } else {
                        s.text_color(move || theme().popover_foreground)
                    }
                })
                .into_element()
        }
    };
    let inner = when(is_this_loading, action_spinner)
        .otherwise(normal_inner)
        .into_element();

    let mut btn = button()
        .accessibility_label(title.clone())
        .selected(move || confirmed.get())
        .w(px(w))
        .h(px(metrics.btn_h))
        .items_center()
        .justify_center()
        .rounded(px(metrics.btn_radius))
        .focus_visible(|s| s.border_1().border_color(move || theme().primary))
        .hover(move |s| {
            s.bg(move || {
                if confirmed.get() {
                    theme().primary
                } else if is_any_pending() {
                    if is_this_loading() {
                        theme().primary.opacity(0.12)
                    } else {
                        AdaptiveColor::from(rgb(0x000000).opacity(0.0))
                    }
                } else {
                    AdaptiveColor::new(rgb(0x000000).opacity(0.07), rgb(0xFFFFFF).opacity(0.12))
                }
            })
        })
        .active(move |s| {
            if is_pure_submenu {
                s
            } else {
                s.bg(move || {
                    if confirmed.get() {
                        theme().primary
                    } else if is_any_pending() {
                        if is_this_loading() {
                            theme().primary.opacity(0.12)
                        } else {
                            AdaptiveColor::from(rgb(0x000000).opacity(0.0))
                        }
                    } else {
                        AdaptiveColor::new(rgb(0x000000).opacity(0.13), rgb(0xFFFFFF).opacity(0.18))
                    }
                })
            }
        })
        .style_when(move || confirmed.get(), |s| s.bg(move || theme().primary))
        .style_when(is_open, |s| {
            s.bg(AdaptiveColor::new(
                rgb(0x000000).opacity(0.09),
                rgb(0xFFFFFF).opacity(0.15),
            ))
        })
        .style_when(is_this_loading, |s| {
            s.bg(move || theme().primary.opacity(0.12))
        })
        .style_when(is_other_loading, |s| s.opacity(0.45))
        .on_press_down(move || {
            if is_pure_submenu || is_any_pending_untracked() {
                return;
            }
            pressing.with(|p| *p = true);
            if !reduce_motion() {
                let spec = MotionSpec::new(KeyframeTiming::new(50.0).easing(Easing::EaseOut))
                    .values(MotionChannel::ScaleX, [1.0, 0.88])
                    .values(MotionChannel::ScaleY, [1.0, 0.88]);
                let _ = press_motion.play(spec);
            }
        })
        .on_press_up(move || {
            if is_pure_submenu {
                return;
            }
            let was = pressing.with(|p| std::mem::replace(p, false));
            if !was || reduce_motion() {
                return;
            }
            let spec = MotionSpec::new(KeyframeTiming::new(100.0).easing(Easing::EaseOut))
                .values(MotionChannel::ScaleX, [0.88, 1.0])
                .values(MotionChannel::ScaleY, [0.88, 1.0]);
            let _ = press_motion.play(spec);
        })
        .on_press(move || {
            pressing.with(|p| *p = false);
            if is_pure_submenu {
                return;
            }
            let is_loading_now =
                loading_sig.is_some_and(|s| untracked(|| s.try_get()).flatten() == Some(index));
            if is_loading_now {
                on_press();
                return;
            }
            if is_any_pending_untracked() {
                return;
            }
            if show_confirm() && !deferred_wait {
                confirmed.set(true);
                let tok = confirm_token.with(|t| {
                    *t += 1;
                    *t
                });
                spawn(async move {
                    timer(Duration::from_millis(240)).await;
                    if confirm_token.try_with(|t| *t == tok).unwrap_or(false) {
                        let _ = confirmed.try_set(false);
                    }
                });
                if !reduce_motion() {
                    let spec = MotionSpec::new(KeyframeTiming::new(140.0).easing(Easing::EaseOut))
                        .values(MotionChannel::ScaleX, [0.88, 1.05, 1.0])
                        .values(MotionChannel::ScaleY, [0.88, 1.05, 1.0]);
                    let _ = press_motion.play(spec);
                }
            }
            on_press();
        })
        .child(
            view()
                .flex_1()
                .items_center()
                .justify_center()
                .bind_motion(&press_motion)
                .child(inner),
        )
        .child(has_submenu.then(|| {
            view()
                .absolute()
                .right(px(3.0))
                .bottom(px(3.0))
                .w(px(3.5))
                .h(px(3.5))
                .rounded_full()
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.42),
                    rgb(0xFFFFFF).opacity(0.48),
                ))
        }));

    if (!has_submenu || primary_action)
        && let Some(delay_ms) = tooltip_delay_ms
    {
        btn = btn.tooltip(button_tooltip_with_delay(title, delay_ms));
    }
    if let Some(cb) = on_context_menu {
        btn = btn.on_context_menu(move |_: &ContextMenuEvent| cb());
    }
    if let Some(cb) = on_hover_enter {
        btn = btn.on_mouse_enter(move |_: &MouseEvent| cb());
    }
    if let Some(cb) = on_hover_leave {
        btn = btn.on_mouse_leave(move |_: &MouseEvent| cb());
    }

    view()
        .flex_row()
        .items_center()
        .child(has_sep.then(|| {
            view()
                .h(px(metrics.sep_h))
                .w(px(1.0))
                .mx(px(2.0))
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.09),
                    rgb(0xFFFFFF).opacity(0.12),
                ))
        }))
        .child(btn)
}

pub fn action_toolbar(
    actions: Vec<ActionOffer>,
    preview: bool,
    click_feedback: impl Fn() -> u8 + 'static,
    test_id: Option<&'static str>,
    outer_motion: Option<Motion>,
    pending_state: Option<PendingActionState>,
    on_action: impl Fn(usize) + 'static,
) -> View {
    let click_feedback: Rc<dyn Fn() -> u8> = Rc::new(click_feedback);
    let on_action: Rc<dyn Fn(usize)> = Rc::new(on_action);
    let preview_confirm = signal(None::<SharedString>);
    let preview_motion = motion();
    let preview_token = stored(0_u64);
    let preview_owner = Owner::current();
    cleanup(move || preview_motion.stop());

    let actions_rc = Rc::new(actions);

    let build_pill = Rc::new(move |wrapping: bool, m_opt: Option<Motion>| {
        let default_m = BarMetrics::default();
        let mut pill = view()
            .flex_row()
            .items_center()
            .justify_center()
            .rounded(px(default_m.pill_radius))
            .bg(AdaptiveColor::new(
                rgb(0xFFFFFF).opacity(0.96),
                rgb(0x242426).opacity(0.95),
            ))
            .border_1()
            .border_color(AdaptiveColor::new(
                rgb(0x000000).opacity(0.08),
                rgb(0xFFFFFF).opacity(0.13),
            ))
            .px(px(2.0))
            .py(px(2.0))
            .shadow_xl();

        if wrapping {
            pill = pill.flex_wrap();
        } else {
            pill = pill.h(px(default_m.bar_h));
        }
        if let Some(tid) = test_id {
            pill = pill.test_id(tid);
        }
        if let Some(m) = m_opt {
            pill = pill.bind_motion(&m);
        }

        for (index, act) in actions_rc.iter().enumerate() {
            let cf = click_feedback.clone();
            let cf_click = click_feedback.clone();
            let cb = on_action.clone();
            let acts_copy = actions_rc.clone();
            pill = pill.child(action_button(
                index,
                act.clone(),
                default_m,
                pending_state,
                Some(550.0),
                || false,
                move || cf() != 0,
                None,
                None,
                None,
                move || {
                    if preview && cf_click() == 1 {
                        let lbl: SharedString = confirm_label_for(acts_copy.get(index)).into();
                        preview_confirm.set(Some(lbl));
                        if !reduce_motion() {
                            preview_motion.value(MotionChannel::Opacity).set(0.75);
                            preview_motion.value(MotionChannel::ScaleX).set(0.92);
                            preview_motion.value(MotionChannel::ScaleY).set(0.92);
                            let spec =
                                MotionSpec::new(KeyframeTiming::new(140.0).easing(Easing::EaseOut))
                                    .track(
                                        MotionChannel::Opacity,
                                        [
                                            Keyframe::at(0.0, 0.75),
                                            Keyframe::at(0.65, 1.0),
                                            Keyframe::at(1.0, 1.0),
                                        ],
                                    )
                                    .track(
                                        MotionChannel::ScaleX,
                                        [
                                            Keyframe::at(0.0, 0.92),
                                            Keyframe::at(0.65, 1.03),
                                            Keyframe::at(1.0, 1.0),
                                        ],
                                    )
                                    .track(
                                        MotionChannel::ScaleY,
                                        [
                                            Keyframe::at(0.0, 0.92),
                                            Keyframe::at(0.65, 1.03),
                                            Keyframe::at(1.0, 1.0),
                                        ],
                                    );
                            let _ = preview_motion.play(spec);
                        }
                        let tok = preview_token.with(|t| {
                            *t += 1;
                            *t
                        });
                        preview_owner.run(|| {
                            spawn(async move {
                                timer(Duration::from_millis(650)).await;
                                if preview_token.try_with(|t| *t == tok).unwrap_or(false) {
                                    let _ = preview_confirm.try_set(None);
                                }
                            });
                        });
                    }
                    cb(index);
                },
            ));
        }
        pill
    });

    if preview {
        let build_pill_fallback = build_pill.clone();
        view()
            .min_h(px(BAR_HEIGHT))
            .items_center()
            .justify_center()
            .child(
                when(
                    move || preview_confirm.get().is_some(),
                    move || {
                        confirmation_pill(
                            move || preview_confirm.get().unwrap_or_default(),
                            Some(&preview_motion),
                        )
                    },
                )
                .otherwise(move || build_pill_fallback(true, outer_motion)),
            )
    } else {
        build_pill(false, outer_motion)
    }
}

/// Interactive Overview toolbar preview supporting cascading horizontal folders/submenus,
/// right-click primary+submenu actions, and confirmation pill feedback.
pub fn action_toolbar_preview(
    actions: Vec<ActionOffer>,
    click_feedback: impl Fn() -> u8 + 'static,
    tooltip_speed: impl Fn() -> u8 + 'static,
    bar_size: impl Fn() -> u8 + 'static,
    on_press: impl Fn(usize) + 'static,
) -> View {
    let click_feedback: Rc<dyn Fn() -> u8> = Rc::new(click_feedback);
    let tip_delay_ms = mioclip_runtime::settings::TooltipSpeed::from_u8(tooltip_speed())
        .unwrap_or_default()
        .delay_ms();
    let cur_bar_size = bar_size();
    let metrics = BarMetrics::for_size(cur_bar_size);
    let on_press: Rc<dyn Fn(usize)> = Rc::new(on_press);
    let open_path = signal(Vec::<usize>::new());
    let prev_open_path = stored(Vec::<usize>::new());
    let hover_open_token = stored(0_u64);
    let preview_confirm = signal(None::<SharedString>);
    let preview_token = stored(0_u64);
    let preview_motion = motion();
    let preview_owner = Owner::current();

    let state = ActionBarState {
        x: 0.0,
        y: 0.0,
        rev: 1,
        place: BarPlace::Below,
        labels: actions.clone(),
        work_area: None,
    };

    let trigger_confirm = {
        let cf = click_feedback.clone();
        let on_p = on_press.clone();
        let acts_copy = actions.clone();
        Rc::new(move |label_title: String, idx: usize| {
            if cf() == 1 {
                let lbl: SharedString = if !label_title.is_empty() {
                    confirm_label_for(Some(&ActionOffer {
                        title: label_title,
                        icon: None,
                        separator: false,
                        deferred_wait: false,
                        has_submenu: false,
                        primary_action: false,
                        submenu: Vec::new(),
                    }))
                    .into()
                } else {
                    confirm_label_for(acts_copy.get(idx)).into()
                };
                let _ = preview_confirm.try_set(Some(lbl));
                if !reduce_motion() {
                    preview_motion.value(MotionChannel::Opacity).set(0.75);
                    preview_motion.value(MotionChannel::ScaleX).set(0.92);
                    preview_motion.value(MotionChannel::ScaleY).set(0.92);
                    let spec = MotionSpec::new(KeyframeTiming::new(140.0).easing(Easing::EaseOut))
                        .track(
                            MotionChannel::Opacity,
                            [
                                Keyframe::at(0.0, 0.75),
                                Keyframe::at(0.65, 1.0),
                                Keyframe::at(1.0, 1.0),
                            ],
                        )
                        .track(
                            MotionChannel::ScaleX,
                            [
                                Keyframe::at(0.0, 0.92),
                                Keyframe::at(0.65, 1.03),
                                Keyframe::at(1.0, 1.0),
                            ],
                        )
                        .track(
                            MotionChannel::ScaleY,
                            [
                                Keyframe::at(0.0, 0.92),
                                Keyframe::at(0.65, 1.03),
                                Keyframe::at(1.0, 1.0),
                            ],
                        );
                    let _ = preview_motion.play(spec);
                }
                if let Some(tok) = preview_token.try_with(|t| {
                    *t += 1;
                    *t
                }) {
                    preview_owner.run(|| {
                        spawn(async move {
                            timer(Duration::from_millis(650)).await;
                            if preview_token.try_with(|t| *t == tok).unwrap_or(false) {
                                let _ = preview_confirm.try_set(None);
                            }
                        });
                    });
                }
            }
            on_p(idx);
        })
    };

    let mut pill = view()
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(metrics.bar_h))
        .rounded(px(metrics.pill_radius))
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.96),
            rgb(0x242426).opacity(0.95),
        ))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.08),
            rgb(0xFFFFFF).opacity(0.13),
        ))
        .px(px(2.0))
        .py(px(2.0))
        .shadow_xl()
        .on_mouse_leave(move |_: &MouseEvent| {
            let _ = hover_open_token.try_with(|t| *t += 1);
        });

    for (index, act) in actions.iter().enumerate() {
        let cf_b = click_feedback.clone();
        let trig_b = trigger_confirm.clone();
        let has_sub = act.has_submenu;
        let is_primary_sub = act.primary_action && act.has_submenu;
        let title_clone = act.title.clone();
        let enter_cb: Rc<dyn Fn()> = Rc::new(move || {
            if has_sub && !is_primary_sub {
                let existing = untracked(|| open_path.try_get()).unwrap_or_default();
                if !existing.is_empty() {
                    let _ = hover_open_token.try_with(|t| *t += 1);
                    if existing.first().copied() != Some(index) {
                        let _ = open_path.try_set(vec![index]);
                    }
                    return;
                }
                if let Some(tok) = hover_open_token.try_with(|t| {
                    *t += 1;
                    *t
                }) {
                    preview_owner.run(|| {
                        spawn(async move {
                            timer(Duration::from_millis(60)).await;
                            if hover_open_token.try_with(|t| *t == tok).unwrap_or(false) {
                                let _ = open_path.try_set(vec![index]);
                            }
                        });
                    });
                }
            } else {
                let _ = hover_open_token.try_with(|t| *t += 1);
                if !untracked(|| open_path.try_get())
                    .unwrap_or_default()
                    .is_empty()
                {
                    let _ = open_path.try_set(Vec::new());
                }
            }
        });
        let ctx_menu_cb: Option<Rc<dyn Fn()>> = has_sub.then(|| {
            Rc::new(move || {
                let _ = hover_open_token.try_with(|t| *t += 1);
                let existing = untracked(|| open_path.try_get()).unwrap_or_default();
                if existing != vec![index] {
                    let _ = open_path.try_set(vec![index]);
                }
            }) as Rc<dyn Fn()>
        });
        let is_open = move || open_path.try_get().and_then(|p| p.first().copied()) == Some(index);
        pill = pill.child(action_button(
            index,
            act.clone(),
            metrics,
            None,
            tip_delay_ms,
            is_open,
            move || cf_b() != 0,
            Some(enter_cb),
            None,
            ctx_menu_cb,
            move || {
                if !has_sub || is_primary_sub {
                    let _ = open_path.try_set(Vec::new());
                    trig_b(title_clone.clone(), index);
                }
            },
        ));
    }

    let state_for_pos = state.clone();
    let state_for_drop = state.clone();
    let state_for_size = state;
    let on_menu_action: Rc<dyn Fn(u32)> = {
        let trig = trigger_confirm;
        let st = state_for_drop.clone();
        Rc::new(move |action_id: u32| {
            let lbl = find_menu_action(&st, action_id)
                .map(|(t, _, _)| t)
                .unwrap_or_default();
            trig(lbl, 0);
        })
    };

    let stage = view()
        .relative()
        .style_with(move |s| {
            let p = open_path.get();
            let lo = compute_overlay_layout_for(&state_for_size, &p, cur_bar_size);
            let w = (lo.win_w - BAR_PAD_X * 2.0).max(metrics.bar_h);
            let h = (lo.win_h - BAR_PAD_TOP - BAR_PAD_BOTTOM).max(metrics.bar_h);
            s.w(px(w)).h(px(h))
        })
        .child(
            view()
                .absolute()
                .style_with(move |s| {
                    let p = open_path.get();
                    let lo = compute_overlay_layout_for(&state_for_pos, &p, cur_bar_size);
                    s.left(px(lo.pill_x - BAR_PAD_X))
                        .top(px(lo.pill_y - BAR_PAD_TOP))
                })
                .child(pill),
        )
        .child(dynamic(move || {
            let cur_path = open_path.get();
            let prev_path = prev_open_path
                .try_with(|p| {
                    let old = p.clone();
                    *p = cur_path.clone();
                    old
                })
                .unwrap_or_default();
            let unchanged_prefix = prev_path
                .iter()
                .zip(cur_path.iter())
                .take_while(|(a, b)| a == b)
                .count();
            let layout = compute_overlay_layout_for(&state_for_drop, &cur_path, cur_bar_size);
            let mut layer = view()
                .absolute()
                .inset(px(0.0))
                .pointer_events(PointerEvents::BoxNone);
            for panel in layout.panels {
                let (bx, by, bw, bh) = panel.bridge;
                let px_rel = panel.x - layout.win_x - BAR_PAD_X;
                let py_rel = panel.y - layout.win_y - BAR_PAD_TOP;
                let should_animate = panel.level >= unchanged_prefix;
                layer = layer
                    .child(
                        view()
                            .absolute()
                            .left(px(bx - layout.win_x - BAR_PAD_X))
                            .top(px(by - layout.win_y - BAR_PAD_TOP))
                            .w(px(bw))
                            .h(px(bh))
                            .bg(rgb(0x000000).opacity(0.001)),
                    )
                    .child(view().absolute().left(px(px_rel)).top(px(py_rel)).child(
                        dropdown_menu_panel(
                            panel,
                            metrics,
                            open_path,
                            tip_delay_ms,
                            on_menu_action.clone(),
                            should_animate,
                        ),
                    ));
            }
            layer.into_element()
        }));

    view()
        .min_h(px(metrics.bar_h))
        .items_center()
        .justify_center()
        .child(
            when(
                move || preview_confirm.get().is_some(),
                move || {
                    confirmation_pill(
                        move || preview_confirm.get().unwrap_or_default(),
                        Some(&preview_motion),
                    )
                },
            )
            .otherwise(move || stage.clone()),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExitVariant {
    Confirm,
    Dismiss,
}

pub struct ExitRequest {
    pub delay_ms: Option<u64>,
    pub variant: ExitVariant,
    pub place: BarPlace,
    pub confirm_text: Option<String>,
    pub on_done: Box<dyn FnOnce() + 'static>,
}

struct ControllerHandlers {
    id: u64,
    enter: Rc<dyn Fn(BarPlace)>,
    exit: Rc<dyn Fn(ExitRequest)>,
    cancel: Rc<dyn Fn()>,
    begin_pending: Rc<dyn Fn(usize, String)>,
    clear_pending: Rc<dyn Fn()>,
}

#[derive(Clone)]
pub struct SelectionBarController {
    bound: Rc<RefCell<Option<ControllerHandlers>>>,
}

impl Default for SelectionBarController {
    fn default() -> Self {
        Self {
            bound: Rc::new(RefCell::new(None)),
        }
    }
}

impl SelectionBarController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn play_enter(&self, place: BarPlace) {
        let enter = self.bound.borrow().as_ref().map(|h| Rc::clone(&h.enter));
        if let Some(enter) = enter {
            enter(place);
        }
    }

    pub fn play_exit(&self, req: ExitRequest) {
        let exit = self.bound.borrow().as_ref().map(|h| Rc::clone(&h.exit));
        if let Some(exit) = exit {
            exit(req);
        } else {
            (req.on_done)();
        }
    }

    pub fn cancel_exit(&self) {
        let cancel = self.bound.borrow().as_ref().map(|h| Rc::clone(&h.cancel));
        if let Some(cancel) = cancel {
            cancel();
        }
    }

    pub fn begin_pending(&self, index: usize, label: String) {
        let begin = self
            .bound
            .borrow()
            .as_ref()
            .map(|h| Rc::clone(&h.begin_pending));
        if let Some(begin) = begin {
            begin(index, label);
        }
    }

    pub fn clear_pending(&self) {
        let clear = self
            .bound
            .borrow()
            .as_ref()
            .map(|h| Rc::clone(&h.clear_pending));
        if let Some(clear) = clear {
            clear();
        }
    }
}

fn dropdown_menu_panel(
    panel: DropdownPanelRect,
    metrics: BarMetrics,
    open_path: Signal<Vec<usize>>,
    tooltip_delay_ms: Option<f64>,
    on_action: Rc<dyn Fn(u32)>,
    animate: bool,
) -> View {
    let level = panel.level;
    let panel_motion = motion();
    if animate && !reduce_motion() {
        let from_y = if panel.opens_upward { 4.0 } else { -4.0 };
        panel_motion.value(MotionChannel::Opacity).set(0.0);
        panel_motion.value(MotionChannel::TranslateY).set(from_y);
        let spec = MotionSpec::new(KeyframeTiming::new(95.0).easing(Easing::EaseOut))
            .values(MotionChannel::Opacity, [0.0, 1.0])
            .values(MotionChannel::TranslateY, [from_y, 0.0]);
        let _ = panel_motion.play(spec);
    } else {
        panel_motion.reset();
    }

    let mut pill = view()
        .test_id(&format!("dropdown-panel-{level}"))
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(metrics.bar_h))
        .px(px(2.0))
        .py(px(2.0))
        .rounded(px(metrics.pill_radius))
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.97),
            rgb(0x242426).opacity(0.96),
        ))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.09),
            rgb(0xFFFFFF).opacity(0.14),
        ))
        .shadow_xl()
        .bind_motion(&panel_motion);

    for (item_idx, entry) in panel.items.iter().enumerate() {
        let has_children = !entry.children.is_empty();
        let is_primary = entry.primary_action && has_children;
        let is_pure_submenu = has_children && !is_primary;
        let entry_id = entry.id;
        let w = menu_entry_width_for(entry, metrics);
        let title: SharedString = t_owned(&entry.title);
        let inline_svg = resolve_cached_svg(entry.icon.as_deref());
        let pending_iconify = if inline_svg.is_none() {
            parse_iconify_id(entry.icon.as_deref())
        } else {
            None
        };
        let resolved_ic = if is_text_forced(entry.icon.as_deref()) {
            None
        } else {
            resolve_icon_name(entry.icon.as_deref())
        };
        let cap = menu_entry_caption(entry);
        let is_item_active =
            move || open_path.try_get().and_then(|p| p.get(level + 1).copied()) == Some(item_idx);
        let on_act_item = on_action.clone();
        let inner: AnyElement = if let Some(svg_str) = inline_svg {
            svg_icon(svg_str, metrics.icon_size, move || {
                theme().popover_foreground
            })
            .into_element()
        } else if let Some((prefix, name)) = pending_iconify {
            dynamic(move || {
                let _ = icon_cache_revision();
                if let Some(svg_str) = get_cached_svg(&prefix, &name) {
                    svg_icon(svg_str, metrics.icon_size, move || {
                        theme().popover_foreground
                    })
                    .into_element()
                } else {
                    icon(
                        resolved_ic.unwrap_or(IconName::Code),
                        metrics.icon_size,
                        2.0,
                        move || theme().popover_foreground,
                    )
                    .into_element()
                }
            })
            .into_element()
        } else if let Some(name) = resolved_ic {
            icon(name, metrics.icon_size, 2.0, move || {
                theme().popover_foreground
            })
            .into_element()
        } else {
            text(cap)
                .text_size(px(metrics.font_size))
                .number_of_lines(1)
                .text_color(move || theme().popover_foreground)
                .into_element()
        };

        let mut item_btn = button()
            .test_id(&format!("menu-item-{entry_id}"))
            .accessibility_label(title.clone())
            .w(px(w))
            .h(px(metrics.btn_h))
            .items_center()
            .justify_center()
            .rounded(px(metrics.btn_radius))
            .hover(|s| {
                s.bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.07),
                    rgb(0xFFFFFF).opacity(0.12),
                ))
            })
            .active(move |s| {
                if is_pure_submenu {
                    s
                } else {
                    s.bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.13),
                        rgb(0xFFFFFF).opacity(0.18),
                    ))
                }
            })
            .style_when(is_item_active, |s| {
                s.bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.09),
                    rgb(0xFFFFFF).opacity(0.15),
                ))
            })
            .on_mouse_enter(move |_: &MouseEvent| {
                let prev = untracked(|| open_path.try_get()).unwrap_or_default();
                let mut path = prev.clone();
                if path.len() > level + 1 {
                    path.truncate(level + 1);
                }
                if has_children && path.len() == level + 1 {
                    path.push(item_idx);
                }
                if path != prev {
                    let _ = open_path.try_set(path);
                }
            })
            .on_press(move || {
                if is_pure_submenu {
                    return;
                }
                let _ = open_path.try_set(Vec::new());
                on_act_item(entry_id);
            })
            .on_context_menu(move |_: &ContextMenuEvent| {
                if has_children {
                    let prev = untracked(|| open_path.try_get()).unwrap_or_default();
                    let mut path = prev.clone();
                    if path.len() > level + 1 {
                        path.truncate(level + 1);
                    }
                    if path.len() == level + 1 {
                        path.push(item_idx);
                    }
                    if path != prev {
                        let _ = open_path.try_set(path);
                    }
                }
            })
            .child(view().flex_1().items_center().justify_center().child(inner))
            .child(has_children.then(|| {
                view()
                    .absolute()
                    .right(px(3.0))
                    .bottom(px(3.0))
                    .w(px(3.5))
                    .h(px(3.5))
                    .rounded_full()
                    .bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.42),
                        rgb(0xFFFFFF).opacity(0.48),
                    ))
            }));
        if (!has_children || is_primary)
            && let Some(delay_ms) = tooltip_delay_ms
        {
            item_btn = item_btn.tooltip(button_tooltip_with_delay(title, delay_ms));
        }

        pill = pill.child(
            view()
                .flex_row()
                .items_center()
                .child(entry.separator.then(|| {
                    view()
                        .h(px(metrics.sep_h))
                        .w(px(1.0))
                        .mx(px(2.0))
                        .bg(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.09),
                            rgb(0xFFFFFF).opacity(0.12),
                        ))
                }))
                .child(item_btn),
        );
    }

    pill
}

#[allow(clippy::too_many_arguments)]
pub fn selection_bar_overlay(
    actions: Signal<ActionBarState>,
    result: Signal<Option<ResultBubbleState>>,
    open_path: Signal<Vec<usize>>,
    loading_pill_active: Signal<bool>,
    controller: SelectionBarController,
    click_feedback: impl Fn() -> u8 + 'static,
    tooltip_speed: impl Fn() -> u8 + 'static,
    bar_size: impl Fn() -> u8 + 'static,
    ui_scale: impl Fn() -> f32 + 'static,
    on_action: impl Fn(u32) + 'static,
    on_cancel: impl Fn() + 'static,
    on_copy_result: impl Fn(ResultCopyPayload) + 'static,
    on_paste_result: impl Fn(String) + 'static,
    on_pin_result: impl Fn(ResultBubbleState) + 'static,
    on_close_result: impl Fn() + 'static,
) -> View {
    selection_bar_overlay_with_card(
        actions,
        result,
        None,
        None,
        open_path,
        loading_pill_active,
        controller,
        click_feedback,
        tooltip_speed,
        bar_size,
        ui_scale,
        on_action,
        on_cancel,
        on_copy_result,
        on_paste_result,
        on_pin_result,
        on_close_result,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn selection_bar_overlay_with_session(
    actions: Signal<ActionBarState>,
    result: Signal<Option<ResultBubbleState>>,
    card_session: Option<crate::ui::card_view::CardSessionHandle>,
    card_cbs: Option<crate::ui::card_view::CardCallbacks>,
    open_path: Signal<Vec<usize>>,
    loading_pill_active: Signal<bool>,
    controller: SelectionBarController,
    click_feedback: impl Fn() -> u8 + 'static,
    tooltip_speed: impl Fn() -> u8 + 'static,
    bar_size: impl Fn() -> u8 + 'static,
    ui_scale: impl Fn() -> f32 + 'static,
    on_action: impl Fn(u32) + 'static,
    on_cancel: impl Fn() + 'static,
    on_copy_result: impl Fn(ResultCopyPayload) + 'static,
    on_paste_result: impl Fn(String) + 'static,
    on_pin_result: impl Fn(ResultBubbleState) + 'static,
    on_close_result: impl Fn() + 'static,
) -> View {
    selection_bar_overlay_inner(
        actions,
        result,
        None,
        card_session,
        card_cbs,
        open_path,
        loading_pill_active,
        controller,
        click_feedback,
        tooltip_speed,
        bar_size,
        ui_scale,
        on_action,
        on_cancel,
        on_copy_result,
        on_paste_result,
        on_pin_result,
        on_close_result,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn selection_bar_overlay_with_card(
    actions: Signal<ActionBarState>,
    result: Signal<Option<ResultBubbleState>>,
    card_doc_sig: Option<Signal<mioclip_exec::card::ResultCardDoc>>,
    card_cbs: Option<crate::ui::card_view::CardCallbacks>,
    open_path: Signal<Vec<usize>>,
    loading_pill_active: Signal<bool>,
    controller: SelectionBarController,
    click_feedback: impl Fn() -> u8 + 'static,
    tooltip_speed: impl Fn() -> u8 + 'static,
    bar_size: impl Fn() -> u8 + 'static,
    ui_scale: impl Fn() -> f32 + 'static,
    on_action: impl Fn(u32) + 'static,
    on_cancel: impl Fn() + 'static,
    on_copy_result: impl Fn(ResultCopyPayload) + 'static,
    on_paste_result: impl Fn(String) + 'static,
    on_pin_result: impl Fn(ResultBubbleState) + 'static,
    on_close_result: impl Fn() + 'static,
) -> View {
    selection_bar_overlay_inner(
        actions,
        result,
        card_doc_sig,
        None,
        card_cbs,
        open_path,
        loading_pill_active,
        controller,
        click_feedback,
        tooltip_speed,
        bar_size,
        ui_scale,
        on_action,
        on_cancel,
        on_copy_result,
        on_paste_result,
        on_pin_result,
        on_close_result,
    )
}

#[allow(clippy::too_many_arguments)]
fn selection_bar_overlay_inner(
    actions: Signal<ActionBarState>,
    result: Signal<Option<ResultBubbleState>>,
    card_doc_sig: Option<Signal<mioclip_exec::card::ResultCardDoc>>,
    card_session: Option<crate::ui::card_view::CardSessionHandle>,
    card_cbs: Option<crate::ui::card_view::CardCallbacks>,
    open_path: Signal<Vec<usize>>,
    loading_pill_active: Signal<bool>,
    controller: SelectionBarController,
    click_feedback: impl Fn() -> u8 + 'static,
    tooltip_speed: impl Fn() -> u8 + 'static,
    bar_size: impl Fn() -> u8 + 'static,
    ui_scale: impl Fn() -> f32 + 'static,
    on_action: impl Fn(u32) + 'static,
    on_cancel: impl Fn() + 'static,
    on_copy_result: impl Fn(ResultCopyPayload) + 'static,
    on_paste_result: impl Fn(String) + 'static,
    on_pin_result: impl Fn(ResultBubbleState) + 'static,
    on_close_result: impl Fn() + 'static,
) -> View {
    let click_feedback: Rc<dyn Fn() -> u8> = Rc::new(click_feedback);
    let tooltip_speed: Rc<dyn Fn() -> u8> = Rc::new(tooltip_speed);
    let bar_size: Rc<dyn Fn() -> u8> = Rc::new(bar_size);
    let ui_scale: Rc<dyn Fn() -> f32> = Rc::new(ui_scale);
    let on_action: Rc<dyn Fn(u32)> = Rc::new(on_action);
    let on_cancel: Rc<dyn Fn()> = Rc::new(on_cancel);
    let on_copy_result: Rc<dyn Fn(ResultCopyPayload)> = Rc::new(on_copy_result);
    let on_paste_result: Rc<dyn Fn(String)> = Rc::new(on_paste_result);
    let on_pin_result: Rc<dyn Fn(ResultBubbleState)> = Rc::new(on_pin_result);
    let on_close_result: Rc<dyn Fn()> = Rc::new(on_close_result);

    let overlay_owner = Owner::current();
    let confirm_label = signal(None::<SharedString>);
    let bar_motion = motion();
    let enter_offset = |place: BarPlace| if place == BarPlace::Above { 4.0 } else { -4.0 };
    let initial_place = actions.get_untracked().place;
    if reduce_motion() {
        bar_motion.reset();
    } else {
        bar_motion.value(MotionChannel::Opacity).set(0.15);
        bar_motion
            .value(MotionChannel::TranslateY)
            .set(enter_offset(initial_place));
        bar_motion.value(MotionChannel::ScaleX).set(0.94);
        bar_motion.value(MotionChannel::ScaleY).set(0.94);
    }

    let exiting = stored(false);
    let exit_variant = stored(None::<ExitVariant>);
    let exit_token = stored(0_u64);
    let pending_idx = signal(None::<usize>);
    let loading_idx = signal(None::<usize>);
    let loading_label = signal(None::<SharedString>);
    let pending_token = stored(0_u64);
    let hover_open_token = stored(0_u64);
    let prev_open_path = stored(Vec::<usize>::new());

    let clear_pending = move || {
        let _ = pending_token.try_with(|t| *t += 1);
        let _ = pending_idx.try_set(None);
        let _ = loading_idx.try_set(None);
        let _ = loading_label.try_set(None);
        let _ = loading_pill_active.try_set(false);
    };

    let begin_pending = move |idx: usize, label: String| {
        let _ = hover_open_token.try_with(|t| *t += 1);
        let _ = open_path.try_set(Vec::new());
        let _ = pending_idx.try_set(Some(idx));
        let _ = loading_idx.try_set(None);
        let _ = loading_label.try_set(None);
        let _ = loading_pill_active.try_set(false);
        let Some(tok) = pending_token.try_with(|t| {
            *t += 1;
            *t
        }) else {
            return;
        };
        overlay_owner.run(|| {
            spawn(async move {
                timer(Duration::from_millis(150)).await;
                if pending_token.try_with(|t| *t == tok).unwrap_or(false)
                    && untracked(|| pending_idx.try_get()).flatten() == Some(idx)
                    && untracked(|| confirm_label.try_get()).flatten().is_none()
                    && untracked(|| result.try_get()).flatten().is_none()
                {
                    let _ = loading_idx.try_set(Some(idx));
                    let _ = loading_label.try_set(Some(label.into()));
                    let _ = loading_pill_active.try_set(true);
                    if !reduce_motion() {
                        bar_motion.stop();
                        bar_motion.value(MotionChannel::Opacity).set(0.75);
                        bar_motion.value(MotionChannel::TranslateY).set(0.0);
                        bar_motion.value(MotionChannel::ScaleX).set(0.92);
                        bar_motion.value(MotionChannel::ScaleY).set(0.92);
                        let pop_spec =
                            MotionSpec::new(KeyframeTiming::new(140.0).easing(Easing::EaseOut))
                                .track(
                                    MotionChannel::Opacity,
                                    [
                                        Keyframe::at(0.0, 0.75),
                                        Keyframe::at(0.65, 1.0),
                                        Keyframe::at(1.0, 1.0),
                                    ],
                                )
                                .track(
                                    MotionChannel::TranslateY,
                                    [Keyframe::at(0.0, 0.0), Keyframe::at(1.0, 0.0)],
                                )
                                .track(
                                    MotionChannel::ScaleX,
                                    [
                                        Keyframe::at(0.0, 0.92),
                                        Keyframe::at(0.65, 1.03),
                                        Keyframe::at(1.0, 1.0),
                                    ],
                                )
                                .track(
                                    MotionChannel::ScaleY,
                                    [
                                        Keyframe::at(0.0, 0.92),
                                        Keyframe::at(0.65, 1.03),
                                        Keyframe::at(1.0, 1.0),
                                    ],
                                );
                        let _ = bar_motion.play(pop_spec);
                    } else {
                        bar_motion.reset();
                    }
                }
            });
        });
    };

    let play_enter = move |place: BarPlace| {
        clear_pending();
        let _ = hover_open_token.try_with(|t| *t += 1);
        let _ = confirm_label.try_set(None);
        let _ = exiting.try_with(|e| *e = false);
        let _ = exit_variant.try_with(|v| *v = None);
        if exit_token.try_with(|t| *t += 1).is_none() {
            return;
        }
        if reduce_motion() {
            bar_motion.reset();
            return;
        }
        let from_y = enter_offset(place);
        bar_motion.value(MotionChannel::Opacity).set(0.15);
        bar_motion.value(MotionChannel::TranslateY).set(from_y);
        bar_motion.value(MotionChannel::ScaleX).set(0.94);
        bar_motion.value(MotionChannel::ScaleY).set(0.94);
        let spec = MotionSpec::new(KeyframeTiming::new(110.0).easing(Easing::EaseOut))
            .values(MotionChannel::Opacity, [0.15, 1.0])
            .values(MotionChannel::TranslateY, [from_y, 0.0])
            .values(MotionChannel::ScaleX, [0.94, 1.0])
            .values(MotionChannel::ScaleY, [0.94, 1.0]);
        let _ = bar_motion.play(spec);
    };

    let play_exit = move |req: ExitRequest| {
        clear_pending();
        let _ = prev_open_path.try_with(|p| p.clear());
        let _ = open_path.try_set(Vec::new());
        let _ = hover_open_token.try_with(|t| *t += 1);
        let Some(already) = exiting.try_with(|e| *e) else {
            (req.on_done)();
            return;
        };
        let prev_var = exit_variant.try_with(|v| *v).flatten();
        if already
            && !(req.variant == ExitVariant::Confirm && prev_var == Some(ExitVariant::Dismiss))
        {
            return;
        }
        let _ = exiting.try_with(|e| *e = true);
        let _ = exit_variant.try_with(|v| *v = Some(req.variant));
        let Some(tok) = exit_token.try_with(|t| {
            *t += 1;
            *t
        }) else {
            (req.on_done)();
            return;
        };
        let on_done_slot = Rc::new(RefCell::new(Some(req.on_done)));
        let finish = move || {
            let still = exit_token.try_with(|t| *t == tok).unwrap_or(false)
                && exiting.try_with(|e| *e).unwrap_or(false);
            if still && let Some(cb) = on_done_slot.borrow_mut().take() {
                cb();
            }
        };

        if req.variant == ExitVariant::Confirm {
            let lbl: SharedString = req
                .confirm_text
                .unwrap_or_else(|| confirm_label_for(None))
                .into();
            let _ = confirm_label.try_set(Some(lbl));
            if !reduce_motion() {
                bar_motion.stop();
                bar_motion.value(MotionChannel::Opacity).set(0.75);
                bar_motion.value(MotionChannel::TranslateY).set(0.0);
                bar_motion.value(MotionChannel::ScaleX).set(0.9);
                bar_motion.value(MotionChannel::ScaleY).set(0.9);
                let pop_spec = MotionSpec::new(KeyframeTiming::new(140.0).easing(Easing::EaseOut))
                    .track(
                        MotionChannel::Opacity,
                        [
                            Keyframe::at(0.0, 0.75),
                            Keyframe::at(0.65, 1.0),
                            Keyframe::at(1.0, 1.0),
                        ],
                    )
                    .track(
                        MotionChannel::TranslateY,
                        [Keyframe::at(0.0, 0.0), Keyframe::at(1.0, 0.0)],
                    )
                    .track(
                        MotionChannel::ScaleX,
                        [
                            Keyframe::at(0.0, 0.9),
                            Keyframe::at(0.65, 1.03),
                            Keyframe::at(1.0, 1.0),
                        ],
                    )
                    .track(
                        MotionChannel::ScaleY,
                        [
                            Keyframe::at(0.0, 0.9),
                            Keyframe::at(0.65, 1.03),
                            Keyframe::at(1.0, 1.0),
                        ],
                    );
                let _ = bar_motion.play(pop_spec);
            } else {
                bar_motion.reset();
            }
            let hold_ms = req
                .delay_ms
                .unwrap_or(if reduce_motion() { 240 } else { 360 });
            let place = req.place;
            overlay_owner.run(|| {
                spawn(async move {
                    timer(Duration::from_millis(hold_ms)).await;
                    let still = exit_token.try_with(|t| *t == tok).unwrap_or(false)
                        && exiting.try_with(|e| *e).unwrap_or(false);
                    if !still {
                        return;
                    }
                    if !reduce_motion() {
                        let end_y = if place == BarPlace::Above { 6.0 } else { -6.0 };
                        let out_spec =
                            MotionSpec::new(KeyframeTiming::new(130.0).easing(Easing::EaseIn))
                                .values(MotionChannel::Opacity, [1.0, 0.0])
                                .values(MotionChannel::TranslateY, [0.0, end_y])
                                .values(MotionChannel::ScaleX, [1.0, 0.95])
                                .values(MotionChannel::ScaleY, [1.0, 0.95]);
                        let _ = bar_motion.play(out_spec);
                        timer(Duration::from_millis(145)).await;
                    }
                    finish();
                });
            });
            return;
        }

        if reduce_motion() {
            finish();
            return;
        }
        let dismiss_spec = MotionSpec::new(KeyframeTiming::new(80.0).easing(Easing::EaseIn))
            .values(MotionChannel::Opacity, [1.0, 0.0])
            .values(MotionChannel::TranslateY, [0.0, 0.0])
            .values(MotionChannel::ScaleX, [1.0, 0.96])
            .values(MotionChannel::ScaleY, [1.0, 0.96]);
        let _ = bar_motion.play(dismiss_spec);
        overlay_owner.run(|| {
            spawn(async move {
                timer(Duration::from_millis(90)).await;
                finish();
            });
        });
    };

    let cancel_exit = move || {
        clear_pending();
        let _ = confirm_label.try_set(None);
        let _ = exiting.try_with(|e| *e = false);
        let _ = exit_variant.try_with(|v| *v = None);
        let _ = exit_token.try_with(|t| *t += 1);
    };

    static NEXT_BIND_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let bind_id = NEXT_BIND_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    *controller.bound.borrow_mut() = Some(ControllerHandlers {
        id: bind_id,
        enter: Rc::new(play_enter),
        exit: Rc::new(play_exit),
        cancel: Rc::new(cancel_exit),
        begin_pending: Rc::new(begin_pending),
        clear_pending: Rc::new(clear_pending),
    });

    spawn(async move {
        if !exiting.try_with(|e| *e).unwrap_or(true)
            && let Some(place) = untracked(|| actions.try_get()).map(|s| s.place)
        {
            play_enter(place);
        }
    });

    let bound_cleanup = Rc::clone(&controller.bound);
    cleanup(move || {
        clear_pending();
        let _ = exit_token.try_with(|t| *t += 1);
        bar_motion.stop();
        let mut slot = bound_cleanup.borrow_mut();
        if slot.as_ref().is_some_and(|h| h.id == bind_id) {
            *slot = None;
        }
    });

    view()
        .flex_1()
        .pointer_events(PointerEvents::BoxNone)
        .child(
            when(
                move || confirm_label.get().is_some(),
                move || {
                    view()
                        .flex_1()
                        .items_center()
                        .justify_start()
                        .pl(px(BAR_PAD_X))
                        .pr(px(BAR_PAD_X))
                        .pt(px(BAR_PAD_TOP))
                        .pb(px(BAR_PAD_BOTTOM))
                        .child(confirmation_pill(
                            move || confirm_label.get().unwrap_or_default(),
                            Some(&bar_motion),
                        ))
                },
            )
            .otherwise(move || {
                let cf = click_feedback.clone();
                let ts = tooltip_speed.clone();
                let bs = bar_size.clone();
                let sc_fn = ui_scale.clone();
                let cb = on_action.clone();
                let on_cn = on_cancel.clone();
                let on_cp = on_copy_result.clone();
                let on_ps = on_paste_result.clone();
                let on_pn = on_pin_result.clone();
                let on_cl = on_close_result.clone();
                let card_cbs_dyn = card_cbs.clone();
                let card_sess_dyn = card_session.clone();
                dynamic(move || {
                    let cur_scale = sc_fn();
                    if let Some(res) = result.get() {
                        let cp = on_cp.clone();
                        let ps = on_ps.clone();
                        let pn = on_pn.clone();
                        let cl = on_cl.clone();
                        let align_bottom = res.place == BarPlace::Above;
                        let (cw, ch) = result_bubble_size(&res);
                        let bubble = if let Some(sess) = card_sess_dyn.clone() {
                            result_bubble_with_session(
                                res,
                                Some(sess),
                                card_cbs_dyn.clone(),
                                move |payload| cp(payload),
                                move |txt| ps(txt),
                                move |pinned_res| pn(pinned_res),
                                move || cl(),
                                Some(&bar_motion),
                            )
                        } else {
                            result_bubble_with_card(
                                res,
                                card_doc_sig,
                                card_cbs_dyn.clone(),
                                move |payload| cp(payload),
                                move |txt| ps(txt),
                                move |pinned_res| pn(pinned_res),
                                move || cl(),
                                Some(&bar_motion),
                            )
                        };
                        let scaled_bubble = if (cur_scale - 1.0).abs() < 0.001 {
                            bubble.into_element()
                        } else {
                            let bubble_zoom_ref = element_ref();
                            let bz_eff = bubble_zoom_ref;
                            let bz_scroll = bubble_zoom_ref;
                            let bz_owner = Owner::current();
                            bz_eff.zoom_to(cur_scale, Some(point(px(0.0), px(0.0))), false);
                            bz_eff.scroll_to(point(px(0.0), px(0.0)), false);
                            bz_owner.run(|| {
                                spawn(async move {
                                    timer(Duration::from_millis(30)).await;
                                    bz_eff.zoom_to(cur_scale, Some(point(px(0.0), px(0.0))), false);
                                    bz_eff.scroll_to(point(px(0.0), px(0.0)), false);
                                });
                            });
                            scroll()
                                .element_ref(&bubble_zoom_ref)
                                .w(px((cw * cur_scale).round()))
                                .h(px((ch * cur_scale).round()))
                                .scrollbar(nsh_core::ScrollbarSetting::Hidden)
                                .zoom_range(1.0, 2.0)
                                .zoom(cur_scale)
                                .content_offset(point(px(0.0), px(0.0)))
                                .zoomable(false)
                                .bounces_zoom(false)
                                .center_content(false)
                                .on_scroll(move |ev: &nsh_core::element::ScrollEvent| {
                                    if ev.offset.x.0.abs() > 0.5 || ev.offset.y.0.abs() > 0.5 {
                                        bz_scroll.scroll_to(point(px(0.0), px(0.0)), false);
                                    }
                                })
                                .child(bubble)
                                .into_element()
                        };
                        let wrapper = view()
                            .flex_1()
                            .items_center()
                            .pl(px(BAR_PAD_X))
                            .pr(px(BAR_PAD_X))
                            .pt(px(BAR_PAD_TOP))
                            .pb(px(BAR_PAD_BOTTOM))
                            .child(scaled_bubble);
                        return (if align_bottom {
                            wrapper.justify_end()
                        } else {
                            wrapper.justify_start()
                        })
                        .into_element();
                    }
                    if let Some(lbl) = loading_label.get() {
                        let cn_loading = on_cn.clone();
                        return view()
                            .flex_1()
                            .items_center()
                            .justify_start()
                            .pl(px(BAR_PAD_X))
                            .pr(px(BAR_PAD_X))
                            .pt(px(BAR_PAD_TOP))
                            .pb(px(BAR_PAD_BOTTOM))
                            .child(loading_pill(lbl, move || cn_loading(), Some(&bar_motion)))
                            .into_element();
                    }
                    let current = actions.get();
                    let cur_bar_size = bs();
                    let metrics = BarMetrics::for_size_scaled(cur_bar_size, cur_scale);
                    let tip_delay_ms = mioclip_runtime::settings::TooltipSpeed::from_u8(ts())
                        .unwrap_or_default()
                        .delay_ms();
                    let _ = crate::i18n::language();
                    let _ = prev_open_path.try_with(|p| p.clear());
                    let cf_inner = cf.clone();
                    let cb_inner = cb.clone();
                    let cn_inner = on_cn.clone();
                    let owner_h = overlay_owner;
                    let current_for_pos = current.clone();
                    let current_for_drop = current.clone();
                    untracked(move || {
                        let mut pill = view()
                            .flex_row()
                            .items_center()
                            .justify_center()
                            .h(px(metrics.bar_h))
                            .rounded(px(metrics.pill_radius))
                            .bg(AdaptiveColor::new(
                                rgb(0xFFFFFF).opacity(0.96),
                                rgb(0x242426).opacity(0.95),
                            ))
                            .border_1()
                            .border_color(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.08),
                                rgb(0xFFFFFF).opacity(0.13),
                            ))
                            .px(px(2.0))
                            .py(px(2.0))
                            .shadow_xl()
                            .bind_motion(&bar_motion)
                            .on_mouse_leave(move |_: &MouseEvent| {
                                let _ = hover_open_token.try_with(|t| *t += 1);
                            });

                        for (index, act) in current.labels.iter().enumerate() {
                            let cf_b = cf_inner.clone();
                            let cb_b = cb_inner.clone();
                            let cn_b = cn_inner.clone();
                            let has_sub = act.has_submenu;
                            let is_primary_sub = act.primary_action && act.has_submenu;
                            let enter_cb: Rc<dyn Fn()> = Rc::new(move || {
                                if untracked(|| pending_idx.try_get()).flatten().is_some() {
                                    return;
                                }
                                if has_sub && !is_primary_sub {
                                    let existing =
                                        untracked(|| open_path.try_get()).unwrap_or_default();
                                    if !existing.is_empty() {
                                        let _ = hover_open_token.try_with(|t| *t += 1);
                                        if existing.first().copied() != Some(index) {
                                            let _ = open_path.try_set(vec![index]);
                                        }
                                        return;
                                    }
                                    if let Some(tok) = hover_open_token.try_with(|t| {
                                        *t += 1;
                                        *t
                                    }) {
                                        owner_h.run(|| {
                                            spawn(async move {
                                                timer(Duration::from_millis(60)).await;
                                                if hover_open_token
                                                    .try_with(|t| *t == tok)
                                                    .unwrap_or(false)
                                                {
                                                    let _ = open_path.try_set(vec![index]);
                                                }
                                            });
                                        });
                                    }
                                } else {
                                    let _ = hover_open_token.try_with(|t| *t += 1);
                                    if !untracked(|| open_path.try_get())
                                        .unwrap_or_default()
                                        .is_empty()
                                    {
                                        let _ = open_path.try_set(Vec::new());
                                    }
                                }
                            });
                            let ctx_menu_cb: Option<Rc<dyn Fn()>> = has_sub.then(|| {
                                Rc::new(move || {
                                    if untracked(|| pending_idx.try_get()).flatten().is_some() {
                                        return;
                                    }
                                    let _ = hover_open_token.try_with(|t| *t += 1);
                                    let existing =
                                        untracked(|| open_path.try_get()).unwrap_or_default();
                                    if existing != vec![index] {
                                        let _ = open_path.try_set(vec![index]);
                                    }
                                }) as Rc<dyn Fn()>
                            });
                            let is_open = move || {
                                open_path.try_get().and_then(|p| p.first().copied()) == Some(index)
                            };
                            pill = pill.child(action_button(
                                index,
                                act.clone(),
                                metrics,
                                Some((pending_idx, loading_idx)),
                                tip_delay_ms,
                                is_open,
                                move || cf_b() != 0,
                                Some(enter_cb),
                                None,
                                ctx_menu_cb,
                                move || {
                                    if untracked(|| loading_idx.try_get()).flatten() == Some(index)
                                    {
                                        cn_b();
                                        return;
                                    }
                                    if !has_sub || is_primary_sub {
                                        let _ = open_path.try_set(Vec::new());
                                        cb_b(index as u32);
                                    }
                                },
                            ));
                        }

                        let pos_x_state = current_for_pos.clone();
                        let pos_y_state = current_for_pos;
                        let pill_holder = view()
                            .absolute()
                            .style_with(move |s| {
                                let p = open_path.get();
                                let lo = compute_overlay_layout_scaled(
                                    &pos_x_state,
                                    &p,
                                    cur_bar_size,
                                    cur_scale,
                                );
                                let _ = &pos_y_state;
                                s.left(px(lo.pill_x)).top(px(lo.pill_y))
                            })
                            .child(pill);

                        let cb_drop = cb_inner.clone();
                        let dropdowns_layer = dynamic(move || {
                            let cur_path = open_path.get();
                            let prev_path = prev_open_path
                                .try_with(|p| {
                                    let old = p.clone();
                                    *p = cur_path.clone();
                                    old
                                })
                                .unwrap_or_default();
                            let unchanged_prefix = prev_path
                                .iter()
                                .zip(cur_path.iter())
                                .take_while(|(a, b)| a == b)
                                .count();
                            let layout = compute_overlay_layout_scaled(
                                &current_for_drop,
                                &cur_path,
                                cur_bar_size,
                                cur_scale,
                            );
                            let mut layer = view()
                                .absolute()
                                .inset(px(0.0))
                                .pointer_events(PointerEvents::BoxNone);
                            for panel in layout.panels {
                                let (bx, by, bw, bh) = panel.bridge;
                                let px_rel = panel.x - layout.win_x;
                                let py_rel = panel.y - layout.win_y;
                                let should_animate = panel.level >= unchanged_prefix;
                                layer = layer
                                    .child(
                                        view()
                                            .absolute()
                                            .left(px(bx - layout.win_x))
                                            .top(px(by - layout.win_y))
                                            .w(px(bw))
                                            .h(px(bh))
                                            .bg(rgb(0x000000).opacity(0.001)),
                                    )
                                    .child(
                                        view().absolute().left(px(px_rel)).top(px(py_rel)).child(
                                            dropdown_menu_panel(
                                                panel,
                                                metrics,
                                                open_path,
                                                tip_delay_ms,
                                                cb_drop.clone(),
                                                should_animate,
                                            ),
                                        ),
                                    );
                            }
                            layer.into_element()
                        });

                        view()
                            .flex_1()
                            .pointer_events(PointerEvents::BoxNone)
                            .child(pill_holder)
                            .child(dropdowns_layer)
                            .into_element()
                    })
                })
            }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_text_caption_handles_multibyte_utf8_without_panic() {
        assert_eq!(custom_text_caption(Some("中文长标题测试")), None);
        assert_eq!(custom_text_caption(Some("🚀✨🔥🎉")), None);
        assert_eq!(
            custom_text_caption(Some("  TEXT:译AI🚀  ")),
            Some("译AI🚀".to_owned())
        );
        assert_eq!(custom_text_caption(Some("text:   ")), None);
    }

    #[test]
    fn result_display_text_truncates_long_and_multiline_cjk_safely() {
        let short = "zhōng wén";
        assert_eq!(result_display_text(short), short);

        let long_cjk = "汉".repeat(RESULT_MAX_DISPLAY_CHARS + 60);
        let cut = result_display_text(&long_cjk);
        assert!(cut.ends_with('…'));
        assert_eq!(cut.chars().count(), RESULT_MAX_DISPLAY_CHARS + 1);

        let many_lines = (1..=(RESULT_MAX_DISPLAY_LINES + 4))
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let cut_lines = result_display_text(&many_lines);
        assert!(cut_lines.ends_with('…'));
        assert_eq!(cut_lines.lines().count(), RESULT_MAX_DISPLAY_LINES);
    }

    #[test]
    fn result_bubble_size_fits_long_wrapped_cjk_and_caps_cleanly() {
        let para = "MioClip 将 PopClip 工作流原生地带入 Windows:在任何应用程序中选择文本，光标旁边会出现一个轻量级操作栏——可随时搜索、翻译、复制、打开链接、格式化代码，或触发您自己的 QuickJS/shell 脚本。采用纯 Rust 和 NSH(nsh 0.1.1) Direct2D 原生 UI 运行时构建，MioClip 可完全消除 Electron/WebView 膨胀，实现 0 个空闲的唤醒/秒、0% 的空闲 CPU，以及后台托盘中的超低内存占用。";
        let state = ResultBubbleState {
            rev: 1,
            x: 400.0,
            y: 300.0,
            place: BarPlace::Below,
            text: para.into(),
            ok: true,
            pastable: false,
            large: false,
            preview: false,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 0,
            window: Default::default(),
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let (w, h) = result_bubble_size(&state);
        assert_eq!(w, 400.0);
        assert!(
            h >= 210.0,
            "expected >= 210.0 for long wrapped CJK, got {h}"
        );

        let huge_std = ResultBubbleState {
            text: "汉".repeat(1500),
            ..state.clone()
        };
        assert!(result_bubble_size(&huge_std).1 <= 320.0);

        let huge_preview = ResultBubbleState {
            text: "汉".repeat(1500),
            preview: true,
            ..state.clone()
        };
        assert!(result_bubble_size(&huge_preview).1 <= 440.0);

        let tiny_area = ResultBubbleState {
            text: "汉".repeat(1500),
            work_area: Some([0.0, 0.0, 800.0, 220.0]),
            ..state.clone()
        };
        assert!(result_bubble_size(&tiny_area).1 <= 168.0);

        let img_state = ResultBubbleState {
            text: "https://mioclip.github.io/".into(),
            image_svg: Some(
                "<svg viewBox=\"0 0 10 10\"><rect width=\"10\" height=\"10\"/></svg>".into(),
            ),
            image_size: Some((240.0, 240.0)),
            ..state.clone()
        };
        let (iw, ih) = result_bubble_size(&img_state);
        assert_eq!(iw, 276.0);
        assert!((300.0..=720.0).contains(&ih));

        let large_img = ResultBubbleState {
            image_size: Some((640.0, 480.0)),
            ..img_state.clone()
        };
        let (lw, lh) = result_bubble_size(&large_img);
        assert_eq!(lw, 676.0);
        assert_eq!(lh, 558.0);

        let img_tiny = ResultBubbleState {
            work_area: Some([0.0, 0.0, 400.0, 240.0]),
            ..large_img
        };
        let (tw, th) = result_bubble_size(&img_tiny);
        assert!(tw <= 344.0);
        assert!(th <= 190.0);
    }

    #[test]
    fn should_render_markdown_detects_rich_syntax_and_skips_plain_text() {
        assert!(should_render_markdown("# Heading\nbody"));
        assert!(should_render_markdown("Here is **bold** text"));
        assert!(should_render_markdown("- item 1\n- item 2"));
        assert!(should_render_markdown("1. first\n2. second"));
        assert!(should_render_markdown("```js\nconsole.log(1)\n```"));
        assert!(should_render_markdown("Use `mioclip` now"));
        assert!(should_render_markdown(
            "[MioClip](https://mioclip.github.io)"
        ));
        assert!(should_render_markdown("a\n---\nb"));
        assert!(should_render_markdown("> quoted line"));

        assert!(!should_render_markdown("408"));
        assert!(!should_render_markdown("hello world"));
        assert!(!should_render_markdown("Line 0\nLine 1\nLine 2"));
        assert!(!should_render_markdown("price: $12.34"));
    }

    #[test]
    fn result_full_text_preserves_long_text_up_to_safety_cap() {
        let long_ok = "汉".repeat(4_000);
        assert_eq!(result_full_text(&long_ok), long_ok);

        let too_long = "a".repeat(RESULT_BUBBLE_SAFETY_CHARS + 50);
        let capped = result_full_text(&too_long);
        assert!(capped.ends_with('…'));
        assert_eq!(capped.chars().count(), RESULT_BUBBLE_SAFETY_CHARS + 1);
    }

    #[test]
    fn overlay_layout_keeps_pill_stationary_and_flips_on_work_area() {
        let mk_offer = |title: &str, submenu: Vec<MenuEntry>| ActionOffer {
            title: title.into(),
            icon: Some("folder".into()),
            separator: false,
            deferred_wait: false,
            has_submenu: !submenu.is_empty(),
            primary_action: false,
            submenu,
        };
        let state = ActionBarState {
            x: 400.0,
            y: 300.0,
            rev: 1,
            place: BarPlace::Below,
            labels: vec![
                mk_offer("Copy", vec![]),
                mk_offer(
                    "Tools",
                    vec![
                        MenuEntry {
                            id: 2,
                            title: "Format".into(),
                            icon: Some("code".into()),
                            separator: false,
                            deferred_wait: false,
                            primary_action: false,
                            children: vec![MenuEntry {
                                id: 3,
                                title: "Bold".into(),
                                icon: None,
                                separator: false,
                                deferred_wait: false,
                                primary_action: false,
                                children: vec![],
                            }],
                        },
                        MenuEntry {
                            id: 4,
                            title: "Clean".into(),
                            icon: None,
                            separator: true,
                            deferred_wait: false,
                            primary_action: false,
                            children: vec![],
                        },
                    ],
                ),
            ],
            work_area: Some([0.0, 0.0, 1280.0, 720.0]),
        };

        let closed = compute_overlay_layout(&state, &[]);
        let open1 = compute_overlay_layout(&state, &[1]);
        let open2 = compute_overlay_layout(&state, &[1, 0]);

        // Screen position of the main pill must stay identical when dropdowns open/cascade.
        assert_eq!(closed.win_x + closed.pill_x, open1.win_x + open1.pill_x);
        assert_eq!(closed.win_y + closed.pill_y, open1.win_y + open1.pill_y);
        assert_eq!(closed.win_x + closed.pill_x, open2.win_x + open2.pill_x);
        assert_eq!(closed.win_y + closed.pill_y, open2.win_y + open2.pill_y);
        assert_eq!(open1.panels.len(), 1);
        assert_eq!(open1.panels[0].h, BAR_HEIGHT);
        assert!(!open1.panels[0].opens_upward);
        assert!(open1.panels[0].y >= state.y as f32 + BAR_HEIGHT);
        assert_eq!(open2.panels.len(), 2);
        assert_eq!(open2.panels[1].h, BAR_HEIGHT);
        assert!(open2.panels[1].y >= open2.panels[0].y + BAR_HEIGHT);

        // Left-alignment: level 0 aligns to triggering button left edge (-3px border+pad);
        // level 1 aligns to its parent folder button left edge (-3px border+pad).
        let (btn_off_x, _) = button_x_range(&state.labels, 1);
        let pill_left = open1.win_x + open1.pill_x;
        assert_eq!(open1.panels[0].x, (pill_left + btn_off_x - 3.0).round());
        let (sub_off_x, _) = menu_entry_x_range(&open2.panels[0].items, 0);
        assert_eq!(
            open2.panels[1].x,
            (open2.panels[0].x + sub_off_x - 3.0).round()
        );

        // Near the right edge, dropdown shifts left to stay within work_area.
        let mut near_right = state.clone();
        near_right.x = 1230.0;
        let clamped_right = compute_overlay_layout(&near_right, &[1]);
        assert!(clamped_right.panels[0].x + clamped_right.panels[0].w <= 1280.0 - SCREEN_MARGIN);

        // When 1 level fits below but 2 levels do not, the entire cascade flips upward
        // cleanly above the main pill without overlapping parent bars.
        let mut mid_bottom = state.clone();
        mid_bottom.y = 610.0;
        let two_flipped = compute_overlay_layout(&mid_bottom, &[1, 0]);
        assert_eq!(two_flipped.panels.len(), 2);
        assert!(two_flipped.panels[0].opens_upward);
        assert!(two_flipped.panels[1].opens_upward);
        assert!(two_flipped.panels[0].y + BAR_HEIGHT <= mid_bottom.y as f32);
        assert!(two_flipped.panels[1].y + BAR_HEIGHT <= two_flipped.panels[0].y);

        // Near the bottom edge, the dropdown flips upward above the pill.
        let mut near_bottom = state.clone();
        near_bottom.y = 670.0;
        let flipped = compute_overlay_layout(&near_bottom, &[1]);
        assert!(flipped.panels[0].opens_upward);
        assert!(flipped.panels[0].y + flipped.panels[0].h <= near_bottom.y as f32);
        assert_eq!(flipped.win_y + flipped.pill_y, near_bottom.y.round() as f32);
        assert_eq!(find_menu_action(&state, 3).unwrap().0, "Bold");

        // Single-character text buttons keep a minimum 32px width across all presets.
        assert_eq!(
            action_width(&ActionOffer {
                title: "B".into(),
                icon: Some("text:B".into()),
                separator: false,
                deferred_wait: false,
                has_submenu: false,
                primary_action: false,
                submenu: vec![],
            }),
            32.0
        );
        assert_eq!(
            menu_entry_width(&MenuEntry {
                id: 9,
                title: ">".into(),
                icon: Some("text:>".into()),
                separator: false,
                deferred_wait: false,
                primary_action: false,
                children: vec![],
            }),
            32.0
        );

        // Visual AABB excludes shadow padding and expands to include open submenus.
        let closed_aabb = overlay_visual_aabb(&closed);
        let open_aabb = overlay_visual_aabb(&open1);
        assert!(open_aabb[3] > closed_aabb[3]);
        assert_eq!(
            aabb_distance_dip(closed_aabb[0] + 10.0, closed_aabb[1] + 10.0, closed_aabb),
            0.0
        );
        assert_eq!(
            aabb_distance_dip(closed_aabb[0] - 25.0, closed_aabb[1] + 10.0, closed_aabb),
            25.0
        );
        assert_eq!(
            aabb_distance_dip(closed_aabb[2] + 3.0, closed_aabb[3] + 4.0, closed_aabb),
            5.0
        );

        // BarMetrics presets keep icon-to-icon spacing fixed at 12.0 and min_text_btn_w at 32.0.
        assert_eq!(BAR_HEIGHT, 40.0);
        for (raw, expected_h) in [(0u8, 36.0), (1u8, 40.0), (2u8, 44.0), (3u8, 48.0)] {
            let m = BarMetrics::for_size(raw);
            assert_eq!(m.bar_h, expected_h);
            assert_eq!(m.min_text_btn_w, 32.0);
            assert_eq!(m.icon_btn_w - m.icon_size, 12.0);
            let lo = compute_overlay_layout_for(&state, &[1], raw);
            assert_eq!(lo.panels[0].h, expected_h);
        }

        // UiScale multiplies all bar dimensions cleanly.
        for (factor, expected_h) in [
            (1.1, 44.0),
            (1.2, 48.0),
            (1.3, 52.0),
            (1.4, 56.0),
            (1.5, 60.0),
        ] {
            assert!((BarMetrics::for_size_scaled(1, factor).bar_h - expected_h).abs() < 0.01);
            let lo = compute_overlay_layout_scaled(&state, &[1], 1, factor);
            assert!((lo.panels[0].h - expected_h).abs() < 0.01);
        }
    }

    fn mk_offer(title: &str, icon: &str, separator: bool) -> ActionOffer {
        ActionOffer {
            title: title.into(),
            icon: Some(icon.into()),
            separator,
            deferred_wait: false,
            has_submenu: false,
            primary_action: false,
            submenu: Vec::new(),
        }
    }

    #[test]
    fn overflow_collapse_count_width_and_action_lookup() {
        let m = BarMetrics::for_size(1);
        let six: Vec<ActionOffer> = (0..6)
            .map(|i| mk_offer(&format!("A{i}"), "copy", false))
            .collect();
        // Unlimited and within width: untouched.
        assert_eq!(
            collapse_overflow_actions_with_label(&six, 0, Some(1000.0), m, "更多").len(),
            6
        );
        // Exactly at max_items: untouched.
        assert_eq!(
            collapse_overflow_actions_with_label(&six, 6, Some(1000.0), m, "更多").len(),
            6
        );

        // 7 items with max_items=6: 5 real buttons + `...` containing IDs 5 and 6.
        let mut seven = six.clone();
        seven.push(mk_offer("A6", "paste", false));
        seven[5].separator = true;
        seven[5].submenu.push(MenuEntry {
            id: 99,
            title: "Child".into(),
            icon: Some("code".into()),
            separator: false,
            deferred_wait: false,
            primary_action: false,
            children: Vec::new(),
        });
        let collapsed = collapse_overflow_actions_with_label(&seven, 6, Some(1000.0), m, "更多");
        assert_eq!(collapsed.len(), 6);
        let more = &collapsed[5];
        assert!(more.has_submenu && !more.primary_action);
        assert_eq!(more.submenu.len(), 2);
        assert_eq!(more.submenu[0].id, 5);
        assert!(!more.submenu[0].separator);
        assert_eq!(more.submenu[0].children.len(), 1);
        assert_eq!(more.submenu[1].id, 6);

        // find_menu_action must resolve ID 5 to real item "A5", not synthetic "更多".
        let st = ActionBarState {
            x: 0.0,
            y: 0.0,
            rev: 1,
            place: BarPlace::Below,
            labels: collapsed,
            work_area: Some([0.0, 0.0, 1280.0, 720.0]),
        };
        assert_eq!(find_menu_action(&st, 5).unwrap().0, "A5");
        assert_eq!(find_menu_action(&st, 6).unwrap().0, "A6");

        // Screen-width fallback when max_items = 0.
        let sixteen: Vec<ActionOffer> = (0..16)
            .map(|i| mk_offer(&format!("A{i}"), "copy", false))
            .collect();
        let narrow = collapse_overflow_actions_with_label(&sixteen, 0, Some(220.0), m, "更多");
        assert!(bar_width_for(&narrow, m) <= 220.0);
        let last = narrow.last().unwrap();
        assert!(last.has_submenu);
        // Overflow dropdown itself chunks cleanly when wider than narrow max_width.
        assert!(menu_bar_width_for(&last.submenu, m) <= 220.0);
        assert!(last.submenu.last().unwrap().id == u32::MAX);
    }
}
