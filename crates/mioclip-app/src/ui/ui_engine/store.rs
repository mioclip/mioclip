//! Reactive bridge between the pure-Rust `UiSession`/`UiModel` and NSH per-node
//! Signals, keyed `each()` containers, `ElementRef` registry, `ViewStack`,
//! `Toast` overlay, and `Confirm` modal.

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

use mioclip_exec::ui::{
    ApplyResult, ConfirmSpec, EnvelopeOutcome, NodeKey, ParentSlot, ToastSpec, UiActionSpec, UiDoc,
    UiEnvelope, UiModel, UiModelEffect, UiNode, UiSession, ViewId, ViewMeta, WindowId,
};
use nsh_core::{geometry::Percentage, prelude::*};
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
    pub node_sigs: HashMap<NodeKey, Signal<UiNode>>,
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
    pub list_refs: HashMap<NodeKey, ElementRef>,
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
            list_refs: HashMap::new(),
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

    pub fn ensure_node_signals(&mut self, k: NodeKey, node: &UiNode, model: &UiModel) {
        self.node_sigs
            .entry(k)
            .or_insert_with(|| signal(node.clone()));
        if let Some(ch) = model.children.get(&k) {
            self.children_sigs
                .entry(k)
                .or_insert_with(|| signal(ch.clone()));
        }
        if matches!(node, UiNode::Tabs { tabs, .. } if !tabs.is_empty()) {
            let tab_len = match node {
                UiNode::Tabs { tabs, .. } => tabs.len(),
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
        if let UiNode::Group { collapsed, .. } = node {
            let val = model.collapsed.get(&k).copied().unwrap_or(*collapsed);
            self.collapsed_sigs.entry(k).or_insert_with(|| signal(val));
        }
        if matches!(
            node,
            UiNode::Scroll {
                keyboard_nav: true,
                ..
            } | UiNode::Col {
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
            UiNode::Input { .. }
                | UiNode::Select { .. }
                | UiNode::Toggle { .. }
                | UiNode::Slider { .. }
                | UiNode::Tabs { .. }
        ) {
            let rev = model.external_value_revs.get(&k).copied().unwrap_or(0);
            self.ext_value_rev_sigs
                .entry(k)
                .or_insert_with(|| signal(rev));
        }
        if matches!(node, UiNode::Scroll { .. }) {
            self.scroll_at_bottom.entry(k).or_insert(true);
        }
    }

    pub fn elem_ref(&mut self, k: NodeKey) -> ElementRef {
        *self.elem_refs.entry(k).or_insert_with(element_ref)
    }

    pub fn list_ref(&mut self, k: NodeKey) -> ElementRef {
        *self.list_refs.entry(k).or_insert_with(element_ref)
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
            self.list_refs.remove(&k);
            self.scroll_at_bottom.remove(&k);
            if self.focused_node == Some(k) {
                self.focused_node = None;
                self.focused_is_input = false;
                self.focused_is_multiline = false;
            }
        }
    }
}

enum ScrollTarget {
    ScrollTop(ElementRef),
    ScrollBottom(ElementRef),
    Reveal {
        item: Option<ElementRef>,
        virtual_parent: Option<(ElementRef, u32)>,
        alignment: ScrollAlignment,
    },
}

fn filtered_children_in_model(
    model: &UiModel,
    container: NodeKey,
    filter_by: Option<&str>,
) -> Vec<NodeKey> {
    let Some(raw_keys) = model.children.get(&container) else {
        return Vec::new();
    };
    let query_terms: Vec<String> = filter_by
        .and_then(|fid| model.form_values.get(fid))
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
            let Some(UiNode::ListItem {
                title,
                subtitle,
                search_text,
                ..
            }) = model.nodes.get(k)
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

fn resolve_scroll_target(
    inner: &SessionInner,
    view_id: ViewId,
    key: NodeKey,
    to: &str,
) -> Option<ScrollTarget> {
    let v = inner.views.get(&view_id)?;
    let model = &inner.session.view_by_id(view_id)?.model;
    match to {
        "top" => v.elem_refs.get(&key).copied().map(ScrollTarget::ScrollTop),
        "bottom" => v
            .elem_refs
            .get(&key)
            .copied()
            .map(ScrollTarget::ScrollBottom),
        "nearest" | "start" | "center" | "end" => {
            let alignment = match to {
                "start" => ScrollAlignment::Start,
                "center" => ScrollAlignment::Center,
                "end" => ScrollAlignment::End,
                _ => ScrollAlignment::Nearest,
            };
            let item = v.elem_refs.get(&key).copied();
            let virtual_parent = match model.parent_of.get(&key) {
                Some(&ParentSlot::Container(parent_key)) => {
                    v.list_refs.get(&parent_key).copied().and_then(|list_r| {
                        let filter_by = match model.nodes.get(&parent_key) {
                            Some(UiNode::Scroll { filter_by, .. }) => filter_by.as_deref(),
                            _ => None,
                        };
                        let idx = filtered_children_in_model(model, parent_key, filter_by)
                            .iter()
                            .position(|&k| k == key)?;
                        u32::try_from(idx).ok().map(|i| (list_r, i))
                    })
                }
                _ => None,
            };
            if item.is_none() && virtual_parent.is_none() {
                None
            } else {
                Some(ScrollTarget::Reveal {
                    item,
                    virtual_parent,
                    alignment,
                })
            }
        }
        _ => v
            .elem_refs
            .get(&key)
            .copied()
            .map(ScrollTarget::ScrollBottom),
    }
}

fn execute_scroll_target(target: ScrollTarget) {
    match target {
        ScrollTarget::ScrollTop(r) => {
            r.scroll_to(point(px(0.0), px(0.0)), false);
        }
        ScrollTarget::ScrollBottom(r) => {
            r.scroll_to_end(false);
        }
        ScrollTarget::Reveal {
            item,
            virtual_parent,
            alignment,
        } => {
            if let Some(r) = item
                && r.node().is_some()
            {
                r.reveal(RevealOptions::default().vertical(alignment).animated(false));
            } else if let Some((list_r, idx)) = virtual_parent {
                let view_pos = match alignment {
                    ScrollAlignment::Start => Percentage(0.0),
                    ScrollAlignment::End => Percentage(1.0),
                    ScrollAlignment::Center | ScrollAlignment::Nearest => Percentage(0.5),
                    _ => Percentage(0.5),
                };
                list_r.scroll_to_index(idx, view_pos, px(0.0), false);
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

#[derive(Default)]
struct SignalFlushBatch {
    node_sets: Vec<(Signal<UiNode>, UiNode)>,
    bool_sets: Vec<(Signal<bool>, bool)>,
    usize_sets: Vec<(Signal<usize>, usize)>,
    u64_sets: Vec<(Signal<u64>, u64)>,
    opt_key_sets: Vec<(Signal<Option<NodeKey>>, Option<NodeKey>)>,
    vec_key_sets: Vec<(Signal<Vec<NodeKey>>, Vec<NodeKey>)>,
    meta_sets: Vec<(Signal<ViewMeta>, ViewMeta)>,
    state_sets: Vec<(Signal<Value>, Value)>,
    form_bumps: Vec<Signal<u64>>,
    top_meta: Option<ViewMeta>,
    blur_targets: Vec<ElementRef>,
    auto_scroll_targets: Vec<ElementRef>,
    clear_confirm: bool,
}

impl SignalFlushBatch {
    fn collect_view(
        &mut self,
        vsigs: &mut ViewRenderSignals,
        owner: Owner,
        model: &UiModel,
        res: Option<&ApplyResult>,
        full_sync: bool,
        set_top_meta: bool,
    ) {
        if let Some(r) = res {
            vsigs.drop_detached(&r.detached_keys);
        }
        if full_sync {
            owner.run(|| {
                for (&k, node) in &model.nodes {
                    vsigs.ensure_node_signals(k, node, model);
                    if let Some(sig) = vsigs.node_sigs.get(&k) {
                        self.node_sets.push((*sig, node.clone()));
                    }
                }
            });
            for (&k, &c) in &model.collapsed {
                if let Some(sig) = vsigs.collapsed_sigs.get(&k) {
                    self.bool_sets.push((*sig, c));
                }
            }
            for (&k, &t) in &model.active_tab {
                if let Some(sig) = vsigs.active_tab_sigs.get(&k) {
                    self.usize_sets.push((*sig, t));
                }
            }
            for (&k, &rev) in &model.external_value_revs {
                if let Some(sig) = vsigs.ext_value_rev_sigs.get(&k) {
                    self.u64_sets.push((*sig, rev));
                }
            }
            for (&ck, list) in &model.children {
                if let Some(sig) = vsigs.children_sigs.get(&ck) {
                    self.vec_key_sets.push((*sig, list.clone()));
                }
            }
            for (&tk, list) in &model.tab_children {
                if let Some(sig) = vsigs.tab_children_sigs.get(&tk) {
                    self.vec_key_sets.push((*sig, list.clone()));
                }
            }
            self.opt_key_sets
                .push((vsigs.root_header_sig, model.root_header));
            self.vec_key_sets
                .push((vsigs.root_blocks_sig, model.root_blocks.clone()));
            self.opt_key_sets
                .push((vsigs.root_footer_sig, model.root_footer));
            for (&ck, &sig) in &vsigs.active_list_key_sigs {
                let val = model.active_list_key.get(&ck).copied().flatten();
                self.opt_key_sets.push((sig, val));
            }
        } else if let Some(r) = res {
            owner.run(|| {
                for &k in &r.attached_keys {
                    if let Some(node) = model.nodes.get(&k) {
                        vsigs.ensure_node_signals(k, node, model);
                    }
                }
            });
            for &k in &r.dirty_nodes {
                if let (Some(node), Some(sig)) = (model.nodes.get(&k), vsigs.node_sigs.get(&k)) {
                    self.node_sets.push((*sig, node.clone()));
                }
                if let (Some(&c), Some(sig)) =
                    (model.collapsed.get(&k), vsigs.collapsed_sigs.get(&k))
                {
                    self.bool_sets.push((*sig, c));
                }
                if let (Some(&t), Some(sig)) =
                    (model.active_tab.get(&k), vsigs.active_tab_sigs.get(&k))
                {
                    self.usize_sets.push((*sig, t));
                }
            }
            for &k in &r.external_value_keys {
                if let (Some(&rev), Some(sig)) = (
                    model.external_value_revs.get(&k),
                    vsigs.ext_value_rev_sigs.get(&k),
                ) {
                    self.u64_sets.push((*sig, rev));
                }
            }
            for &ck in &r.dirty_containers {
                if let (Some(list), Some(sig)) =
                    (model.children.get(&ck), vsigs.children_sigs.get(&ck))
                {
                    self.vec_key_sets.push((*sig, list.clone()));
                }
                if let Some(&active_sig) = vsigs.active_list_key_sigs.get(&ck) {
                    let val = model.active_list_key.get(&ck).copied().flatten();
                    self.opt_key_sets.push((active_sig, val));
                }
            }
            for &(tk, tidx) in &r.dirty_tab_panels {
                if let (Some(list), Some(sig)) = (
                    model.tab_children.get(&(tk, tidx)),
                    vsigs.tab_children_sigs.get(&(tk, tidx)),
                ) {
                    self.vec_key_sets.push((*sig, list.clone()));
                }
            }
        }

        if full_sync || res.is_some_and(|r| r.meta_dirty) {
            self.meta_sets.push((vsigs.meta_sig, model.meta.clone()));
            if set_top_meta {
                self.top_meta = Some(model.meta.clone());
            }
        }
        if full_sync || res.is_some_and(|r| r.state_dirty) {
            self.state_sets.push((vsigs.state_sig, model.state.clone()));
        }
        if full_sync || res.is_some_and(|r| r.form_dirty) {
            self.form_bumps.push(vsigs.form_rev_sig);
        }

        if let Some(r) = res {
            if let Some(fk) = vsigs.focused_node {
                let should_blur = r
                    .hidden_keys
                    .iter()
                    .any(|&hk| model.is_same_or_descendant(hk, fk));
                if should_blur && let Some(el_ref) = vsigs.elem_refs.get(&fk) {
                    self.blur_targets.push(*el_ref);
                }
            }
            for &sk in &r.appended_scrolls {
                let enabled = matches!(
                    model.nodes.get(&sk),
                    Some(UiNode::Scroll {
                        auto_scroll_bottom: true,
                        ..
                    })
                );
                let at_bottom = vsigs.scroll_at_bottom.get(&sk).copied().unwrap_or(true);
                if enabled
                    && at_bottom
                    && let Some(el_ref) = vsigs.elem_refs.get(&sk)
                {
                    self.auto_scroll_targets.push(*el_ref);
                }
            }
        }
    }

    fn flush(
        self,
        top_meta_sig: Signal<ViewMeta>,
        confirm_sig: Signal<Option<PendingConfirm>>,
    ) -> (Vec<ElementRef>, Vec<ElementRef>) {
        for (sig, val) in self.node_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in self.bool_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in self.usize_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in self.u64_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in self.opt_key_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in self.vec_key_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in self.meta_sets {
            let _ = sig.try_set(val);
        }
        for (sig, val) in self.state_sets {
            let _ = sig.try_set(val);
        }
        for sig in self.form_bumps {
            if let Some(cur) = untracked(|| sig.try_get()) {
                let _ = sig.try_set(cur.wrapping_add(1));
            }
        }
        if let Some(meta) = self.top_meta {
            let _ = top_meta_sig.try_set(meta);
        }
        if self.clear_confirm {
            let _ = confirm_sig.try_set(None);
        }
        (self.blur_targets, self.auto_scroll_targets)
    }
}

/// Cheaply cloneable reactive handle owning a window's `UiSession` and per-view NSH signals.
#[derive(Clone)]
pub struct UiSessionHandle {
    inner: Rc<RefCell<SessionInner>>,
    pub stack_view_ids_sig: Signal<Vec<(u64, ViewId)>>,
    pub top_view_id_sig: Signal<ViewId>,
    pub top_meta_sig: Signal<ViewMeta>,
    pub stack_depth_sig: Signal<usize>,
    pub toast_sig: Signal<Option<ToastSpec>>,
    pub(crate) confirm_sig: Signal<Option<PendingConfirm>>,
}

impl PartialEq for UiSessionHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

impl UiSessionHandle {
    pub fn new(window_id: WindowId, initial_doc: UiDoc) -> Self {
        let owner = Owner::current();
        let session = UiSession::new(window_id, initial_doc)
            .unwrap_or_else(|_| UiSession::new(window_id, UiDoc::default()).unwrap());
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

    pub fn top_doc_snapshot(&self) -> UiDoc {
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
        let mut batch = SignalFlushBatch::default();

        let (env_wid, env_vid, env_gen, env_eid, env_seq) = (
            env.window_id.0,
            env.view_id.0,
            env.generation,
            env.execution_id.0,
            env.sequence,
        );
        let (effects, close_cb, push_toast, stack_update, top_meta) = {
            let mut inner = self.inner.borrow_mut();
            inner.session.ensure_execution_for_envelope(&env);
            let outcome = inner.session.apply_envelope(env);
            let (
                view_id,
                result,
                pushed_view,
                popped_view,
                replaced_parent_view,
                replaced_parent_result,
                closed,
            ) = match outcome {
                EnvelopeOutcome::Applied {
                    view_id,
                    result,
                    pushed_view,
                    popped_view,
                    replaced_parent_view,
                    replaced_parent_result,
                    closed,
                    ..
                } => (
                    view_id,
                    result,
                    pushed_view,
                    popped_view,
                    replaced_parent_view,
                    replaced_parent_result,
                    closed,
                ),
                EnvelopeOutcome::Dropped(reason) => {
                    mioclip_core::diag_log::warn(
                        "ui-engine",
                        &format!(
                            "envelope dropped (win={env_wid}, view={env_vid}, gen={env_gen}, exec={env_eid}, seq={env_seq}): {reason}"
                        ),
                    );
                    return;
                }
                EnvelopeOutcome::Rejected(err) => {
                    mioclip_core::diag_log::warn(
                        "ui-engine",
                        &format!(
                            "envelope rejected (win={env_wid}, view={env_vid}, gen={env_gen}, exec={env_eid}, seq={env_seq}): {err}"
                        ),
                    );
                    return;
                }
            };
            batch.clear_confirm = result.root_replaced
                || popped_view.is_some()
                || replaced_parent_view.is_some()
                || closed;

            // Capture owner and split struct borrow for disjoint access to `session` & `views`.
            let inner_ref = &mut *inner;
            let owner = inner_ref.owner;
            if let Some(view_inst) = inner_ref.session.view_by_id(view_id)
                && let Some(vsigs) = inner_ref.views.get_mut(&view_id)
            {
                batch.collect_view(
                    vsigs,
                    owner,
                    &view_inst.model,
                    Some(&result),
                    result.root_replaced,
                    false,
                );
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
                if let Some(parent_inst) = inner_ref.session.view_by_id(pvid)
                    && let Some(pvsigs) = inner_ref.views.get_mut(&pvid)
                {
                    batch.collect_view(
                        pvsigs,
                        owner,
                        &parent_inst.model,
                        replaced_parent_result.as_deref(),
                        true,
                        false,
                    );
                }
            }

            let stack_changed = pushed_view.is_some() || popped_view.is_some();
            let meta_changed = stack_changed
                || result.meta_dirty
                || result.root_replaced
                || replaced_parent_view.is_some();
            let stack_update = if stack_changed {
                let epoch = inner.session_epoch;
                let ids: Vec<(u64, ViewId)> =
                    inner.session.stack.iter().map(|v| (epoch, v.id)).collect();
                let depth = ids.len();
                let top_id = inner.session.top().map(|t| t.id);
                Some((ids, depth, top_id))
            } else {
                None
            };
            let top_meta = if meta_changed {
                inner.session.top().map(|t| t.model.meta.clone())
            } else {
                None
            };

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
                        if let Some(target) = resolve_scroll_target(&inner, view_id, key, &to) {
                            focus_scroll.push((None, Some(target)));
                        }
                    }
                    _ => {}
                }
            }
            (
                focus_scroll,
                close_cb,
                toast_to_show,
                stack_update,
                top_meta,
            )
        };

        // Apply all reactive signal writes strictly AFTER dropping `self.inner.borrow_mut()`
        // so synchronous NSH observers (`each`, `dynamic`, `style_with`) can safely borrow `self.inner`.
        if let Some(meta) = top_meta {
            batch.top_meta = Some(meta);
        }
        let (blur_targets, auto_scroll_targets) = batch.flush(self.top_meta_sig, self.confirm_sig);
        if let Some((stack_ids, stack_depth, top_id)) = stack_update {
            let _ = self.stack_view_ids_sig.try_set(stack_ids);
            let _ = self.stack_depth_sig.try_set(stack_depth);
            if let Some(id) = top_id {
                let _ = self.top_view_id_sig.try_set(id);
            }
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
            if let Some(target) = scroll_opt {
                execute_scroll_target(target);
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
    pub fn reset_for_window(&self, window_id: WindowId, doc: UiDoc) {
        let (epoch, root_id, root_meta) = {
            let mut inner = self.inner.borrow_mut();
            // Keep protocol root view ALWAYS at ViewId(1) so backend initial live updates match,
            // while bumping `session_epoch` so NSH `each()` cleanly remounts the view tree.
            let next_session = UiSession::new(window_id, doc)
                .unwrap_or_else(|_| UiSession::new(window_id, UiDoc::default()).unwrap());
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

    /// Syncs a legacy `Signal<UiDoc>` update into the current top view
    /// *in place* when root shape matches, preserving focused inputs, selection,
    /// and collapsed siblings. Falls back to `replace_top_doc` if root shape changed.
    pub fn sync_top_doc_preserving_identity(&self, doc: UiDoc) {
        let mut batch = SignalFlushBatch::default();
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
            let owner = inner_ref.owner;
            if let Some(vsigs) = inner_ref.views.get_mut(&vid) {
                batch.collect_view(vsigs, owner, &top.model, Some(&res), false, true);
            }
        }
        let (blur_targets, auto_scroll_targets) = batch.flush(self.top_meta_sig, self.confirm_sig);
        for r in blur_targets {
            r.blur();
        }
        for r in auto_scroll_targets {
            r.scroll_to_end(false);
        }
    }

    /// Replaces the current top view document directly (used by legacy `Signal<UiDoc>` wrappers)
    /// without allocating an `ExecutionId` that could collide with `MODEL.next_exec_id`.
    pub fn replace_top_doc(&self, doc: UiDoc) {
        let mut batch = SignalFlushBatch {
            clear_confirm: true,
            ..Default::default()
        };
        {
            let mut inner = self.inner.borrow_mut();
            let Ok((vid, res)) = inner.session.replace_top_local(doc) else {
                return;
            };
            let inner_ref = &mut *inner;
            let owner = inner_ref.owner;
            if let Some(view_inst) = inner_ref.session.view_by_id(vid)
                && let Some(vsigs) = inner_ref.views.get_mut(&vid)
            {
                batch.collect_view(vsigs, owner, &view_inst.model, Some(&res), true, true);
            }
        }
        let (blur_targets, _) = batch.flush(self.top_meta_sig, self.confirm_sig);
        for r in blur_targets {
            r.blur();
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
        let target = {
            let inner = self.inner.borrow();
            inner
                .session
                .view_by_id(view_id)
                .and_then(|v| v.model.id_to_key.get(id).copied())
                .and_then(|key| resolve_scroll_target(&inner, view_id, key, to))
        };
        if let Some(t) = target {
            execute_scroll_target(t);
        }
    }

    // --- Signal & model accessors for renderers ---

    pub fn node_sig(&self, view_id: ViewId, key: NodeKey) -> Option<Signal<UiNode>> {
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

    pub fn list_ref(&self, view_id: ViewId, key: NodeKey) -> ElementRef {
        let mut inner = self.inner.borrow_mut();
        if let Some(vs) = inner.views.get_mut(&view_id) {
            vs.list_ref(key)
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

    pub fn form_value_f64(&self, view_id: ViewId, id: &str, fallback: f64) -> f64 {
        self.inner
            .borrow()
            .session
            .view_by_id(view_id)
            .and_then(|v| v.model.form_values.get(id))
            .and_then(|val| {
                val.as_f64()
                    .or_else(|| val.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
            })
            .filter(|n| n.is_finite())
            .unwrap_or(fallback)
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

    /// Updates a form value originating from local user typing inside `UiNode::Input`,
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
        filtered_children_in_model(&v.model, container, filter_by)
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
                    Some(UiNode::Scroll { keyboard_nav: true, common, .. })
                    | Some(UiNode::Col { keyboard_nav: true, common, .. })
                    if common.hidden.is_visible()
                )
            });
            let Some(ck) = nav_container else {
                return false;
            };
            let filter_by = match v.model.nodes.get(&ck) {
                Some(UiNode::Scroll { filter_by, .. }) | Some(UiNode::Col { filter_by, .. }) => {
                    filter_by.as_deref()
                }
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
                    let Some(UiNode::ListItem {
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
    pub fn active_list_item_press(&self, view_id: ViewId) -> Option<(String, UiActionSpec)> {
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
                Some(UiNode::Scroll { filter_by, .. }) | Some(UiNode::Col { filter_by, .. }) => {
                    filter_by.as_deref()
                }
                _ => None,
            };
            let query_terms: Vec<String> = filter_by
                .and_then(|fb| v.model.form_values.get(fb))
                .and_then(|val| val.as_str())
                .map(|q| q.to_ascii_lowercase())
                .map(|q| q.split_whitespace().map(str::to_owned).collect())
                .unwrap_or_default();
            if let Some(UiNode::ListItem {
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
                Some(UiNode::Scroll { filter_by, .. }) | Some(UiNode::Col { filter_by, .. }) => {
                    filter_by.as_deref()
                }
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
                    let Some(UiNode::ListItem {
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

    pub fn matching_shortcut(&self, view_id: ViewId, stroke: &str) -> Option<UiActionSpec> {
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
                Some(UiNode::Scroll { keyboard_nav: true, common, .. })
                | Some(UiNode::Col { keyboard_nav: true, common, .. })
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
        r: Option<&mioclip_exec::ui::UiActionRef>,
    ) -> Option<UiActionSpec> {
        let r = r?;
        match r {
            mioclip_exec::ui::UiActionRef::Inline(s) => Some((**s).clone()),
            mioclip_exec::ui::UiActionRef::Named(name) => self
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
