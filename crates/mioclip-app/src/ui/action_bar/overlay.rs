//! Selection bar controller, cascading dropdown panels, and overlay composition.

use super::*;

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

pub enum InitialPill {
    Loading(String),
    Confirm(ExitRequest),
}

struct ControllerHandlers {
    id: u64,
    enter: Rc<dyn Fn(BarPlace)>,
    exit: Rc<dyn Fn(ExitRequest)>,
    cancel: Rc<dyn Fn()>,
    begin_pending: Rc<dyn Fn(usize, String)>,
    show_loading: Rc<dyn Fn(String)>,
    clear_pending: Rc<dyn Fn()>,
}

#[derive(Clone)]
pub struct SelectionBarController {
    bound: Rc<RefCell<Option<ControllerHandlers>>>,
    initial_pill: Rc<RefCell<Option<InitialPill>>>,
}

impl Default for SelectionBarController {
    fn default() -> Self {
        Self {
            bound: Rc::new(RefCell::new(None)),
            initial_pill: Rc::new(RefCell::new(None)),
        }
    }
}

impl SelectionBarController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_initial_pill(&self, pill: InitialPill) {
        *self.initial_pill.borrow_mut() = Some(pill);
    }

    pub fn clear_initial_pill(&self) {
        let _ = self.initial_pill.borrow_mut().take();
    }

    pub fn show_loading_pill(&self, label: String) {
        let show = self
            .bound
            .borrow()
            .as_ref()
            .map(|h| Rc::clone(&h.show_loading));
        if let Some(show) = show {
            show(label);
        }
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

pub(super) fn dropdown_menu_panel(
    panel: DropdownPanelRect,
    metrics: BarMetrics,
    open_path: Signal<Vec<usize>>,
    tooltip_delay_ms: Option<f64>,
    on_action: Rc<dyn Fn(u32)>,
    animate: bool,
) -> View {
    let level = panel.level;
    let panel_motion = motion();
    cleanup(move || panel_motion.stop());
    if animate && !reduce_motion() {
        if panel.vertical && level >= 1 {
            let from_x = if panel.opens_left { 4.0 } else { -4.0 };
            panel_motion.value(MotionChannel::Opacity).set(0.0);
            panel_motion.value(MotionChannel::TranslateX).set(from_x);
            let spec = MotionSpec::new(KeyframeTiming::new(95.0).easing(Easing::EaseOut))
                .values(MotionChannel::Opacity, [0.0, 1.0])
                .values(MotionChannel::TranslateX, [from_x, 0.0]);
            let _ = panel_motion.play(spec);
        } else {
            let from_y = if panel.opens_upward { 4.0 } else { -4.0 };
            panel_motion.value(MotionChannel::Opacity).set(0.0);
            panel_motion.value(MotionChannel::TranslateY).set(from_y);
            let spec = MotionSpec::new(KeyframeTiming::new(95.0).easing(Easing::EaseOut))
                .values(MotionChannel::Opacity, [0.0, 1.0])
                .values(MotionChannel::TranslateY, [from_y, 0.0]);
            let _ = panel_motion.play(spec);
        }
    } else {
        panel_motion.reset();
    }

    if panel.vertical {
        let row_h = vertical_row_height_for(metrics);
        let content_h = vertical_menu_content_height_for(&panel.items, metrics);
        let needs_scroll = content_h > panel.h + 0.5;
        let mut rows_col = view().w_full();
        for (item_idx, entry) in panel.items.iter().enumerate() {
            let has_children = !entry.children.is_empty();
            let is_primary = entry.primary_action && has_children;
            let is_pure_submenu = has_children && !is_primary;
            let entry_id = entry.id;
            let (inner_icon, _) = split_labeled_icon(entry.icon.as_deref());
            let has_vis = entry_has_visual_icon(entry.icon.as_deref());
            let inner_owned = inner_icon.map(str::to_owned);
            let label_text = if entry.title.trim().is_empty() {
                menu_entry_caption(entry)
            } else {
                entry.title.clone()
            };
            let title_ss = SharedString::from(label_text.clone());
            let is_item_active = move || {
                open_path.try_get().and_then(|p| p.get(level + 1).copied()) == Some(item_idx)
            };
            let on_act_item = on_action.clone();
            let icon_el: AnyElement = if has_vis {
                render_bar_glyph(
                    inner_owned.as_deref(),
                    (metrics.icon_size * 0.9).clamp(13.0, 18.0),
                    IconName::Code,
                )
            } else if is_pure_submenu {
                icon(
                    IconName::Folder,
                    (14.0 * metrics.scale).round(),
                    1.8,
                    move || theme().muted_foreground,
                )
                .into_element()
            } else {
                view().w(px(1.0)).into_element()
            };
            let row_btn = button()
                .test_id(&format!("menu-item-{entry_id}"))
                .accessibility_label(title_ss.clone())
                .w_full()
                .h(px(row_h))
                .px(px(8.0 * metrics.scale))
                .flex_row()
                .items_center()
                .gap(px(8.0 * metrics.scale))
                .rounded(px(6.0 * metrics.scale))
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
                    if has_children && !is_primary && path.len() == level + 1 {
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
                .child(
                    view()
                        .w(px(18.0 * metrics.scale))
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .child(icon_el),
                )
                .child(
                    text(title_ss)
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(12.5 * metrics.scale))
                        .number_of_lines(1)
                        .truncate()
                        .text_color(move || theme().popover_foreground),
                )
                .child(has_children.then(|| {
                    view().flex_shrink_0().child(icon(
                        IconName::ChevronRight,
                        12.0 * metrics.scale,
                        1.8,
                        move || theme().muted_foreground,
                    ))
                }));

            if item_idx > 0 && entry.separator {
                rows_col = rows_col.child(view().w_full().h(px(1.0)).my(px(3.0)).bg(
                    AdaptiveColor::new(rgb(0x000000).opacity(0.09), rgb(0xFFFFFF).opacity(0.12)),
                ));
            }
            rows_col = rows_col.child(row_btn);
        }

        let body: AnyElement = if needs_scroll {
            scroll()
                .w_full()
                .flex_1()
                .min_h(px(0.0))
                .child(rows_col)
                .into_element()
        } else {
            rows_col.into_element()
        };
        return view()
            .test_id(&format!("dropdown-panel-{level}"))
            .w(px(panel.w))
            .h(px(panel.h))
            .p(px(4.0))
            .rounded(px(10.0 * metrics.scale))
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
            .overflow_hidden()
            .bind_motion(&panel_motion)
            .child(body);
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
        let title: SharedString = SharedString::from(entry.title.clone());
        let (inner_icon, labeled_prefix) = split_labeled_icon(entry.icon.as_deref());
        let has_vis = entry_has_visual_icon(entry.icon.as_deref());
        let cap = menu_entry_caption(entry);
        let show_title = labeled_prefix && !cap.trim().is_empty();
        let inner_owned = inner_icon.map(str::to_owned);
        let is_item_active =
            move || open_path.try_get().and_then(|p| p.get(level + 1).copied()) == Some(item_idx);
        let on_act_item = on_action.clone();
        let inner: AnyElement = if has_vis && show_title {
            view()
                .w_full()
                .px(px(6.0 * metrics.scale))
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(4.0 * metrics.scale))
                .child(view().flex_shrink_0().child(render_bar_glyph(
                    inner_owned.as_deref(),
                    metrics.icon_size,
                    IconName::Code,
                )))
                .child(
                    text(cap)
                        .min_w(px(0.0))
                        .text_size(px(metrics.font_size))
                        .number_of_lines(1)
                        .truncate()
                        .text_color(move || theme().popover_foreground),
                )
                .into_element()
        } else if has_vis {
            render_bar_glyph(inner_owned.as_deref(), metrics.icon_size, IconName::Code)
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
                if has_children && !is_primary && path.len() == level + 1 {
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
                .child((item_idx > 0 && entry.separator).then(|| {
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
    selection_bar_overlay_with_ui(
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
    ui_session: Option<crate::ui::ui_engine::UiSessionHandle>,
    card_cbs: Option<crate::ui::ui_engine::UiCallbacks>,
    open_path: Signal<Vec<usize>>,
    loading_pill_active: Signal<bool>,
    controller: SelectionBarController,
    click_feedback: impl Fn() -> u8 + 'static,
    tooltip_speed: impl Fn() -> u8 + 'static,
    submenu_layout: impl Fn() -> u8 + 'static,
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
        ui_session,
        card_cbs,
        open_path,
        loading_pill_active,
        controller,
        click_feedback,
        tooltip_speed,
        submenu_layout,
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
pub fn selection_bar_overlay_with_ui(
    actions: Signal<ActionBarState>,
    result: Signal<Option<ResultBubbleState>>,
    card_doc_sig: Option<Signal<mioclip_exec::ui::UiDoc>>,
    card_cbs: Option<crate::ui::ui_engine::UiCallbacks>,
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
        || 0,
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
    card_doc_sig: Option<Signal<mioclip_exec::ui::UiDoc>>,
    ui_session: Option<crate::ui::ui_engine::UiSessionHandle>,
    card_cbs: Option<crate::ui::ui_engine::UiCallbacks>,
    open_path: Signal<Vec<usize>>,
    loading_pill_active: Signal<bool>,
    controller: SelectionBarController,
    click_feedback: impl Fn() -> u8 + 'static,
    tooltip_speed: impl Fn() -> u8 + 'static,
    submenu_layout: impl Fn() -> u8 + 'static,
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
    let submenu_layout: Rc<dyn Fn() -> u8> = Rc::new(submenu_layout);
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

    let clear_pending = move || {
        let _ = pending_token.try_with(|t| *t += 1);
        let _ = pending_idx.try_set(None);
        let _ = loading_idx.try_set(None);
        let _ = loading_label.try_set(None);
        let _ = loading_pill_active.try_set(false);
    };

    let play_loading_pop = move || {
        if !reduce_motion() {
            bar_motion.stop();
            bar_motion.value(MotionChannel::Opacity).set(0.75);
            bar_motion.value(MotionChannel::TranslateY).set(0.0);
            bar_motion.value(MotionChannel::ScaleX).set(0.92);
            bar_motion.value(MotionChannel::ScaleY).set(0.92);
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
    };

    let show_loading_immediate = move |label: String| {
        let _ = hover_open_token.try_with(|t| *t += 1);
        let _ = pending_token.try_with(|t| *t += 1);
        let _ = exit_token.try_with(|t| *t += 1);
        let _ = open_path.try_set(Vec::new());
        let _ = pending_idx.try_set(None);
        let _ = loading_idx.try_set(None);
        let _ = confirm_label.try_set(None);
        let _ = exiting.try_with(|e| *e = false);
        let _ = exit_variant.try_with(|v| *v = None);
        let _ = loading_label.try_set(Some(label.into()));
        let _ = loading_pill_active.try_set(true);
        play_loading_pop();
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
                    play_loading_pop();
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

    let init_pill = controller.initial_pill.borrow_mut().take();
    if let Some(ref pill) = init_pill {
        match pill {
            InitialPill::Loading(lbl) => {
                let _ = loading_label.try_set(Some(lbl.clone().into()));
                let _ = loading_pill_active.try_set(true);
            }
            InitialPill::Confirm(req) => {
                let lbl: SharedString = req
                    .confirm_text
                    .clone()
                    .unwrap_or_else(|| confirm_label_for(None))
                    .into();
                let _ = confirm_label.try_set(Some(lbl));
            }
        }
    }

    static NEXT_BIND_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let bind_id = NEXT_BIND_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    *controller.bound.borrow_mut() = Some(ControllerHandlers {
        id: bind_id,
        enter: Rc::new(play_enter),
        exit: Rc::new(play_exit),
        cancel: Rc::new(cancel_exit),
        begin_pending: Rc::new(begin_pending),
        show_loading: Rc::new(show_loading_immediate),
        clear_pending: Rc::new(clear_pending),
    });

    spawn(async move {
        if let Some(pill) = init_pill {
            match pill {
                InitialPill::Loading(lbl) => show_loading_immediate(lbl),
                InitialPill::Confirm(req) => play_exit(req),
            }
        } else if !exiting.try_with(|e| *e).unwrap_or(true)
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
                let sl = submenu_layout.clone();
                let bs = bar_size.clone();
                let sc_fn = ui_scale.clone();
                let cb = on_action.clone();
                let on_cn = on_cancel.clone();
                let on_cp = on_copy_result.clone();
                let on_ps = on_paste_result.clone();
                let on_pn = on_pin_result.clone();
                let on_cl = on_close_result.clone();
                let card_cbs_dyn = card_cbs.clone();
                let card_sess_dyn = ui_session.clone();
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
                            result_bubble_with_ui(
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
                    let vertical_submenu = sl() == 1;
                    let metrics = BarMetrics::for_size_scaled(cur_bar_size, cur_scale);
                    let tip_delay_ms = mioclip_runtime::settings::TooltipSpeed::from_u8(ts())
                        .unwrap_or_default()
                        .delay_ms();
                    let _ = crate::i18n::language();
                    let cf_inner = cf.clone();
                    let cb_inner = cb.clone();
                    let cn_inner = on_cn.clone();
                    let owner_h = overlay_owner;
                    let current_for_layout = current.clone();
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

                        let layout_memo = computed(move || {
                            let p = open_path.get();
                            Rc::new(compute_overlay_layout_with_submenu(
                                &current_for_layout,
                                &p,
                                cur_bar_size,
                                cur_scale,
                                vertical_submenu,
                            ))
                        });
                        let pill_holder = view()
                            .absolute()
                            .style_with(move |s| {
                                layout_memo.with(|lo| s.left(px(lo.pill_x)).top(px(lo.pill_y)))
                            })
                            .child(pill);

                        let panel_keys = computed(move || {
                            let p = open_path.get();
                            let count = layout_memo.with(|lo| lo.panels.len());
                            (0..count)
                                .filter_map(|lvl| p.get(..=lvl).map(|prefix| prefix.to_vec()))
                                .collect::<Vec<Vec<usize>>>()
                        });
                        let cb_drop = cb_inner.clone();
                        let dropdowns_layer = view()
                            .absolute()
                            .inset(px(0.0))
                            .pointer_events(PointerEvents::BoxNone)
                            .child(each(
                                panel_keys,
                                |k| k.clone(),
                                move |key_sig, _idx_sig| {
                                    let key = key_sig.get_untracked();
                                    let level = key.len().saturating_sub(1);
                                    let Some(initial_panel) = untracked(|| {
                                        layout_memo.with(|lo| lo.panels.get(level).cloned())
                                    }) else {
                                        return view();
                                    };
                                    let bridge = view()
                                        .absolute()
                                        .bg(rgb(0x000000).opacity(0.001))
                                        .style_with(move |s| {
                                            layout_memo.with(|lo| {
                                                let Some(p) = lo.panels.get(level) else {
                                                    return s;
                                                };
                                                let (bx, by, bw, bh) = p.bridge;
                                                s.left(px(bx - lo.win_x))
                                                    .top(px(by - lo.win_y))
                                                    .w(px(bw))
                                                    .h(px(bh))
                                            })
                                        });
                                    let panel_holder = view()
                                        .absolute()
                                        .style_with(move |s| {
                                            layout_memo.with(|lo| {
                                                let Some(p) = lo.panels.get(level) else {
                                                    return s;
                                                };
                                                s.left(px(p.x - lo.win_x)).top(px(p.y - lo.win_y))
                                            })
                                        })
                                        .child(dropdown_menu_panel(
                                            initial_panel,
                                            metrics,
                                            open_path,
                                            tip_delay_ms,
                                            cb_drop.clone(),
                                            true,
                                        ));
                                    view()
                                        .absolute()
                                        .inset(px(0.0))
                                        .pointer_events(PointerEvents::BoxNone)
                                        .child(bridge)
                                        .child(panel_holder)
                                },
                            ));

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
