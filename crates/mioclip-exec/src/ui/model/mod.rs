//! Pure-Rust flattened UI state model (`UiModel`), atomic transaction engine,
//! unified subtree attach/detach lifecycle, and resource budget accounting.
//!
//! No NSH / rendering types appear here so the entire protocol & transaction
//! engine can be verified offline with unit tests.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::ui::ops::{BatchMode, NodePropsPatch, PatchField, UiNodePatch, UiOp, UiUpdate};
use crate::ui::sanitize::{
    MAX_BATCH_OPS, MAX_DEPTH, MAX_NODES, MAX_STATE_BYTES, MAX_TEXT_CHARS, MAX_VIEW_TEXT_BYTES,
    clamp_text, json_byte_size, resolve_image_into_fields, sanitize_action_map,
    sanitize_input_value_with_multiline, sanitize_menu_items, sanitize_node,
    sanitize_select_options, sanitize_style_ref, sanitize_timers,
};
use crate::ui::schema::{
    BubbleWindowOpts, NodeStyle, ToastSpec, UiActionRef, UiActionSpec, UiDoc, UiNode, UiTabItem,
    UiTimerSpec,
};

/// Stable internal node identity decoupled from user-facing business `id`s.
/// Strictly monotonically increasing and never reused within a `UiModel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeKey(pub u64);

/// Logical parent location of a mounted `NodeKey` inside `UiModel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParentSlot {
    RootHeader,
    RootBlocks,
    RootFooter,
    Container(NodeKey),
    TabPanel { tabs_key: NodeKey, tab_idx: usize },
}

/// View-level metadata owned by `UiModel` (title, icon, source, copyText, window, styles, actions, shortcuts).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewMeta {
    pub title: Option<String>,
    pub icon: Option<String>,
    pub help: Option<String>,
    pub source: Option<String>,
    pub copy_text: Option<String>,
    pub width: Option<f32>,
    pub max_height: Option<f32>,
    pub frameless: bool,
    pub window: BubbleWindowOpts,
    pub styles: HashMap<String, NodeStyle>,
    pub actions: HashMap<String, UiActionSpec>,
    pub shortcuts: HashMap<String, UiActionRef>,
    pub on: HashMap<String, UiActionRef>,
    pub timers: Vec<UiTimerSpec>,
}

impl ViewMeta {
    pub fn from_doc(doc: &UiDoc) -> Self {
        Self {
            title: doc.title.clone(),
            icon: doc.icon.clone(),
            help: doc.help.clone(),
            source: doc.source.clone(),
            copy_text: doc.copy_text.clone(),
            width: doc.width,
            max_height: doc.max_height,
            frameless: doc.frameless,
            window: doc.window.clone(),
            styles: doc.styles.clone(),
            actions: doc.actions.clone(),
            shortcuts: doc.shortcuts.clone(),
            on: doc.on.clone(),
            timers: doc.timers.clone(),
        }
    }

    pub fn resolve_action<'a>(&'a self, r: &'a UiActionRef) -> Option<&'a UiActionSpec> {
        match r {
            UiActionRef::Inline(spec) => Some(spec),
            UiActionRef::Named(name) => self.actions.get(name),
        }
    }
}

/// Errors produced by `UiModel` transaction pre-validation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UiTxError {
    #[error("node id `{0}` not found")]
    MissingTarget(String),
    #[error("duplicate node id `{0}` in view")]
    DuplicateId(String),
    #[error("target `{id}` does not support `{op}`")]
    InvalidTargetType { id: String, op: &'static str },
    #[error("batch size exceeds MAX_BATCH_OPS ({MAX_BATCH_OPS})")]
    BatchTooLarge,
    #[error("lifecycle op must appear at most once and only at the end of a batch")]
    InvalidLifecycleOpPosition,
    #[error("budget exceeded: {0}")]
    BudgetExceeded(String),
    #[error("invalid patch: {0}")]
    InvalidPatch(String),
}

/// Post-commit side-effects returned after a transaction succeeds.
#[derive(Debug, Clone, PartialEq)]
pub enum UiModelEffect {
    Toast(ToastSpec),
    Focus {
        id: String,
        key: NodeKey,
    },
    ScrollTo {
        id: String,
        key: NodeKey,
        to: String,
    },
    PushView(Box<UiDoc>),
    PopView,
    PopAndReplace(Box<UiDoc>),
    Close,
}

/// Summary of mutations committed by a single `UiModel::apply_update` call.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApplyResult {
    pub root_replaced: bool,
    pub meta_dirty: bool,
    pub state_dirty: bool,
    pub form_dirty: bool,
    pub dirty_nodes: HashSet<NodeKey>,
    pub dirty_containers: HashSet<NodeKey>,
    pub dirty_tab_panels: HashSet<(NodeKey, usize)>,
    pub appended_scrolls: HashSet<NodeKey>,
    pub attached_keys: Vec<NodeKey>,
    pub detached_keys: Vec<NodeKey>,
    pub hidden_keys: Vec<NodeKey>,
    pub external_value_keys: HashSet<NodeKey>,
    pub effects: Vec<UiModelEffect>,
}

impl ApplyResult {
    pub fn empty() -> Self {
        Self::default()
    }

    fn merge(&mut self, other: ApplyResult) {
        self.root_replaced |= other.root_replaced;
        self.meta_dirty |= other.meta_dirty;
        self.state_dirty |= other.state_dirty;
        self.form_dirty |= other.form_dirty;
        self.dirty_nodes.extend(other.dirty_nodes);
        self.dirty_containers.extend(other.dirty_containers);
        self.dirty_tab_panels.extend(other.dirty_tab_panels);
        self.appended_scrolls.extend(other.appended_scrolls);
        self.attached_keys.extend(other.attached_keys);
        self.detached_keys.extend(other.detached_keys);
        self.hidden_keys.extend(other.hidden_keys);
        self.external_value_keys.extend(other.external_value_keys);
        self.effects.extend(other.effects);
    }
}

/// Pure-Rust flattened view model separating `NodeStore`, `FormState`,
/// `InteractionState`, `ViewState`, and `ViewMeta`.
#[derive(Debug, Clone)]
pub struct UiModel {
    next_key: u64,
    pub nodes: HashMap<NodeKey, UiNode>,
    pub children: HashMap<NodeKey, Vec<NodeKey>>,
    pub tab_children: HashMap<(NodeKey, usize), Vec<NodeKey>>,
    pub root_header: Option<NodeKey>,
    pub root_blocks: Vec<NodeKey>,
    pub root_footer: Option<NodeKey>,
    pub parent_of: HashMap<NodeKey, ParentSlot>,
    pub id_to_key: HashMap<String, NodeKey>,
    pub tab_id_to_slot: HashMap<String, (NodeKey, usize)>,
    pub form_values: HashMap<String, Value>,
    pub collapsed: HashMap<NodeKey, bool>,
    pub active_tab: HashMap<NodeKey, usize>,
    pub active_list_key: HashMap<NodeKey, Option<NodeKey>>,
    pub external_value_revs: HashMap<NodeKey, u64>,
    pub synced_patched_revs: HashMap<String, u64>,
    pub state: Value,
    pub meta: ViewMeta,
    pub total_text_bytes: usize,
}

impl Default for UiModel {
    fn default() -> Self {
        Self {
            next_key: 1,
            nodes: HashMap::new(),
            children: HashMap::new(),
            tab_children: HashMap::new(),
            root_header: None,
            root_blocks: Vec::new(),
            root_footer: None,
            parent_of: HashMap::new(),
            id_to_key: HashMap::new(),
            tab_id_to_slot: HashMap::new(),
            form_values: HashMap::new(),
            collapsed: HashMap::new(),
            active_tab: HashMap::new(),
            active_list_key: HashMap::new(),
            external_value_revs: HashMap::new(),
            synced_patched_revs: HashMap::new(),
            state: Value::Null,
            meta: ViewMeta::default(),
            total_text_bytes: 0,
        }
    }
}

impl UiModel {
    /// Builds a `UiModel` from a `UiDoc` starting at `start_key` so
    /// replacing a document never collides with previously mounted `NodeKey`s.
    pub fn from_doc_with_start_key(doc: UiDoc, start_key: u64) -> Result<Self, UiTxError> {
        let doc = doc.sanitize().map_err(UiTxError::BudgetExceeded)?;
        let mut model = Self {
            next_key: start_key.max(1),
            meta: ViewMeta::from_doc(&doc),
            state: doc.state,
            ..Default::default()
        };
        let mut res = ApplyResult::empty();
        if let Some(header) = doc.header {
            let key = model.attach_subtree(*header, ParentSlot::RootHeader, 0, false, &mut res)?;
            model.root_header = Some(key);
        }
        for block in doc.blocks {
            let key = model.attach_subtree(block, ParentSlot::RootBlocks, 0, false, &mut res)?;
            model.root_blocks.push(key);
        }
        if let Some(footer) = doc.footer {
            let key = model.attach_subtree(*footer, ParentSlot::RootFooter, 0, false, &mut res)?;
            model.root_footer = Some(key);
        }
        Ok(model)
    }

    /// Builds a `UiModel` from a `UiDoc`, sanitizing and honoring V1
    /// duplicate-ID tolerance (warn + preserve first registration).
    pub fn from_doc(doc: UiDoc) -> Result<Self, UiTxError> {
        Self::from_doc_with_start_key(doc, 1)
    }

    fn alloc_key(&mut self) -> NodeKey {
        let k = NodeKey(self.next_key);
        self.next_key += 1;
        k
    }

    /// Computes nesting depth of an existing node (root nodes have depth 0).
    pub fn node_depth(&self, key: NodeKey) -> usize {
        let mut depth = 0usize;
        let mut cur = key;
        while let Some(slot) = self.parent_of.get(&cur) {
            match *slot {
                ParentSlot::RootHeader | ParentSlot::RootBlocks | ParentSlot::RootFooter => break,
                ParentSlot::Container(pk) | ParentSlot::TabPanel { tabs_key: pk, .. } => {
                    depth += 1;
                    cur = pk;
                }
            }
        }
        depth
    }

    /// Checks whether `candidate` is `ancestor` or a descendant of `ancestor`.
    pub fn is_same_or_descendant(&self, ancestor: NodeKey, candidate: NodeKey) -> bool {
        let mut cur = candidate;
        loop {
            if cur == ancestor {
                return true;
            }
            match self.parent_of.get(&cur).copied() {
                Some(ParentSlot::Container(pk))
                | Some(ParentSlot::TabPanel { tabs_key: pk, .. }) => cur = pk,
                _ => return false,
            }
        }
    }

    /// Unified subtree attachment: allocates `NodeKey`s, validates budgets & ID
    /// uniqueness (strict for dynamic ops, warn-keep-first for V1 initial docs),
    /// populates `parent_of`, default `FormState`, and default `InteractionState`.
    pub(super) fn attach_subtree(
        &mut self,
        mut node: UiNode,
        parent: ParentSlot,
        depth: usize,
        strict_dup_ids: bool,
        res: &mut ApplyResult,
    ) -> Result<NodeKey, UiTxError> {
        if depth > MAX_DEPTH {
            return Err(UiTxError::BudgetExceeded(format!(
                "card nesting depth exceeds {MAX_DEPTH}"
            )));
        }
        if self.nodes.len() >= MAX_NODES {
            return Err(UiTxError::BudgetExceeded(format!(
                "card node count exceeds {MAX_NODES}"
            )));
        }

        // Sanitize just this shell node (children will be sanitized recursively via attach_subtree).
        let mut owned_children: Vec<UiNode> = Vec::new();
        let mut owned_tab_children: Vec<Vec<UiNode>> = Vec::new();
        match &mut node {
            UiNode::Row { children, .. }
            | UiNode::Col { children, .. }
            | UiNode::Canvas { children, .. }
            | UiNode::Scroll { children, .. }
            | UiNode::Group { children, .. } => {
                owned_children = std::mem::take(children);
            }
            UiNode::Tabs { tabs, .. } => {
                owned_tab_children = tabs
                    .iter_mut()
                    .map(|t| std::mem::take(&mut t.children))
                    .collect();
            }
            _ => {}
        }

        let mut single_count = 0usize;
        sanitize_node(&mut node, depth, &mut single_count).map_err(UiTxError::BudgetExceeded)?;

        if let Some(id) = node.id().map(str::to_owned)
            && (self.id_to_key.contains_key(&id) || self.tab_id_to_slot.contains_key(&id))
        {
            if strict_dup_ids {
                return Err(UiTxError::DuplicateId(id));
            }
            tracing::warn!(id = %id, "duplicate node id in initial V1 doc; keeping first registration");
        }

        let added_bytes = node.text_byte_len();
        if self.total_text_bytes.saturating_add(added_bytes) > MAX_VIEW_TEXT_BYTES {
            return Err(UiTxError::BudgetExceeded(format!(
                "view text exceeds {MAX_VIEW_TEXT_BYTES} bytes"
            )));
        }

        let key = self.alloc_key();
        self.total_text_bytes = self.total_text_bytes.saturating_add(added_bytes);
        self.parent_of.insert(key, parent);
        if let Some(id) = node.id().map(str::to_owned) {
            self.id_to_key.entry(id).or_insert(key);
        }

        // Register default FormState and InteractionState.
        match &node {
            UiNode::Input { common, value, .. } | UiNode::Select { common, value, .. } => {
                if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                    self.form_values
                        .insert(id.to_owned(), Value::String(value.clone()));
                    res.form_dirty = true;
                }
            }
            UiNode::Toggle {
                common, checked, ..
            } => {
                if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                    self.form_values
                        .insert(id.to_owned(), Value::Bool(*checked));
                    res.form_dirty = true;
                }
            }
            UiNode::Slider { common, value, .. } => {
                if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                    self.form_values
                        .insert(id.to_owned(), serde_json::json!(*value));
                    res.form_dirty = true;
                }
            }
            UiNode::Group { collapsed, .. } => {
                self.collapsed.insert(key, *collapsed);
            }
            UiNode::Tabs {
                common,
                value,
                tabs,
                ..
            } => {
                let active_idx = tabs.iter().position(|t| t.id == *value).unwrap_or(0);
                self.active_tab.insert(key, active_idx);
                if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                    let eff = tabs
                        .get(active_idx)
                        .map(|t| t.id.clone())
                        .unwrap_or_else(|| value.clone());
                    self.form_values.insert(id.to_owned(), Value::String(eff));
                    res.form_dirty = true;
                }
            }
            UiNode::Scroll {
                keyboard_nav: true, ..
            }
            | UiNode::Col {
                keyboard_nav: true, ..
            } => {
                self.active_list_key.insert(key, None);
            }
            _ => {}
        }

        // Register tab IDs sharing the view-wide ID namespace before attaching tab children.
        let tab_ids: Vec<(usize, String)> = match &node {
            UiNode::Tabs { tabs, .. } => tabs
                .iter()
                .enumerate()
                .filter(|(_, t)| !t.id.is_empty())
                .map(|(i, t)| (i, t.id.clone()))
                .collect(),
            _ => Vec::new(),
        };
        for (idx, tid) in tab_ids {
            if self.id_to_key.contains_key(&tid) || self.tab_id_to_slot.contains_key(&tid) {
                if strict_dup_ids {
                    return Err(UiTxError::DuplicateId(tid));
                }
                tracing::warn!(id = %tid, "duplicate tab id in initial V1 doc; keeping first registration");
            } else {
                self.tab_id_to_slot.insert(tid, (key, idx));
            }
        }

        let is_container = matches!(
            node,
            UiNode::Row { .. }
                | UiNode::Col { .. }
                | UiNode::Canvas { .. }
                | UiNode::Scroll { .. }
                | UiNode::Group { .. }
        );
        self.nodes.insert(key, node);
        res.attached_keys.push(key);

        if is_container {
            let mut child_keys = Vec::with_capacity(owned_children.len());
            for ch in owned_children {
                let ck = self.attach_subtree(
                    ch,
                    ParentSlot::Container(key),
                    depth + 1,
                    strict_dup_ids,
                    res,
                )?;
                child_keys.push(ck);
            }
            self.children.insert(key, child_keys);
            res.dirty_containers.insert(key);
        }

        if !owned_tab_children.is_empty() {
            for (idx, ch_list) in owned_tab_children.into_iter().enumerate() {
                let mut child_keys = Vec::with_capacity(ch_list.len());
                for ch in ch_list {
                    let ck = self.attach_subtree(
                        ch,
                        ParentSlot::TabPanel {
                            tabs_key: key,
                            tab_idx: idx,
                        },
                        depth + 1,
                        strict_dup_ids,
                        res,
                    )?;
                    child_keys.push(ck);
                }
                self.tab_children.insert((key, idx), child_keys);
                res.dirty_tab_panels.insert((key, idx));
            }
        }

        Ok(key)
    }

    /// Unified subtree detachment: recursively removes descendants, ID indexes,
    /// `FormState`, `InteractionState`, and accounts for reclaimed text bytes.
    pub(super) fn detach_subtree(&mut self, key: NodeKey, res: &mut ApplyResult) {
        if let Some(child_keys) = self.children.remove(&key) {
            for ck in child_keys {
                self.detach_subtree(ck, res);
            }
        }
        let tab_keys: Vec<(NodeKey, usize)> = self
            .tab_children
            .keys()
            .copied()
            .filter(|(tk, _)| *tk == key)
            .collect();
        for tk in tab_keys {
            if let Some(child_keys) = self.tab_children.remove(&tk) {
                for ck in child_keys {
                    self.detach_subtree(ck, res);
                }
            }
        }
        self.parent_of.remove(&key);
        self.collapsed.remove(&key);
        self.active_tab.remove(&key);
        self.active_list_key.remove(&key);
        self.external_value_revs.remove(&key);

        if let Some(node) = self.nodes.remove(&key) {
            self.total_text_bytes = self.total_text_bytes.saturating_sub(node.text_byte_len());
            if let Some(id) = node.id()
                && self.id_to_key.get(id) == Some(&key)
            {
                self.id_to_key.remove(id);
            }
            match &node {
                UiNode::Input { common, .. }
                | UiNode::Select { common, .. }
                | UiNode::Toggle { common, .. }
                | UiNode::Slider { common, .. } => {
                    if let Some(id) = common.id.as_deref()
                        && !self.id_to_key.contains_key(id)
                    {
                        self.form_values.remove(id);
                        res.form_dirty = true;
                    }
                }
                UiNode::Tabs { common, tabs, .. } => {
                    if let Some(id) = common.id.as_deref()
                        && !self.id_to_key.contains_key(id)
                    {
                        self.form_values.remove(id);
                        res.form_dirty = true;
                    }
                    for (idx, t) in tabs.iter().enumerate() {
                        if self.tab_id_to_slot.get(&t.id) == Some(&(key, idx)) {
                            self.tab_id_to_slot.remove(&t.id);
                        }
                    }
                }
                _ => {}
            }
            res.detached_keys.push(key);
        }
    }

    pub(super) fn bump_external_value_rev(&mut self, key: NodeKey, res: &mut ApplyResult) {
        let rev = self.external_value_revs.entry(key).or_insert(0);
        *rev += 1;
        res.external_value_keys.insert(key);
    }

    pub(super) fn is_container_node(node: &UiNode) -> bool {
        matches!(
            node,
            UiNode::Row { .. }
                | UiNode::Col { .. }
                | UiNode::Canvas { .. }
                | UiNode::Scroll { .. }
                | UiNode::Group { .. }
        )
    }

    /// Returns `true` when `update` has no lifecycle transitions, cannot partially
    /// mutate on error, and fits safely within the view text budget so callers can
    /// apply it directly in place without cloning the entire `UiModel`.
    pub(crate) fn can_apply_atomically_in_place(&self, update: &UiUpdate) -> bool {
        match update {
            UiUpdate::Replace { .. } => true,
            UiUpdate::Batch { ops, .. } if ops.len() == 1 => match &ops[0] {
                UiOp::Toast { .. }
                | UiOp::Focus { .. }
                | UiOp::ScrollTo { .. }
                | UiOp::SetMeta { .. }
                | UiOp::SetState { .. } => true,
                UiOp::PatchNode { patch, .. } => {
                    self.total_text_bytes
                        .saturating_add(max_added_text_bytes(patch))
                        <= MAX_VIEW_TEXT_BYTES
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Applies a `UiUpdate` with atomic dry-run validation (default) or explicit `BestEffort`.
    pub fn apply_update(
        &mut self,
        update: UiUpdate,
        single_entry_ignore_missing: bool,
    ) -> Result<ApplyResult, UiTxError> {
        if matches!(
            update,
            UiUpdate::Batch {
                mode: BatchMode::Atomic,
                ..
            }
        ) {
            let mut staged = self.clone();
            let res = staged.apply_update_in_place(update, single_entry_ignore_missing)?;
            *self = staged;
            return Ok(res);
        }
        self.apply_update_in_place(update, single_entry_ignore_missing)
    }

    /// Applies a `UiUpdate` directly to `self` without cloning for `BatchMode::Atomic`.
    /// Callers (e.g. `UiSession::apply_envelope`) must stage on a clone before invoking.
    pub(crate) fn apply_update_in_place(
        &mut self,
        update: UiUpdate,
        single_entry_ignore_missing: bool,
    ) -> Result<ApplyResult, UiTxError> {
        match update {
            UiUpdate::Replace { doc } => {
                // Carry `next_key` strictly forward so keyed UI renderers never confuse
                // old mounted nodes with newly replaced nodes.
                let next = Self::from_doc_with_start_key(*doc, self.next_key)?;
                let mut res = ApplyResult::empty();
                res.detached_keys.extend(self.nodes.keys().copied());
                res.attached_keys.extend(next.nodes.keys().copied());
                res.root_replaced = true;
                res.meta_dirty = true;
                res.state_dirty = true;
                res.form_dirty = true;
                *self = next;
                Ok(res)
            }
            UiUpdate::Batch { ops, mode } => {
                if ops.len() > MAX_BATCH_OPS {
                    return Err(UiTxError::BatchTooLarge);
                }
                // Lifecycle ops: at most 1 and must appear last.
                let lifecycle_positions: Vec<usize> = ops
                    .iter()
                    .enumerate()
                    .filter(|(_, op)| op.is_lifecycle())
                    .map(|(i, _)| i)
                    .collect();
                if lifecycle_positions.len() > 1
                    || lifecycle_positions
                        .first()
                        .is_some_and(|&pos| pos + 1 != ops.len())
                {
                    return Err(UiTxError::InvalidLifecycleOpPosition);
                }

                match mode {
                    BatchMode::Atomic => {
                        let mut total_res = ApplyResult::empty();
                        for op in ops {
                            match self.apply_single_op(op, &mut total_res) {
                                Ok(()) => {}
                                Err(UiTxError::MissingTarget(id))
                                    if single_entry_ignore_missing =>
                                {
                                    tracing::warn!(id = %id, "patchUI ignored missing target id (V1 compat)");
                                    return Ok(ApplyResult::empty());
                                }
                                Err(err) => return Err(err),
                            }
                        }
                        Ok(total_res)
                    }
                    BatchMode::BestEffort => {
                        let mut total_res = ApplyResult::empty();
                        for op in ops {
                            let mut staged = self.clone();
                            let mut op_res = ApplyResult::empty();
                            match staged.apply_single_op(op, &mut op_res) {
                                Ok(()) => {
                                    *self = staged;
                                    total_res.merge(op_res);
                                }
                                Err(err) => {
                                    tracing::warn!(error = %err, "bestEffort batch skipped failing op");
                                }
                            }
                        }
                        Ok(total_res)
                    }
                }
            }
        }
    }

    pub(super) fn apply_single_op(
        &mut self,
        op: UiOp,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        match op {
            UiOp::PatchNode { id, patch } => self.apply_patch_node(&id, *patch, res),
            UiOp::AppendChildren { id, children } => {
                self.apply_insert_children(&id, InsertPosition::Append, children, res)
            }
            UiOp::PrependChildren { id, children } => {
                self.apply_insert_children(&id, InsertPosition::Prepend, children, res)
            }
            UiOp::InsertChildren {
                id,
                index,
                children,
            } => self.apply_insert_children(&id, InsertPosition::At(index), children, res),
            UiOp::ReplaceChildren { id, children } => {
                self.apply_replace_children(&id, children, res)
            }
            UiOp::RemoveNode { id } => self.apply_remove_node(&id, res),
            UiOp::ReplaceNode { id, node } => self.apply_replace_node(&id, *node, res),
            UiOp::SetState { value, merge } => self.apply_set_state(value, merge, res),
            UiOp::SetMeta {
                title,
                source,
                copy_text,
                timers,
            } => {
                let mut changed = false;
                if let PatchField::Clear = title {
                    self.meta.title = None;
                    changed = true;
                } else if let PatchField::Set(mut t) = title {
                    clamp_text(&mut t);
                    self.meta.title = Some(t);
                    changed = true;
                }
                if let PatchField::Clear = source {
                    self.meta.source = None;
                    changed = true;
                } else if let PatchField::Set(mut s) = source {
                    clamp_text(&mut s);
                    self.meta.source = Some(s);
                    changed = true;
                }
                if let PatchField::Clear = copy_text {
                    self.meta.copy_text = None;
                    changed = true;
                } else if let PatchField::Set(mut c) = copy_text {
                    clamp_text(&mut c);
                    self.meta.copy_text = Some(c);
                    changed = true;
                }
                match timers {
                    PatchField::Absent => {}
                    PatchField::Clear => {
                        self.meta.timers.clear();
                        changed = true;
                    }
                    PatchField::Set(ts) => {
                        self.meta.timers = sanitize_timers(ts);
                        changed = true;
                    }
                }
                if changed {
                    res.meta_dirty = true;
                }
                Ok(())
            }
            UiOp::Toast {
                message,
                tone,
                duration_ms,
            } => {
                let mut msg = message;
                clamp_text(&mut msg);
                res.effects.push(UiModelEffect::Toast(ToastSpec {
                    message: msg,
                    tone,
                    duration_ms: Some(duration_ms.unwrap_or(1_800).clamp(800, 10_000)),
                }));
                Ok(())
            }
            UiOp::Focus { id } => {
                let key = *self
                    .id_to_key
                    .get(&id)
                    .ok_or_else(|| UiTxError::MissingTarget(id.clone()))?;
                res.effects.push(UiModelEffect::Focus { id, key });
                Ok(())
            }
            UiOp::ScrollTo { id, to } => {
                let key = *self
                    .id_to_key
                    .get(&id)
                    .ok_or_else(|| UiTxError::MissingTarget(id.clone()))?;
                let dir = match to.trim().to_ascii_lowercase().as_str() {
                    "top" => "top",
                    "nearest" => "nearest",
                    "start" => "start",
                    "center" => "center",
                    "end" => "end",
                    _ => "bottom",
                }
                .to_owned();
                res.effects
                    .push(UiModelEffect::ScrollTo { id, key, to: dir });
                Ok(())
            }
            UiOp::PushView { doc } => {
                let sanitized = doc.sanitize().map_err(UiTxError::BudgetExceeded)?;
                res.effects
                    .push(UiModelEffect::PushView(Box::new(sanitized)));
                Ok(())
            }
            UiOp::PopView => {
                res.effects.push(UiModelEffect::PopView);
                Ok(())
            }
            UiOp::PopAndReplace { doc } => {
                let sanitized = doc.sanitize().map_err(UiTxError::BudgetExceeded)?;
                res.effects
                    .push(UiModelEffect::PopAndReplace(Box::new(sanitized)));
                Ok(())
            }
            UiOp::Close => {
                res.effects.push(UiModelEffect::Close);
                Ok(())
            }
        }
    }
}

fn max_added_text_bytes(patch: &NodePropsPatch) -> usize {
    let pf_len = |pf: &PatchField<String>| match pf {
        PatchField::Set(s) => s.len(),
        _ => 0,
    };
    let val_len = match &patch.value {
        PatchField::Set(Value::String(s)) => s.len(),
        _ => 0,
    };
    patch
        .text
        .as_deref()
        .map_or(0, str::len)
        .saturating_add(patch.append_text.as_deref().map_or(0, str::len))
        .saturating_add(patch.original.as_deref().map_or(0, str::len))
        .saturating_add(patch.modified.as_deref().map_or(0, str::len))
        .saturating_add(patch.title.as_deref().map_or(0, str::len))
        .saturating_add(pf_len(&patch.status))
        .saturating_add(pf_len(&patch.subtitle))
        .saturating_add(pf_len(&patch.trailing))
        .saturating_add(pf_len(&patch.search_text))
        .saturating_add(pf_len(&patch.label))
        .saturating_add(val_len)
}

mod patch;
mod v1_compat;

use v1_compat::{InsertPosition, insert_into_vec};
