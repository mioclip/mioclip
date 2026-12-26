//! Reactive bridge between the pure-Rust `UiSession`/`UiModel` and NSH per-node
//! Signals, keyed `each()` containers, `ElementRef` registry, `ViewStack`,
//! `Toast` overlay, and `Confirm` modal.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use mioclip_exec::ui::{
    ApplyResult, CardActionSpec, CardNode, ConfirmSpec, EnvelopeOutcome, NodeKey, ResultCardDoc,
    ToastSpec, UiEnvelope, UiModel, UiModelEffect, UiSession, ViewId, ViewMeta, WindowId,
};
use nsh_core::prelude::*;
use serde_json::Value;

pub(crate) type ViewRootSignals = (
    Signal<Option<NodeKey>>,
    Signal<Vec<NodeKey>>,
    Signal<Option<NodeKey>>,
    Signal<ViewMeta>,
    Signal<Value>,
    Signal<u64>,
);

/// Pending native confirmation dialog triggered by `ActionSpec.confirm`.
#[derive(Clone)]
pub(crate) struct PendingConfirm {
    pub view_id: ViewId,
    pub generation: u64,
    pub spec: ConfirmSpec,
    pub on_confirm: Rc<dyn Fn()>,
}

impl PartialEq for PendingConfirm {
    fn eq(&self, other: &Self) -> bool {
        self.view_id == other.view_id
            && self.generation == other.generation
            && self.spec == other.spec
            && Rc::ptr_eq(&self.on_confirm, &other.on_confirm)
    }
}

/// Per-view NSH signal table backing keyed `each()` rendering without rebuilding
/// unchanged sibling native views.
pub(crate) struct ViewRenderSignals {
    pub node_sigs: HashMap<NodeKey, Signal<CardNode>>,
    pub children_sigs: HashMap<NodeKey, Signal<Vec<NodeKey>>>,
    pub tab_children_sigs: HashMap<(NodeKey, usize), Signal<Vec<NodeKey>>>,
    pub root_header_sig: Signal<Option<NodeKey>>,
    pub root_blocks_sig: Signal<Vec<NodeKey>>,
    pub root_footer_sig: Signal<Option<NodeKey>>,
    pub meta_sig: Signal<ViewMeta>,
    pub state_sig: Signal<Value>,
    pub form_rev_sig: Signal<u64>,
    pub collapsed_sigs: HashMap<NodeKey, Signal<bool>>,
    pub active_tab_sigs: HashMap<NodeKey, Signal<usize>>,
    pub active_list_key_sigs: HashMap<NodeKey, Signal<Option<NodeKey>>>,
    pub ext_value_rev_sigs: HashMap<NodeKey, Signal<u64>>,
    pub elem_refs: HashMap<NodeKey, ElementRef>,
    pub scroll_at_bottom: HashMap<NodeKey, bool>,
    pub focused_node: Option<NodeKey>,
    pub focused_is_input: bool,
    pub focused_is_multiline: bool,
}

impl ViewRenderSignals {
    pub fn from_model(model: &UiModel) -> Self {
        let mut s = Self {
            node_sigs: HashMap::new(),
            children_sigs: HashMap::new(),
            tab_children_sigs: HashMap::new(),
            root_header_sig: signal(model.root_header),
            root_blocks_sig: signal(model.root_blocks.clone()),
            root_footer_sig: signal(model.root_footer),
            meta_sig: signal(model.meta.clone()),
            state_sig: signal(model.state.clone()),
            form_rev_sig: signal(0),
            collapsed_sigs: HashMap::new(),
            active_tab_sigs: HashMap::new(),
            active_list_key_sigs: HashMap::new(),
            ext_value_rev_sigs: HashMap::new(),
            elem_refs: HashMap::new(),
            scroll_at_bottom: HashMap::new(),
            focused_node: None,
            focused_is_input: false,
            focused_is_multiline: false,
        };
        for (&k, node) in &model.nodes {
            s.ensure_node_signals(k, node, model);
        }
        s
    }

    pub fn ensure_node_signals(&mut self, k: NodeKey, node: &CardNode, model: &UiModel) {
        self.node_sigs
            .entry(k)
            .or_insert_with(|| signal(node.clone()));
        if let Some(ch) = model.children.get(&k) {
            self.children_sigs
                .entry(k)
                .or_insert_with(|| signal(ch.clone()));
        }
        if matches!(node, CardNode::Tabs { tabs, .. } if !tabs.is_empty()) {
            let tab_len = match node {
                CardNode::Tabs { tabs, .. } => tabs.len(),
                _ => 0,
            };
            for idx in 0..tab_len {
                let ch = model
                    .tab_children
                    .get(&(k, idx))
                    .cloned()
                    .unwrap_or_default();
                self.tab_children_sigs
                    .entry((k, idx))
                    .or_insert_with(|| signal(ch));
            }
            let active = model.active_tab.get(&k).copied().unwrap_or(0);
            self.active_tab_sigs
                .entry(k)
                .or_insert_with(|| signal(active));
        }
        if let CardNode::Group { collapsed, .. } = node {
            let val = model.collapsed.get(&k).copied().unwrap_or(*collapsed);
            self.collapsed_sigs.entry(k).or_insert_with(|| signal(val));
        }
        if matches!(
            node,
            CardNode::Scroll {
                keyboard_nav: true,
                ..
            } | CardNode::Col {
                keyboard_nav: true,
                ..
            }
        ) {
            let active = model.active_list_key.get(&k).copied().flatten();
            self.active_list_key_sigs
                .entry(k)
                .or_insert_with(|| signal(active));
        }
        if matches!(
            node,
            CardNode::Input { .. }
                | CardNode::Select { .. }
                | CardNode::Toggle { .. }
                | CardNode::Tabs { .. }
        ) {
            let rev = model.external_value_revs.get(&k).copied().unwrap_or(0);
            self.ext_value_rev_sigs
                .entry(k)
                .or_insert_with(|| signal(rev));
        }
        if matches!(node, CardNode::Scroll { .. }) {
            self.scroll_at_bottom.entry(k).or_insert(true);
        }
    }

    pub fn elem_ref(&mut self, k: NodeKey) -> ElementRef {
        *self.elem_refs.entry(k).or_insert_with(element_ref)
    }

    pub fn drop_detached(&mut self, detached: &[NodeKey]) {
        for &k in detached {
            self.node_sigs.remove(&k);
            self.children_sigs.remove(&k);
            self.tab_children_sigs.retain(|(tk, _), _| *tk != k);
            self.collapsed_sigs.remove(&k);
            self.active_tab_sigs.remove(&k);
            self.active_list_key_sigs.remove(&k);
            self.ext_value_rev_sigs.remove(&k);
            self.elem_refs.remove(&k);
            self.scroll_at_bottom.remove(&k);
            if self.focused_node == Some(k) {
                self.focused_node = None;
                self.focused_is_input = false;
                self.focused_is_multiline = false;
            }
        }
    }
}

struct SessionInner {
    pub session: UiSession,
    pub views: HashMap<ViewId, ViewRenderSignals>,
    pub owner: Owner,
    pub toast_gen: u64,
    pub session_epoch: u64,
    pub on_close: Option<Rc<dyn Fn()>>,
}

/// Cheaply cloneable reactive handle owning a window's `UiSession` and per-view NSH signals.
#[derive(Clone)]
pub struct CardSessionHandle {
    inner: Rc<RefCell<SessionInner>>,
    pub stack_view_ids_sig: Signal<Vec<(u64, ViewId)>>,
    pub top_view_id_sig: Signal<ViewId>,
    pub top_meta_sig: Signal<ViewMeta>,
    pub stack_depth_sig: Signal<usize>,
    pub toast_sig: Signal<Option<ToastSpec>>,
    pub(crate) confirm_sig: Signal<Option<PendingConfirm>>,
}

impl PartialEq for CardSessionHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

impl CardSessionHandle {
    pub fn new(window_id: WindowId, initial_doc: ResultCardDoc) -> Self {
        let owner = Owner::current();
        let session = UiSession::new(window_id, initial_doc)
            .unwrap_or_else(|_| UiSession::new(window_id, ResultCardDoc::default()).unwrap());
        let root_view = session.top().unwrap();
        let root_id = root_view.id;
        let root_meta = root_view.model.meta.clone();
        let root_signals = owner.run(|| ViewRenderSignals::from_model(&root_view.model));
        let mut views = HashMap::new();
        views.insert(root_id, root_signals);
        let stack_view_ids_sig = owner.run(|| signal(vec![(1_u64, root_id)]));
        let top_view_id_sig = owner.run(|| signal(root_id));
        let top_meta_sig = owner.run(|| signal(root_meta));
        let stack_depth_sig = owner.run(|| signal(1usize));
        let toast_sig = owner.run(|| signal(None::<ToastSpec>));
        let confirm_sig = owner.run(|| signal(None::<PendingConfirm>));
        Self {
            inner: Rc::new(RefCell::new(SessionInner {
                session,
                views,
                owner,
                toast_gen: 0,
                session_epoch: 1,
                on_close: None,
            })),
            stack_view_ids_sig,
            top_view_id_sig,
            top_meta_sig,
            stack_depth_sig,
            toast_sig,
            confirm_sig,
        }
    }

    pub fn set_on_close(&self, cb: Rc<dyn Fn()>) {
        self.inner.borrow_mut().on_close = Some(cb);
    }

    pub fn owner(&self) -> Owner {
        self.inner.borrow().owner
    }

    pub fn window_id(&self) -> WindowId {
        self.inner.borrow().session.window_id
    }

    pub fn top_view_id(&self) -> ViewId {
        self.inner
            .borrow()
            .session
            .top()
            .map(|v| v.id)
            .unwrap_or(ViewId(1))
    }

    pub fn top_generation(&self) -> u64 {
        self.inner
            .borrow()
            .session
            .top()
            .map(|v| v.generation)
            .unwrap_or(1)
    }

    pub fn top_doc_snapshot(&self) -> ResultCardDoc {
        self.inner
            .borrow()
            .session
            .top()
            .map(|v| v.model.to_doc())
            .unwrap_or_default()
    }

    pub fn top_meta_snapshot(&self) -> ViewMeta {
        self.inner
            .borrow()
            .session
            .top()
            .map(|v| v.model.meta.clone())
            .unwrap_or_default()
    }

    pub fn ensure_execution_registered(
        &self,
        exec_id: mioclip_exec::ui::ExecutionId,
        view_id: ViewId,
        generation: u64,
    ) {
        self.inner
            .borrow_mut()
            .session
            .executions
            .ensure_registered(exec_id, view_id, generation);
    }

    /// Applies a typed `UiEnvelope` synchronously to `UiSession`, flushes only dirty
    /// NSH signals, and executes post-commit side effects (`Toast`, `Focus`, `ScrollTo`, `Close`).
    pub fn apply_envelope(&self, env: UiEnvelope) {
        let mut node_sets: Vec<(Signal<CardNode>, CardNode)> = Vec::new();
        let mut bool_sets: Vec<(Signal<bool>, bool)> = Vec::new();
        let mut usize_sets: Vec<(Signal<usize>, usize)> = Vec::new();
        let mut u64_sets: Vec<(Signal<u64>, u64)> = Vec::new();
        let mut vec_key_sets: Vec<(Signal<Vec<NodeKey>>, Vec<NodeKey>)> = Vec::new();
        let mut opt_key_sets: Vec<(Signal<Option<NodeKey>>, Option<NodeKey>)> = Vec::new();
        let mut meta_set: Option<(Signal<ViewMeta>, ViewMeta)> = None;
        let mut state_set: Option<(Signal<Value>, Value)> = None;
        let mut form_bump: Option<Signal<u64>> = None;

        let (
            effects,
            close_cb,
            auto_scroll_targets,
            blur_targets,
            push_toast,
            stack_ids,
            stack_depth,
            top_id,
            top_meta,
            clear_confirm,
        ) = {
            let mut inner = self.inner.borrow_mut();
            inner.session.ensure_execution_for_envelope(&env);
            let outcome = inner.session.apply_envelope(env);
            let EnvelopeOutcome::Applied {
                view_id,
                result,
                pushed_view,
                popped_view,
                replaced_parent_view,
                replaced_parent_result,
                closed,
                ..
            } = outcome
            else {
                return;
            };
            let clear_confirm = result.root_replaced
                || popped_view.is_some()
                || replaced_parent_view.is_some()
                || closed;

            let mut auto_scroll_targets = Vec::new();
            let mut blur_targets = Vec::new();

            // Capture owner and split struct borrow for disjoint access to `session` & `views`.
            let inner_ref = &mut *inner;
            let owner = inner_ref.owner;
            if let Some(view_inst) = inner_ref.session.view_by_id(view_id) {
                let model = &view_inst.model;
                if let Some(vsigs) = inner_ref.views.get_mut(&view_id) {
                    if result.root_replaced {
                        vsigs.drop_detached(&result.detached_keys);
                        owner.run(|| {
                            for (&k, node) in &model.nodes {
                                vsigs.ensure_node_signals(k, node, model);
                                if let Some(sig) = vsigs.node_sigs.get(&k) {
                                    node_sets.push((*sig, node.clone()));
                                }
                            }
                        });
                        opt_key_sets.push((vsigs.root_header_sig, model.root_header));
                        vec_key_sets.push((vsigs.root_blocks_sig, model.root_blocks.clone()));
                        opt_key_sets.push((vsigs.root_footer_sig, model.root_footer));
                        for (&ck, &sig) in &vsigs.active_list_key_sigs {
                            let val = model.active_list_key.get(&ck).copied().flatten();
                            opt_key_sets.push((sig, val));
                        }
                    } else {
                        vsigs.drop_detached(&result.detached_keys);
                        owner.run(|| {
                            for &k in &result.attached_keys {
                                if let Some(node) = model.nodes.get(&k) {
                                    vsigs.ensure_node_signals(k, node, model);
                                }
                            }
                        });
                        for &k in &result.dirty_nodes {
                            if let (Some(node), Some(sig)) =
                                (model.nodes.get(&k), vsigs.node_sigs.get(&k))
                            {
                                node_sets.push((*sig, node.clone()));
                            }
                            if let (Some(&c), Some(sig)) =
                                (model.collapsed.get(&k), vsigs.collapsed_sigs.get(&k))
                            {
                                bool_sets.push((*sig, c));
                            }
                            if let (Some(&t), Some(sig)) =
                                (model.active_tab.get(&k), vsigs.active_tab_sigs.get(&k))
                            {
                                usize_sets.push((*sig, t));
                            }
                        }
                        for &k in &result.external_value_keys {
                            if let (Some(&rev), Some(sig)) = (
                                model.external_value_revs.get(&k),
                                vsigs.ext_value_rev_sigs.get(&k),
                            ) {
                                u64_sets.push((*sig, rev));
                            }
                        }
                        for &ck in &result.dirty_containers {
                            if let (Some(list), Some(sig)) =
                                (model.children.get(&ck), vsigs.children_sigs.get(&ck))
                            {
                                vec_key_sets.push((*sig, list.clone()));
                            }
                            if let Some(&active_sig) = vsigs.active_list_key_sigs.get(&ck) {
                                let val = model.active_list_key.get(&ck).copied().flatten();
                                opt_key_sets.push((active_sig, val));
                            }
                        }
                        for &(tk, tidx) in &result.dirty_tab_panels {
                            if let (Some(list), Some(sig)) = (
                                model.tab_children.get(&(tk, tidx)),
                                vsigs.tab_children_sigs.get(&(tk, tidx)),
                            ) {
                                vec_key_sets.push((*sig, list.clone()));
                            }
                        }
                    }
                    if result.meta_dirty {
                        meta_set = Some((vsigs.meta_sig, model.meta.clone()));
                    }
                    if result.state_dirty {
                        state_set = Some((vsigs.state_sig, model.state.clone()));
                    }
                    if result.form_dirty {
                        form_bump = Some(vsigs.form_rev_sig);
                    }

                    // Check if any newly hidden node currently holds focus (or contains it).
                    if let Some(fk) = vsigs.focused_node {
                        let should_blur = result
                            .hidden_keys
                            .iter()
                            .any(|&hk| model.is_same_or_descendant(hk, fk));
                        if should_blur && let Some(r) = vsigs.elem_refs.get(&fk) {
                            blur_targets.push(*r);
                        }
                    }

                    // Check autoScrollBottom targets.
                    for &sk in &result.appended_scrolls {
                        let enabled = matches!(
                            model.nodes.get(&sk),
                            Some(CardNode::Scroll {
                                auto_scroll_bottom: true,
                                ..
                            })
                        );
                        let at_bottom = vsigs.scroll_at_bottom.get(&sk).copied().unwrap_or(true);
                        if enabled
                            && at_bottom
                            && let Some(r) = vsigs.elem_refs.get(&sk)
                        {
                            auto_scroll_targets.push(*r);
                        }
                    }
                }
            }

            if let Some(new_vid) = pushed_view
                && let Some(new_v) = inner.session.view_by_id(new_vid)
            {
                let vsigs = inner
                    .owner
                    .run(|| ViewRenderSignals::from_model(&new_v.model));
                inner.views.insert(new_vid, vsigs);
            }
            if let Some(pop_vid) = popped_view {
                inner.views.remove(&pop_vid);
            }
            if let Some(pvid) = replaced_parent_view {
                let inner_ref = &mut *inner;
                let owner = inner_ref.owner;
                if let Some(parent_inst) = inner_ref.session.view_by_id(pvid) {
                    let pmodel = &parent_inst.model;
                    if let Some(pvsigs) = inner_ref.views.get_mut(&pvid) {
                        if let Some(p_res) = &replaced_parent_result {
                            pvsigs.drop_detached(&p_res.detached_keys);
                        }
                        owner.run(|| {
                            for (&k, node) in &pmodel.nodes {
                                pvsigs.ensure_node_signals(k, node, pmodel);
                                if let Some(sig) = pvsigs.node_sigs.get(&k) {
                                    node_sets.push((*sig, node.clone()));
                                }
                            }
                        });
                        for (&k, &c) in &pmodel.collapsed {
                            if let Some(sig) = pvsigs.collapsed_sigs.get(&k) {
                                bool_sets.push((*sig, c));
                            }
                        }
                        for (&k, &t) in &pmodel.active_tab {
                            if let Some(sig) = pvsigs.active_tab_sigs.get(&k) {
                                usize_sets.push((*sig, t));
                            }
                        }
                        for (&k, list) in &pmodel.children {
                            if let Some(sig) = pvsigs.children_sigs.get(&k) {
                                vec_key_sets.push((*sig, list.clone()));
                            }
                        }
                        for (&tk, list) in &pmodel.tab_children {
                            if let Some(sig) = pvsigs.tab_children_sigs.get(&tk) {
                                vec_key_sets.push((*sig, list.clone()));
                            }
                        }
                        opt_key_sets.push((pvsigs.root_header_sig, pmodel.root_header));
                        vec_key_sets.push((pvsigs.root_blocks_sig, pmodel.root_blocks.clone()));
                        opt_key_sets.push((pvsigs.root_footer_sig, pmodel.root_footer));
                        meta_set = Some((pvsigs.meta_sig, pmodel.meta.clone()));
                        state_set = Some((pvsigs.state_sig, pmodel.state.clone()));
                        form_bump = Some(pvsigs.form_rev_sig);
                    }
                }
            }

            let epoch = inner.session_epoch;
            let ids: Vec<(u64, ViewId)> =
                inner.session.stack.iter().map(|v| (epoch, v.id)).collect();
            let depth = ids.len();
            let top_id = inner.session.top().map(|t| t.id);
            let top_meta = inner.session.top().map(|t| t.model.meta.clone());

            let close_cb = if closed { inner.on_close.clone() } else { None };
            let mut toast_to_show = None;
            let mut focus_scroll = Vec::new();
            for eff in result.effects {
                match eff {
                    UiModelEffect::Toast(t) => toast_to_show = Some(t),
                    UiModelEffect::Focus { key, .. } => {
                        if let Some(r) = inner
                            .views
                            .get(&view_id)
                            .and_then(|v| v.elem_refs.get(&key))
                        {
                            focus_scroll.push((Some(*r), None));
                        }
                    }
                    UiModelEffect::ScrollTo { key, to, .. } => {
                        if let Some(r) = inner
                            .views
                            .get(&view_id)
                            .and_then(|v| v.elem_refs.get(&key))
                        {
                            focus_scroll.push((None, Some((*r, to))));
                        }
                    }
                    _ => {}
                }
            }
            (
                focus_scroll,
                close_cb,
                auto_scroll_targets,
                blur_targets,
                toast_to_show,
                ids,
                depth,
                top_id,
                top_meta,
                clear_confirm,
            )
        };

        // Apply all reactive signal writes strictly AFTER dropping `self.inner.borrow_mut()`
        // so synchronous NSH observers (`each`, `dynamic`, `style_with`) can safely borrow `self.inner`.
        for (sig, val) in node_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in bool_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in usize_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in u64_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in opt_key_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in vec_key_sets {
            let _ = sig.try_set(val);
        }
        if let Some((sig, val)) = meta_set {
            let _ = sig.try_set(val);
        }
        if let Some((sig, val)) = state_set {
            let _ = sig.try_set(val);
        }
        if let Some(sig) = form_bump
            && let Some(cur) = untracked(|| sig.try_get())
        {
            let _ = sig.try_set(cur.wrapping_add(1));
        }
        let _ = self.stack_view_ids_sig.try_set(stack_ids);
        let _ = self.stack_depth_sig.try_set(stack_depth);
        if let Some(id) = top_id {
            let _ = self.top_view_id_sig.try_set(id);
        }
        if let Some(meta) = top_meta {
            let _ = self.top_meta_sig.try_set(meta);
        }
        if clear_confirm {
            let _ = self.confirm_sig.try_set(None);
        }

        for r in blur_targets {
            r.blur();
        }
        for r in auto_scroll_targets {
            r.scroll_to_end(false);
        }
        for (focus_opt, scroll_opt) in effects {
            if let Some(r) = focus_opt {
                r.focus();
            }
            if let Some((r, to)) = scroll_opt {
                if to == "top" {
                    r.scroll_to(point(px(0.0), px(0.0)), false);
                } else {
                    r.scroll_to_end(false);
                }
            }
        }
        if let Some(t) = push_toast {
            self.show_toast(t);
        }
        if let Some(cb) = close_cb {
            cb();
        }
    }

    /// Resets the session to a brand-new `window_id` and root document, clearing
    /// any previous `ViewStack`, toast, and confirm modal so incoming `UiEnvelope`s
    /// match the active bubble's exact `WindowId`.
    pub fn reset_for_window(&self, window_id: WindowId, doc: ResultCardDoc) {
        let (epoch, root_id, root_meta) = {
            let mut inner = self.inner.borrow_mut();
            // Keep protocol root view ALWAYS at ViewId(1) so backend initial live updates match,
            // while bumping `session_epoch` so NSH `each()` cleanly remounts the view tree.
            let next_session = UiSession::new(window_id, doc)
                .unwrap_or_else(|_| UiSession::new(window_id, ResultCardDoc::default()).unwrap());
            let root_view = next_session.top().unwrap();
            let root_id = root_view.id;
            let root_meta = root_view.model.meta.clone();
            let root_signals = inner
                .owner
                .run(|| ViewRenderSignals::from_model(&root_view.model));
            inner.session_epoch = inner.session_epoch.saturating_add(1);
            let epoch = inner.session_epoch;
            inner.session = next_session;
            inner.views.clear();
            inner.views.insert(root_id, root_signals);
            inner.toast_gen += 1;
            (epoch, root_id, root_meta)
        };
        let _ = self.stack_view_ids_sig.try_set(vec![(epoch, root_id)]);
        let _ = self.top_view_id_sig.try_set(root_id);
        let _ = self.top_meta_sig.try_set(root_meta);
        let _ = self.stack_depth_sig.try_set(1);
        let _ = self.toast_sig.try_set(None);
        let _ = self.confirm_sig.try_set(None);
    }

    /// Syncs a legacy `Signal<ResultCardDoc>` update into the current top view
    /// *in place* when root shape matches, preserving focused inputs, selection,
    /// and collapsed siblings. Falls back to `replace_top_doc` if root shape changed.
    pub fn sync_top_doc_preserving_identity(&self, doc: ResultCardDoc) {
        let mut node_sets = Vec::new();
        let mut bool_sets = Vec::new();
        let mut usize_sets = Vec::new();
        let mut u64_sets = Vec::new();
        let mut opt_key_sets = Vec::new();
        let mut vec_key_sets = Vec::new();
        let mut meta_set = None;
        let mut top_meta_set = None;
        let mut state_set = None;
        let mut form_bump = None;
        {
            let mut inner = self.inner.borrow_mut();
            let inner_ref = &mut *inner;
            let Some(top) = inner_ref.session.top_mut() else {
                return;
            };
            let vid = top.id;
            let Some(res) = top.model.sync_from_doc_in_place(&doc) else {
                drop(inner);
                self.replace_top_doc(doc);
                return;
            };
            let model = &top.model;
            let owner = inner_ref.owner;
            if let Some(vsigs) = inner_ref.views.get_mut(&vid) {
                vsigs.drop_detached(&res.detached_keys);
                owner.run(|| {
                    for &k in &res.attached_keys {
                        if let Some(node) = model.nodes.get(&k) {
                            vsigs.ensure_node_signals(k, node, model);
                        }
                    }
                });
                for &k in &res.dirty_nodes {
                    if let (Some(node), Some(sig)) = (model.nodes.get(&k), vsigs.node_sigs.get(&k))
                    {
                        node_sets.push((*sig, node.clone()));
                    }
                    if let (Some(&c), Some(sig)) =
                        (model.collapsed.get(&k), vsigs.collapsed_sigs.get(&k))
                    {
                        bool_sets.push((*sig, c));
                    }
                    if let (Some(&t), Some(sig)) =
                        (model.active_tab.get(&k), vsigs.active_tab_sigs.get(&k))
                    {
                        usize_sets.push((*sig, t));
                    }
                }
                for &k in &res.external_value_keys {
                    if let (Some(&rev), Some(sig)) = (
                        model.external_value_revs.get(&k),
                        vsigs.ext_value_rev_sigs.get(&k),
                    ) {
                        u64_sets.push((*sig, rev));
                    }
                }
                for &ck in &res.dirty_containers {
                    if let (Some(list), Some(sig)) =
                        (model.children.get(&ck), vsigs.children_sigs.get(&ck))
                    {
                        vec_key_sets.push((*sig, list.clone()));
                    }
                    if let Some(&active_sig) = vsigs.active_list_key_sigs.get(&ck) {
                        let val = model.active_list_key.get(&ck).copied().flatten();
                        opt_key_sets.push((active_sig, val));
                    }
                }
                for &(tk, tidx) in &res.dirty_tab_panels {
                    if let (Some(list), Some(sig)) = (
                        model.tab_children.get(&(tk, tidx)),
                        vsigs.tab_children_sigs.get(&(tk, tidx)),
                    ) {
                        vec_key_sets.push((*sig, list.clone()));
                    }
                }
                if res.meta_dirty {
                    meta_set = Some((vsigs.meta_sig, model.meta.clone()));
                    top_meta_set = Some(model.meta.clone());
                }
                if res.state_dirty {
                    state_set = Some((vsigs.state_sig, model.state.clone()));
                }
                if res.form_dirty {
                    form_bump = Some(vsigs.form_rev_sig);
                }
            }
        }
        for (sig, val) in node_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in bool_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in usize_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in u64_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in vec_key_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in opt_key_sets {
            let _ = sig.try_set(val);
        }
        if let Some((sig, val)) = meta_set {
            let _ = sig.try_set(val);
        }
        if let Some(meta) = top_meta_set {
            let _ = self.top_meta_sig.try_set(meta);
        }
        if let Some((sig, val)) = state_set {
            let _ = sig.try_set(val);
        }
        if let Some(sig) = form_bump
            && let Some(cur) = untracked(|| sig.try_get())
        {
            let _ = sig.try_set(cur.wrapping_add(1));
        }
    }

    /// Replaces the current top view document directly (used by legacy `Signal<ResultCardDoc>` wrappers)
    /// without allocating an `ExecutionId` that could collide with `MODEL.next_exec_id`.
    pub fn replace_top_doc(&self, doc: ResultCardDoc) {
        let mut node_sets = Vec::new();
        let mut opt_key_sets: Vec<(Signal<Option<NodeKey>>, Option<NodeKey>)> = Vec::new();
        let mut vec_key_sets = Vec::new();
        let mut meta_set = None;
        let mut top_meta_set = None;
        let mut state_set = None;
        let mut form_bump = None;
        {
            let mut inner = self.inner.borrow_mut();
            let Ok((vid, res)) = inner.session.replace_top_local(doc) else {
                return;
            };
            let inner_ref = &mut *inner;
            let owner = inner_ref.owner;
            if let Some(view_inst) = inner_ref.session.view_by_id(vid) {
                let model = &view_inst.model;
                if let Some(vsigs) = inner_ref.views.get_mut(&vid) {
                    vsigs.drop_detached(&res.detached_keys);
                    owner.run(|| {
                        for (&k, node) in &model.nodes {
                            vsigs.ensure_node_signals(k, node, model);
                            if let Some(sig) = vsigs.node_sigs.get(&k) {
                                node_sets.push((*sig, node.clone()));
                            }
                        }
                    });
                    opt_key_sets.push((vsigs.root_header_sig, model.root_header));
                    vec_key_sets.push((vsigs.root_blocks_sig, model.root_blocks.clone()));
                    opt_key_sets.push((vsigs.root_footer_sig, model.root_footer));
                    for (&ck, &sig) in &vsigs.active_list_key_sigs {
                        let val = model.active_list_key.get(&ck).copied().flatten();
                        opt_key_sets.push((sig, val));
                    }
                    if res.meta_dirty {
                        meta_set = Some((vsigs.meta_sig, model.meta.clone()));
                        top_meta_set = Some(model.meta.clone());
                    }
                    if res.state_dirty {
                        state_set = Some((vsigs.state_sig, model.state.clone()));
                    }
                    if res.form_dirty {
                        form_bump = Some(vsigs.form_rev_sig);
                    }
                }
            }
        }
        let _ = self.confirm_sig.try_set(None);
        for (sig, val) in node_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in opt_key_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in vec_key_sets {
            let _ = sig.try_set(val);
        }
        if let Some((sig, val)) = meta_set {
            let _ = sig.try_set(val);
        }
        if let Some(meta) = top_meta_set {
            let _ = self.top_meta_sig.try_set(meta);
        }
        if let Some((sig, val)) = state_set {
            let _ = sig.try_set(val);
        }
        if let Some(sig) = form_bump
            && let Some(cur) = untracked(|| sig.try_get())
        {
            let _ = sig.try_set(cur.wrapping_add(1));
        }
    }

    /// Pops the top view from the navigation stack (user back button / `Esc`).
    pub fn pop_view_user(&self) -> bool {
        let Some((ids, depth, top_pair)) = ({
            let mut inner = self.inner.borrow_mut();
            if let Some(pop_vid) = inner.session.pop_view_user() {
                inner.views.remove(&pop_vid);
                let epoch = inner.session_epoch;
                let ids: Vec<(u64, ViewId)> =
                    inner.session.stack.iter().map(|v| (epoch, v.id)).collect();
                let depth = ids.len();
                let top_pair = inner
                    .session
                    .top()
                    .map(|top| (top.id, top.model.meta.clone()));
                Some((ids, depth, top_pair))
            } else {
                None
            }
        }) else {
            return false;
        };
        let _ = self.stack_view_ids_sig.try_set(ids);
        let _ = self.stack_depth_sig.try_set(depth);
        if let Some((top_id, top_meta)) = top_pair {
            let _ = self.top_view_id_sig.try_set(top_id);
            let _ = self.top_meta_sig.try_set(top_meta);
        }
        let _ = self.confirm_sig.try_set(None);
        true
    }

    /// Shows a native toast overlay inside the card container.
    pub fn show_toast(&self, spec: ToastSpec) {
        let ms = spec.duration_ms.unwrap_or(1_800).clamp(800, 10_000) as u64;
        let (tok, owner) = {
            let mut inner = self.inner.borrow_mut();
            inner.toast_gen += 1;
            (inner.toast_gen, inner.owner)
        };
        let _ = self.toast_sig.try_set(Some(spec));
        let handle = self.clone();
        owner.run(|| {
            spawn(async move {
                timer(Duration::from_millis(ms)).await;
                let still_current = handle.inner.borrow().toast_gen == tok;
                if still_current {
                    let _ = handle.toast_sig.try_set(None);
                }
            });
        });
    }

    pub fn open_confirm(
        &self,
        view_id: ViewId,
        generation: u64,
        spec: ConfirmSpec,
        on_confirm: Rc<dyn Fn()>,
    ) {
        let _ = self.confirm_sig.try_set(Some(PendingConfirm {
            view_id,
            generation,
            spec,
            on_confirm,
        }));
    }

    pub fn dismiss_confirm(&self) {
        let _ = self.confirm_sig.try_set(None);
    }

    pub fn confirm_accept(&self) {
        let pending = untracked(|| self.confirm_sig.try_get()).flatten();
        let _ = self.confirm_sig.try_set(None);
        if let Some(p) = pending
            && self.view_generation(p.view_id) == p.generation
        {
            (p.on_confirm)();
        }
    }

    pub fn focus_node(&self, view_id: ViewId, id: &str) {
        let r = {
            let inner = self.inner.borrow();
            inner
                .session
                .view_by_id(view_id)
                .and_then(|v| v.model.id_to_key.get(id).copied())
                .and_then(|key| inner.views.get(&view_id)?.elem_refs.get(&key).cloned())
        };
        if let Some(el) = r {
            el.focus();
        }
    }

    pub fn scroll_node_to(&self, view_id: ViewId, id: &str, to: &str) {
        let r = {
            let inner = self.inner.borrow();
            inner
                .session
                .view_by_id(view_id)
                .and_then(|v| v.model.id_to_key.get(id).copied())
                .and_then(|key| inner.views.get(&view_id)?.elem_refs.get(&key).cloned())
        };
        if let Some(el) = r {
            if to == "top" {
                el.scroll_to(point(px(0.0), px(0.0)), false);
            } else {
                el.scroll_to_end(false);
            }
        }
    }

    // --- Signal & model accessors for renderers ---

    pub fn node_sig(&self, view_id: ViewId, key: NodeKey) -> Option<Signal<CardNode>> {
        self.inner
            .borrow()
            .views
            .get(&view_id)?
            .node_sigs
            .get(&key)
            .copied()
    }

    pub fn node_id(&self, view_id: ViewId, key: NodeKey) -> Option<String> {
        self.inner
            .borrow()
            .session
            .view_by_id(view_id)?
            .model
            .nodes
            .get(&key)?
            .id()
            .map(ToOwned::to_owned)
    }

    /// Reorders a direct child inside `container_key` and updates its reactive
    /// `children_sig` after releasing the `RefCell` borrow.
    pub fn reorder_container_child(
        &self,
        view_id: ViewId,
        container_key: NodeKey,
        from_idx: usize,
        to_idx: usize,
    ) -> Option<(String, Vec<String>)> {
        let (result, ch_sig_update) = {
            let mut inner = self.inner.borrow_mut();
            let v = inner.session.view_by_id_mut(view_id)?;
            let res = v.model.reorder_child(container_key, from_idx, to_idx)?;
            let keys = v.model.children.get(&container_key).cloned();
            let sig = inner
                .views
                .get(&view_id)
                .and_then(|vs| vs.children_sigs.get(&container_key).copied());
            (res, sig.zip(keys))
        };
        if let Some((sig, keys)) = ch_sig_update {
            let _ = sig.try_set(keys);
        }
        Some(result)
    }

    pub fn children_sig(&self, view_id: ViewId, key: NodeKey) -> Option<Signal<Vec<NodeKey>>> {
        self.inner
            .borrow()
            .views
            .get(&view_id)?
            .children_sigs
            .get(&key)
            .copied()
    }

    pub fn tab_children_sig(
        &self,
        view_id: ViewId,
        tabs_key: NodeKey,
        idx: usize,
    ) -> Option<Signal<Vec<NodeKey>>> {
        self.inner
            .borrow()
            .views
            .get(&view_id)?
            .tab_children_sigs
            .get(&(tabs_key, idx))
            .copied()
    }

    pub fn root_signals(&self, view_id: ViewId) -> Option<ViewRootSignals> {
        let inner = self.inner.borrow();
        let vs = inner.views.get(&view_id)?;
        Some((
            vs.root_header_sig,
            vs.root_blocks_sig,
            vs.root_footer_sig,
            vs.meta_sig,
            vs.state_sig,
            vs.form_rev_sig,
        ))
    }

    pub fn collapsed_sig(&self, view_id: ViewId, key: NodeKey) -> Option<Signal<bool>> {
        self.inner
            .borrow()
            .views
            .get(&view_id)?
            .collapsed_sigs
            .get(&key)
            .copied()
    }

    pub fn active_tab_sig(&self, view_id: ViewId, key: NodeKey) -> Option<Signal<usize>> {
        self.inner
            .borrow()
            .views
            .get(&view_id)?
            .active_tab_sigs
            .get(&key)
            .copied()
    }

    pub fn active_list_key_sig(
        &self,
        view_id: ViewId,
        key: NodeKey,
    ) -> Option<Signal<Option<NodeKey>>> {
        self.inner
            .borrow()
            .views
            .get(&view_id)?
            .active_list_key_sigs
            .get(&key)
            .copied()
    }

    pub fn ext_value_rev_sig(&self, view_id: ViewId, key: NodeKey) -> Option<Signal<u64>> {
        self.inner
            .borrow()
            .views
            .get(&view_id)?
            .ext_value_rev_sigs
            .get(&key)
            .copied()
    }

    pub fn elem_ref(&self, view_id: ViewId, key: NodeKey) -> ElementRef {
        let mut inner = self.inner.borrow_mut();
        if let Some(vs) = inner.views.get_mut(&view_id) {
            vs.elem_ref(key)
        } else {
            element_ref()
        }
    }

    pub fn set_scroll_at_bottom(&self, view_id: ViewId, key: NodeKey, at_bottom: bool) {
        if let Some(vs) = self.inner.borrow_mut().views.get_mut(&view_id) {
            vs.scroll_at_bottom.insert(key, at_bottom);
        }
    }

    pub fn set_focused(
        &self,
        view_id: ViewId,
        key: Option<NodeKey>,
        is_input: bool,
        is_multiline: bool,
    ) {
        if let Some(vs) = self.inner.borrow_mut().views.get_mut(&view_id) {
            if key.is_some() {
                vs.focused_node = key;
                vs.focused_is_input = is_input;
                vs.focused_is_multiline = is_multiline;
            } else if vs.focused_node == key || key.is_none() {
                vs.focused_node = None;
                vs.focused_is_input = false;
                vs.focused_is_multiline = false;
            }
        }
    }

    pub fn focused_info(&self, view_id: ViewId) -> (Option<NodeKey>, bool, bool) {
        self.inner
            .borrow()
            .views
            .get(&view_id)
            .map(|vs| {
                (
                    vs.focused_node,
                    vs.focused_is_input,
                    vs.focused_is_multiline,
                )
            })
            .unwrap_or((None, false, false))
    }

    pub fn view_generation(&self, view_id: ViewId) -> u64 {
        self.inner
            .borrow()
            .session
            .view_by_id(view_id)
            .map(|v| v.generation)
            .unwrap_or(1)
    }

    pub fn view_meta_snapshot(&self, view_id: ViewId) -> ViewMeta {
        self.inner
            .borrow()
            .session
            .view_by_id(view_id)
            .map(|v| v.model.meta.clone())
            .unwrap_or_default()
    }

    pub fn view_state_snapshot(&self, view_id: ViewId) -> Value {
        self.inner
            .borrow()
            .session
            .view_by_id(view_id)
            .map(|v| v.model.state.clone())
            .unwrap_or(Value::Null)
    }

    pub fn form_values_snapshot(&self, view_id: ViewId) -> HashMap<String, Value> {
        self.inner
            .borrow()
            .session
            .view_by_id(view_id)
            .map(|v| v.model.form_values_snapshot())
            .unwrap_or_default()
    }

    pub fn form_value_str_opt(&self, view_id: ViewId, id: &str) -> Option<String> {
        self.inner
            .borrow()
            .session
            .view_by_id(view_id)
            .and_then(|v| v.model.form_values.get(id))
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    pub fn form_value_str(&self, view_id: ViewId, id: &str) -> String {
        self.form_value_str_opt(view_id, id).unwrap_or_default()
    }

    pub fn form_value_bool(&self, view_id: ViewId, id: &str) -> bool {
        self.inner
            .borrow()
            .session
            .view_by_id(view_id)
            .and_then(|v| v.model.form_values.get(id))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn set_form_value(&self, view_id: ViewId, id: &str, value: Value) {
        let (rev_sig, ext_sig_rev) = {
            let mut inner = self.inner.borrow_mut();
            let mut ext_out = None;
            if let Some(v) = inner.session.view_by_id_mut(view_id) {
                v.model.set_form_value(id, value);
                if let Some(&key) = v.model.id_to_key.get(id) {
                    let rev = v.model.external_value_revs.entry(key).or_insert(0);
                    *rev = rev.saturating_add(1);
                    let rev_val = *rev;
                    ext_out = inner
                        .views
                        .get(&view_id)
                        .and_then(|vs| vs.ext_value_rev_sigs.get(&key).copied())
                        .map(|s| (s, rev_val));
                }
            }
            (inner.views.get(&view_id).map(|vs| vs.form_rev_sig), ext_out)
        };
        if let Some(sig) = rev_sig
            && let Some(cur) = untracked(|| sig.try_get())
        {
            let _ = sig.try_set(cur.wrapping_add(1));
        }
        if let Some((sig, rev)) = ext_sig_rev {
            let _ = sig.try_set(rev);
        }
    }

    /// Updates a form value originating from local user typing inside `CardNode::Input`,
    /// bumping only `form_rev_sig` so `ext_value_rev_sigs` stays reserved for external updates.
    pub fn set_form_value_local(&self, view_id: ViewId, id: &str, value: Value) {
        let rev_sig = {
            let mut inner = self.inner.borrow_mut();
            if let Some(v) = inner.session.view_by_id_mut(view_id) {
                v.model.set_form_value(id, value);
            }
            inner.views.get(&view_id).map(|vs| vs.form_rev_sig)
        };
        if let Some(sig) = rev_sig
            && let Some(cur) = untracked(|| sig.try_get())
        {
            let _ = sig.try_set(cur.wrapping_add(1));
        }
    }

    pub fn set_collapsed(&self, view_id: ViewId, key: NodeKey, is_collapsed: bool) {
        let sig = {
            let mut inner = self.inner.borrow_mut();
            if let Some(v) = inner.session.view_by_id_mut(view_id) {
                v.model.set_collapsed(key, is_collapsed);
            }
            inner
                .views
                .get(&view_id)
                .and_then(|vs| vs.collapsed_sigs.get(&key).copied())
        };
        if let Some(s) = sig {
            let _ = s.try_set(is_collapsed);
        }
    }

    pub fn set_active_tab(&self, view_id: ViewId, key: NodeKey, idx: usize) {
        let (tab_sig, rev_sig) = {
            let mut inner = self.inner.borrow_mut();
            if let Some(v) = inner.session.view_by_id_mut(view_id) {
                v.model.set_active_tab(key, idx);
            }
            let vs = inner.views.get(&view_id);
            (
                vs.and_then(|vs| vs.active_tab_sigs.get(&key).copied()),
                vs.map(|vs| vs.form_rev_sig),
            )
        };
        if let Some(s) = tab_sig {
            let _ = s.try_set(idx);
        }
        if let Some(r) = rev_sig
            && let Some(cur) = untracked(|| r.try_get())
        {
            let _ = r.try_set(cur.wrapping_add(1));
        }
    }

    /// Computes filtered child `NodeKey`s for a `Scroll`/`Col` container with optional `filterBy`.
    /// First version matches direct `listItem` children only (case-insensitive whitespace AND).
    pub fn filtered_children(
        &self,
        view_id: ViewId,
        container: NodeKey,
        filter_by: Option<&str>,
    ) -> Vec<NodeKey> {
        let inner = self.inner.borrow();
        let Some(v) = inner.session.view_by_id(view_id) else {
            return Vec::new();
        };
        let Some(raw_keys) = v.model.children.get(&container) else {
            return Vec::new();
        };
        let query_terms: Vec<String> = filter_by
            .and_then(|fid| v.model.form_values.get(fid))
            .and_then(Value::as_str)
            .map(|q| {
                q.split_whitespace()
                    .map(|t| t.to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        if query_terms.is_empty() {
            return raw_keys.clone();
        }
        raw_keys
            .iter()
            .copied()
            .filter(|k| {
                let Some(CardNode::ListItem {
                    title,
                    subtitle,
                    search_text,
                    ..
                }) = v.model.nodes.get(k)
                else {
                    return true;
                };
                let haystack = if let Some(st) = search_text.as_deref().filter(|s| !s.is_empty()) {
                    st.to_ascii_lowercase()
                } else {
                    format!("{} {}", title, subtitle.as_deref().unwrap_or("")).to_ascii_lowercase()
                };
                query_terms.iter().all(|term| haystack.contains(term))
            })
            .collect()
    }

    /// Advances `activeKey` inside the first visible `keyboardNav: true` container on `view_id`.
    pub fn move_keyboard_nav(&self, view_id: ViewId, delta: isize) -> bool {
        let (target_container, next_key, sig) = {
            let mut inner = self.inner.borrow_mut();
            let Some(v) = inner.session.view_by_id(view_id) else {
                return false;
            };
            let nav_container = v.model.active_list_key.keys().copied().find(|&ck| {
                matches!(
                    v.model.nodes.get(&ck),
                    Some(CardNode::Scroll { keyboard_nav: true, common, .. })
                    | Some(CardNode::Col { keyboard_nav: true, common, .. })
                    if common.hidden.is_visible()
                )
            });
            let Some(ck) = nav_container else {
                return false;
            };
            let filter_by = match v.model.nodes.get(&ck) {
                Some(CardNode::Scroll { filter_by, .. })
                | Some(CardNode::Col { filter_by, .. }) => filter_by.as_deref(),
                _ => None,
            };
            let query_terms: Vec<String> = filter_by
                .and_then(|fid| v.model.form_values.get(fid))
                .and_then(Value::as_str)
                .map(|q| {
                    q.split_whitespace()
                        .map(|t| t.to_ascii_lowercase())
                        .collect()
                })
                .unwrap_or_default();
            let candidates: Vec<NodeKey> = v
                .model
                .children
                .get(&ck)
                .into_iter()
                .flatten()
                .copied()
                .filter(|k| {
                    let Some(CardNode::ListItem {
                        title,
                        subtitle,
                        search_text,
                        disabled: false,
                        common,
                        ..
                    }) = v.model.nodes.get(k)
                    else {
                        return false;
                    };
                    if !common.hidden.is_visible() {
                        return false;
                    }
                    if query_terms.is_empty() {
                        return true;
                    }
                    let haystack =
                        if let Some(st) = search_text.as_deref().filter(|s| !s.is_empty()) {
                            st.to_ascii_lowercase()
                        } else {
                            format!("{} {}", title, subtitle.as_deref().unwrap_or(""))
                                .to_ascii_lowercase()
                        };
                    query_terms.iter().all(|term| haystack.contains(term))
                })
                .collect();
            let next = if candidates.is_empty() {
                None
            } else {
                let cur = v.model.active_list_key.get(&ck).copied().flatten();
                let next_idx = match cur.and_then(|c| candidates.iter().position(|x| *x == c)) {
                    Some(pos) => {
                        let len = candidates.len() as isize;
                        (pos as isize + delta).rem_euclid(len) as usize
                    }
                    None if delta >= 0 => 0,
                    None => candidates.len() - 1,
                };
                Some(candidates[next_idx])
            };
            if let Some(v_mut) = inner.session.view_by_id_mut(view_id) {
                v_mut.model.active_list_key.insert(ck, next);
            }
            let sig = inner
                .views
                .get(&view_id)
                .and_then(|vs| vs.active_list_key_sigs.get(&ck).copied());
            (ck, next, sig)
        };
        let _ = target_container;
        if let Some(s) = sig {
            let _ = s.try_set(next_key);
        }
        true
    }

    /// Returns the press action spec and business id of the currently highlighted `activeKey` item.
    pub fn active_list_item_press(&self, view_id: ViewId) -> Option<(String, CardActionSpec)> {
        let inner = self.inner.borrow();
        let v = inner.session.view_by_id(view_id)?;
        for (&ck, active_opt) in &v.model.active_list_key {
            let Some(item_key) = active_opt else {
                continue;
            };
            let container_node = v.model.nodes.get(&ck);
            if container_node.is_some_and(|n| !n.visibility().is_visible()) {
                continue;
            }
            let filter_by = match container_node {
                Some(CardNode::Scroll { filter_by, .. })
                | Some(CardNode::Col { filter_by, .. }) => filter_by.as_deref(),
                _ => None,
            };
            let query_terms: Vec<String> = filter_by
                .and_then(|fb| v.model.form_values.get(fb))
                .and_then(|val| val.as_str())
                .map(|q| q.to_ascii_lowercase())
                .map(|q| q.split_whitespace().map(str::to_owned).collect())
                .unwrap_or_default();
            if let Some(CardNode::ListItem {
                common,
                title,
                subtitle,
                search_text,
                on,
                disabled: false,
                ..
            }) = v.model.nodes.get(item_key)
                && common.hidden.is_visible()
                && (query_terms.is_empty() || {
                    let haystack =
                        if let Some(st) = search_text.as_deref().filter(|s| !s.is_empty()) {
                            st.to_ascii_lowercase()
                        } else {
                            format!("{} {}", title, subtitle.as_deref().unwrap_or(""))
                                .to_ascii_lowercase()
                        };
                    query_terms.iter().all(|term| haystack.contains(term))
                })
                && let Some(press_ref) = on.get("press")
                && let Some(spec) = v.model.meta.resolve_action(press_ref)
            {
                return Some((common.id.clone().unwrap_or_default(), spec.clone()));
            }
        }
        None
    }

    /// Recomputes `activeKey` after a filter change (clearing it if no item matches).
    pub fn sync_active_list_key_after_filter(&self, view_id: ViewId, container: NodeKey) {
        let (next, sig) = {
            let mut inner = self.inner.borrow_mut();
            let Some(v) = inner.session.view_by_id(view_id) else {
                return;
            };
            let filter_by = match v.model.nodes.get(&container) {
                Some(CardNode::Scroll { filter_by, .. })
                | Some(CardNode::Col { filter_by, .. }) => filter_by.as_deref(),
                _ => return,
            };
            let query_terms: Vec<String> = filter_by
                .and_then(|fid| v.model.form_values.get(fid))
                .and_then(Value::as_str)
                .map(|q| {
                    q.split_whitespace()
                        .map(|t| t.to_ascii_lowercase())
                        .collect()
                })
                .unwrap_or_default();
            let valid_items: Vec<NodeKey> = v
                .model
                .children
                .get(&container)
                .into_iter()
                .flatten()
                .copied()
                .filter(|k| {
                    let Some(CardNode::ListItem {
                        title,
                        subtitle,
                        search_text,
                        disabled: false,
                        common,
                        ..
                    }) = v.model.nodes.get(k)
                    else {
                        return false;
                    };
                    if !common.hidden.is_visible() {
                        return false;
                    }
                    if query_terms.is_empty() {
                        return true;
                    }
                    let haystack =
                        if let Some(st) = search_text.as_deref().filter(|s| !s.is_empty()) {
                            st.to_ascii_lowercase()
                        } else {
                            format!("{} {}", title, subtitle.as_deref().unwrap_or(""))
                                .to_ascii_lowercase()
                        };
                    query_terms.iter().all(|term| haystack.contains(term))
                })
                .collect();
            let cur = v.model.active_list_key.get(&container).copied().flatten();
            let next = if cur.is_some_and(|c| valid_items.contains(&c)) {
                cur
            } else {
                None
            };
            if let Some(v_mut) = inner.session.view_by_id_mut(view_id) {
                v_mut.model.active_list_key.insert(container, next);
            }
            let sig = inner
                .views
                .get(&view_id)
                .and_then(|vs| vs.active_list_key_sigs.get(&container).copied());
            (next, sig)
        };
        if let Some(s) = sig {
            let _ = s.try_set(next);
        }
    }

    pub fn matching_shortcut(&self, view_id: ViewId, stroke: &str) -> Option<CardActionSpec> {
        let inner = self.inner.borrow();
        let v = inner.session.view_by_id(view_id)?;
        let target = stroke.to_ascii_lowercase();
        for (raw_key, act_ref) in &v.model.meta.shortcuts {
            if raw_key.trim().to_ascii_lowercase() == target {
                return v.model.meta.resolve_action(act_ref).cloned();
            }
        }
        None
    }

    /// Returns whether `view_id` has a visible `keyboardNav: true` container and
    /// its active-list-key signal (for reactive `Enter` binding).
    pub fn keyboard_nav_info(&self, view_id: ViewId) -> (bool, Option<Signal<Option<NodeKey>>>) {
        let inner = self.inner.borrow();
        let Some(v) = inner.session.view_by_id(view_id) else {
            return (false, None);
        };
        let nav_ck = v.model.active_list_key.keys().copied().find(|&ck| {
            matches!(
                v.model.nodes.get(&ck),
                Some(CardNode::Scroll { keyboard_nav: true, common, .. })
                | Some(CardNode::Col { keyboard_nav: true, common, .. })
                if common.hidden.is_visible()
            )
        });
        let Some(ck) = nav_ck else {
            return (false, None);
        };
        let sig = inner
            .views
            .get(&view_id)
            .and_then(|vs| vs.active_list_key_sigs.get(&ck).copied());
        (true, sig)
    }

    pub fn resolve_action_ref(
        &self,
        view_id: ViewId,
        r: Option<&mioclip_exec::card::CardActionRef>,
    ) -> Option<CardActionSpec> {
        let r = r?;
        match r {
            mioclip_exec::card::CardActionRef::Inline(s) => Some((**s).clone()),
            mioclip_exec::card::CardActionRef::Named(name) => self
                .inner
                .borrow()
                .session
                .view_by_id(view_id)?
                .model
                .meta
                .actions
                .get(name)
                .cloned(),
        }
    }
}

#[allow(dead_code)]
fn _keep_apply_result_used(_: ApplyResult) {}
