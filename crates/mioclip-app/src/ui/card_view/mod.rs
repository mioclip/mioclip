//! Native NSH keyed-reconciliation renderer for MioClip's declarative UI engine.
//!
//! Bridges the pure-Rust `UiSession`/`UiModel` (`mioclip_exec::ui`) to per-node
//! NSH Signals and keyed `each()` containers so structural updates preserve focus,
//! text selection, IME composition, and scroll offsets across unchanged siblings.

mod containers;
mod controls;
mod display;
mod interaction;
mod store;
mod style;

use std::rc::Rc;

use mioclip_exec::ui::{CardEventPayload, CardNode, NodeKey, ResultCardDoc, ViewId, WindowId};
use nsh_core::prelude::*;

use crate::ui::surface::text_primary;

pub use store::CardSessionHandle;
pub(crate) use style::render_icon_or_svg;

/// Host callbacks wired by the transient selection bar or a detached floating window.
#[derive(Clone)]
pub struct CardCallbacks {
    pub on_copy: Rc<dyn Fn(String)>,
    pub on_paste: Rc<dyn Fn(String)>,
    pub on_speak: Rc<dyn Fn(String, Option<String>)>,
    pub on_audio: Rc<dyn Fn(String)>,
    pub on_open_url: Rc<dyn Fn(String)>,
    pub on_open_settings: Rc<dyn Fn()>,
    pub on_detach: Rc<dyn Fn()>,
    pub on_pin: Rc<dyn Fn()>,
    pub on_close: Rc<dyn Fn()>,
    pub on_event: Rc<dyn Fn(CardEventPayload)>,
    /// View-scoped callback receiving `(view_id, generation, source_key, payload)`.
    pub on_event_for_view: Rc<dyn Fn(ViewId, u64, Option<String>, CardEventPayload)>,
}

impl Default for CardCallbacks {
    fn default() -> Self {
        Self {
            on_copy: Rc::new(|_| {}),
            on_paste: Rc::new(|_| {}),
            on_speak: Rc::new(|_, _| {}),
            on_audio: Rc::new(|_| {}),
            on_open_url: Rc::new(|_| {}),
            on_open_settings: Rc::new(|| {}),
            on_detach: Rc::new(|| {}),
            on_pin: Rc::new(|| {}),
            on_close: Rc::new(|| {}),
            on_event: Rc::new(|_| {}),
            on_event_for_view: Rc::new(|_, _, _, _| {}),
        }
    }
}

pub(crate) fn render_node_by_key(
    key: NodeKey,
    ctx: &interaction::ViewCtx,
    in_row: bool,
    active_list_sig: Option<Signal<Option<NodeKey>>>,
) -> View {
    let Some(node) = ctx
        .session
        .node_sig(ctx.view_id, key)
        .and_then(|s| s.try_get())
    else {
        return view();
    };
    match &node {
        CardNode::Row { .. }
        | CardNode::Col { .. }
        | CardNode::Canvas { .. }
        | CardNode::Scroll { .. }
        | CardNode::Group { .. }
        | CardNode::Tabs { .. } => containers::render_container_node(key, &node, ctx, in_row),
        CardNode::ListItem { .. }
        | CardNode::Text { .. }
        | CardNode::Markdown { .. }
        | CardNode::Icon { .. }
        | CardNode::Image { .. }
        | CardNode::Progress { .. }
        | CardNode::Divider { .. }
        | CardNode::Spacer { .. } => {
            display::render_display_node(key, &node, ctx, in_row, active_list_sig)
        }
        CardNode::Button { .. }
        | CardNode::Menu { .. }
        | CardNode::Select { .. }
        | CardNode::Toggle { .. }
        | CardNode::Input { .. } => controls::render_control_node(key, &node, ctx, in_row),
        CardNode::Unknown => view(),
    }
}

#[derive(Clone, Copy, Debug)]
enum CardHeightMode {
    Unbounded,
    MaxHeight(f32),
    FillParent,
}

fn render_single_view(
    session: CardSessionHandle,
    view_id: ViewId,
    source_fallback: String,
    pinned: bool,
    height_mode: CardHeightMode,
    cbs: CardCallbacks,
) -> View {
    let Some((header_sig, blocks_sig, footer_sig, meta_sig, _state_sig, _form_rev_sig)) =
        session.root_signals(view_id)
    else {
        return view();
    };

    let ctx = interaction::ViewCtx {
        session: session.clone(),
        view_id,
        source_text: source_fallback,
        pinned,
        cbs,
    };

    let has_src = computed(move || {
        meta_sig
            .get()
            .source
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    });
    let has_header = computed(move || header_sig.get().is_some());
    let has_footer = computed(move || footer_sig.get().is_some());

    let ctx_hdr = ctx.clone();
    let ctx_blk = ctx.clone();
    let ctx_ftr = ctx.clone();

    let blocks_view = view()
        .w_full()
        .min_w(px(0.0))
        .gap(px(8.0))
        .pb(px(4.0))
        .child(each(
            blocks_sig,
            |k| *k,
            move |k_sig, _idx_sig| render_node_by_key(k_sig.get_untracked(), &ctx_blk, false, None),
        ));

    let blocks_el: AnyElement = match height_mode {
        CardHeightMode::MaxHeight(_) => scroll()
            .test_id("card-blocks-scroll")
            .w_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex_shrink_1()
            .child(blocks_view)
            .into_element(),
        CardHeightMode::FillParent => scroll()
            .test_id("card-blocks-scroll")
            .w_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex_1()
            .child(blocks_view)
            .into_element(),
        CardHeightMode::Unbounded => blocks_view.into_element(),
    };

    let mut page = view()
        .w_full()
        .min_w(px(0.0))
        .gap(px(8.0))
        .style_with(move |s| {
            if session.top_view_id_sig.get() == view_id {
                s
            } else {
                s.hidden()
            }
        })
        .child(when(
            move || has_src.get(),
            move || {
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_shrink_0()
                    .px(px(2.0))
                    .child(dynamic(move || {
                        let Some(src) = meta_sig.get().source.filter(|s| !s.trim().is_empty())
                        else {
                            return view().into_element();
                        };
                        text(SharedString::from(src))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_primary)
                            .number_of_lines(2)
                            .into_element()
                    }))
            },
        ))
        .child(when(
            move || has_header.get(),
            move || {
                let c_h = ctx_hdr.clone();
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_shrink_0()
                    .child(dynamic(move || {
                        let Some(hk) = header_sig.get() else {
                            return view().into_element();
                        };
                        render_node_by_key(hk, &c_h, false, None).into_element()
                    }))
            },
        ))
        .child(blocks_el)
        .child(when(
            move || has_footer.get(),
            move || {
                let c_f = ctx_ftr.clone();
                view()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_shrink_0()
                    .child(dynamic(move || {
                        let Some(fk) = footer_sig.get() else {
                            return view().into_element();
                        };
                        render_node_by_key(fk, &c_f, false, None).into_element()
                    }))
            },
        ));
    match height_mode {
        CardHeightMode::MaxHeight(mh) => {
            page = page.flex_shrink_1().min_h(px(0.0)).max_h(px(mh));
        }
        CardHeightMode::FillParent => {
            page = page.flex_1().min_h(px(0.0));
        }
        CardHeightMode::Unbounded => {}
    }
    page
}

fn render_card_session_inner(
    session: CardSessionHandle,
    source_text: String,
    pinned: bool,
    height_mode: CardHeightMode,
    cbs: CardCallbacks,
) -> View {
    session.set_on_close(Rc::clone(&cbs.on_close));

    let root_ctx_keys = interaction::ViewCtx {
        session: session.clone(),
        view_id: session.top_view_id(),
        source_text: source_text.clone(),
        pinned,
        cbs: cbs.clone(),
    };
    let s_stack = session.clone();
    let s_toast = session.clone();
    let s_confirm = session.clone();

    let mut root = view()
        .relative()
        .w_full()
        .min_w(px(0.0))
        .focusable(true)
        .child(interaction::mount_card_keybindings(root_ctx_keys))
        .child(each(
            session.stack_view_ids_sig,
            |pair| *pair,
            move |pair_sig, _idx_sig| {
                render_single_view(
                    s_stack.clone(),
                    pair_sig.get_untracked().1,
                    source_text.clone(),
                    pinned,
                    height_mode,
                    cbs.clone(),
                )
            },
        ))
        .child(interaction::render_toast_overlay(s_toast))
        .child(interaction::render_confirm_overlay(s_confirm));

    match height_mode {
        CardHeightMode::MaxHeight(mh) => {
            root = root.flex_shrink_1().min_h(px(0.0)).max_h(px(mh));
        }
        CardHeightMode::FillParent => {
            root = root.flex_1().min_h(px(0.0));
        }
        CardHeightMode::Unbounded => {}
    }
    root
}

/// Renders a live multi-view `CardSessionHandle` with keyed `each()` containers,
/// `ViewStack` preservation, 7-level IME/keyboard priority handling, native `Toast`
/// pill overlay, and native `Confirm` modal overlay.
pub fn render_card_session(
    session: CardSessionHandle,
    source_text: String,
    pinned: bool,
    max_body_h: Option<f32>,
    cbs: CardCallbacks,
) -> View {
    let mode = max_body_h.map_or(CardHeightMode::Unbounded, CardHeightMode::MaxHeight);
    render_card_session_inner(session, source_text, pinned, mode, cbs)
}

/// Renders a live multi-view `CardSessionHandle` filling its parent's remaining
/// height with a scrollable `blocks` viewport (`card-blocks-scroll`) and pinned
/// header/footer slots (used for detached resizable windows).
pub fn render_card_session_fill(
    session: CardSessionHandle,
    source_text: String,
    pinned: bool,
    cbs: CardCallbacks,
) -> View {
    render_card_session_inner(
        session,
        source_text,
        pinned,
        CardHeightMode::FillParent,
        cbs,
    )
}

/// Legacy compatibility wrapper rendering a `Signal<ResultCardDoc>` through the
/// keyed `CardSessionHandle` renderer.
pub fn render_card_view_scrollable(
    doc_sig: Signal<ResultCardDoc>,
    source_text: String,
    pinned: bool,
    max_body_h: Option<f32>,
    cbs: CardCallbacks,
) -> View {
    let initial = doc_sig.get_untracked();
    let session = CardSessionHandle::new(WindowId(0), initial);
    let seen_doc = stored(doc_sig.get_untracked());
    let sess_sync = session.clone();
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
            sess_sync.sync_top_doc_preserving_identity(next);
        }
    });
    render_card_session(session, source_text, pinned, max_body_h, cbs)
}

/// Legacy compatibility wrapper rendering a `Signal<ResultCardDoc>` without outer scroll cap.
pub fn render_card_view(
    doc_sig: Signal<ResultCardDoc>,
    source_text: String,
    pinned: bool,
    cbs: CardCallbacks,
) -> View {
    render_card_view_scrollable(doc_sig, source_text, pinned, None, cbs)
}
