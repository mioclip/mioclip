//! Pure-Rust flattened UI state model (`UiModel`), atomic transaction engine,
//! unified subtree attach/detach lifecycle, and resource budget accounting.
//!
//! No NSH / rendering types appear here so the entire protocol & transaction
//! engine can be verified offline with unit tests.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::ui::ops::{BatchMode, CardNodePatch, NodePropsPatch, PatchField, UiOp, UiUpdate};
use crate::ui::sanitize::{
    MAX_BATCH_OPS, MAX_DEPTH, MAX_NODES, MAX_STATE_BYTES, MAX_TEXT_CHARS, MAX_VIEW_TEXT_BYTES,
    clamp_text, json_byte_size, resolve_image_into_fields, sanitize_action_map,
    sanitize_input_value_with_multiline, sanitize_menu_items, sanitize_node, sanitize_style_ref,
};
use crate::ui::schema::{
    BubbleWindowOpts, CardActionRef, CardActionSpec, CardNode, CardTabItem, NodeStyle,
    ResultCardDoc, ToastSpec,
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
    pub source: Option<String>,
    pub copy_text: Option<String>,
    pub width: Option<f32>,
    pub max_height: Option<f32>,
    pub frameless: bool,
    pub window: BubbleWindowOpts,
    pub styles: HashMap<String, NodeStyle>,
    pub actions: HashMap<String, CardActionSpec>,
    pub shortcuts: HashMap<String, CardActionRef>,
}

impl ViewMeta {
    pub fn from_doc(doc: &ResultCardDoc) -> Self {
        Self {
            title: doc.title.clone(),
            icon: doc.icon.clone(),
            source: doc.source.clone(),
            copy_text: doc.copy_text.clone(),
            width: doc.width,
            max_height: doc.max_height,
            frameless: doc.frameless,
            window: doc.window.clone(),
            styles: doc.styles.clone(),
            actions: doc.actions.clone(),
            shortcuts: doc.shortcuts.clone(),
        }
    }

    pub fn resolve_action<'a>(&'a self, r: &'a CardActionRef) -> Option<&'a CardActionSpec> {
        match r {
            CardActionRef::Inline(spec) => Some(spec),
            CardActionRef::Named(name) => self.actions.get(name),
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
    PushView(Box<ResultCardDoc>),
    PopView,
    PopAndReplace(Box<ResultCardDoc>),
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
    pub nodes: HashMap<NodeKey, CardNode>,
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
    /// Builds a `UiModel` from a `ResultCardDoc` starting at `start_key` so
    /// replacing a document never collides with previously mounted `NodeKey`s.
    pub fn from_doc_with_start_key(doc: ResultCardDoc, start_key: u64) -> Result<Self, UiTxError> {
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

    /// Builds a `UiModel` from a `ResultCardDoc`, sanitizing and honoring V1
    /// duplicate-ID tolerance (warn + preserve first registration).
    pub fn from_doc(doc: ResultCardDoc) -> Result<Self, UiTxError> {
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
    fn attach_subtree(
        &mut self,
        mut node: CardNode,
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
        let mut owned_children: Vec<CardNode> = Vec::new();
        let mut owned_tab_children: Vec<Vec<CardNode>> = Vec::new();
        match &mut node {
            CardNode::Row { children, .. }
            | CardNode::Col { children, .. }
            | CardNode::Canvas { children, .. }
            | CardNode::Scroll { children, .. }
            | CardNode::Group { children, .. } => {
                owned_children = std::mem::take(children);
            }
            CardNode::Tabs { tabs, .. } => {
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
            CardNode::Input { common, value, .. } | CardNode::Select { common, value, .. } => {
                if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                    self.form_values
                        .insert(id.to_owned(), Value::String(value.clone()));
                    res.form_dirty = true;
                }
            }
            CardNode::Toggle {
                common, checked, ..
            } => {
                if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                    self.form_values
                        .insert(id.to_owned(), Value::Bool(*checked));
                    res.form_dirty = true;
                }
            }
            CardNode::Group { collapsed, .. } => {
                self.collapsed.insert(key, *collapsed);
            }
            CardNode::Tabs {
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
            CardNode::Scroll {
                keyboard_nav: true, ..
            }
            | CardNode::Col {
                keyboard_nav: true, ..
            } => {
                self.active_list_key.insert(key, None);
            }
            _ => {}
        }

        // Register tab IDs sharing the view-wide ID namespace before attaching tab children.
        let tab_ids: Vec<(usize, String)> = match &node {
            CardNode::Tabs { tabs, .. } => tabs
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
            CardNode::Row { .. }
                | CardNode::Col { .. }
                | CardNode::Canvas { .. }
                | CardNode::Scroll { .. }
                | CardNode::Group { .. }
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
    fn detach_subtree(&mut self, key: NodeKey, res: &mut ApplyResult) {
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
                CardNode::Input { common, .. }
                | CardNode::Select { common, .. }
                | CardNode::Toggle { common, .. } => {
                    if let Some(id) = common.id.as_deref()
                        && !self.id_to_key.contains_key(id)
                    {
                        self.form_values.remove(id);
                        res.form_dirty = true;
                    }
                }
                CardNode::Tabs { common, tabs, .. } => {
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

    fn bump_external_value_rev(&mut self, key: NodeKey, res: &mut ApplyResult) {
        let rev = self.external_value_revs.entry(key).or_insert(0);
        *rev += 1;
        res.external_value_keys.insert(key);
    }

    fn is_container_node(node: &CardNode) -> bool {
        matches!(
            node,
            CardNode::Row { .. }
                | CardNode::Col { .. }
                | CardNode::Canvas { .. }
                | CardNode::Scroll { .. }
                | CardNode::Group { .. }
        )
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

    fn apply_single_op(&mut self, op: UiOp, res: &mut ApplyResult) -> Result<(), UiTxError> {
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
                let dir = if to == "top" { "top" } else { "bottom" }.to_owned();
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

    fn apply_patch_node(
        &mut self,
        id: &str,
        mut patch: NodePropsPatch,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        if let PatchField::Set(style) = &mut patch.style {
            let mut opt = Some(style.clone());
            sanitize_style_ref(&mut opt);
            if let Some(clean) = opt {
                *style = clean;
            }
        }

        // Check tab-panel target first (`tab.id`).
        if let Some(&(tabs_key, tab_idx)) = self.tab_id_to_slot.get(id) {
            let Some(CardNode::Tabs { tabs, .. }) = self.nodes.get_mut(&tabs_key) else {
                return Err(UiTxError::MissingTarget(id.to_owned()));
            };
            let Some(tab) = tabs.get_mut(tab_idx) else {
                return Err(UiTxError::MissingTarget(id.to_owned()));
            };
            let old_bytes = tab.label.len();
            if let PatchField::Set(mut lbl) = patch.label {
                clamp_text(&mut lbl);
                tab.label = lbl;
            } else if let Some(mut title) = patch.title {
                clamp_text(&mut title);
                tab.label = title;
            }
            if let Some(d) = patch.disabled {
                tab.disabled = d;
            }
            let new_bytes = tab.label.len();
            self.adjust_text_bytes(old_bytes, new_bytes)?;
            res.dirty_nodes.insert(tabs_key);
            return Ok(());
        }

        let key = *self
            .id_to_key
            .get(id)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;

        let old_vis = self
            .nodes
            .get(&key)
            .map(CardNode::visibility)
            .unwrap_or_default();
        let old_bytes = self
            .nodes
            .get(&key)
            .map(CardNode::text_byte_len)
            .unwrap_or(0);

        let mut new_collapsed: Option<bool> = None;
        let mut new_active_tab: Option<usize> = None;
        let mut new_form_val: Option<Value> = None;
        let mut bump_ext_rev = false;

        let node = self
            .nodes
            .get_mut(&key)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;

        // Common fields.
        if let Some(common) = node.common_mut() {
            if let Some(h) = patch.hidden {
                common.hidden = h;
            }
            match patch.style.clone() {
                PatchField::Absent => {}
                PatchField::Clear => common.style = None,
                PatchField::Set(st) => common.style = Some(st),
            }
        }

        match node {
            CardNode::Group {
                title,
                status,
                collapsed,
                ..
            } => {
                if let Some(mut t) = patch.title {
                    clamp_text(&mut t);
                    *title = t;
                }
                match patch.status {
                    PatchField::Absent => {}
                    PatchField::Clear => *status = None,
                    PatchField::Set(s) => *status = Some(s),
                }
                if let Some(c) = patch.collapsed {
                    *collapsed = c;
                    new_collapsed = Some(c);
                }
            }
            CardNode::Tabs { value, tabs, .. } => {
                if let PatchField::Set(Value::String(v)) = patch.value {
                    *value = v.clone();
                    if let Some(idx) = tabs.iter().position(|t| t.id == v) {
                        new_active_tab = Some(idx);
                    }
                    new_form_val = Some(Value::String(v));
                    bump_ext_rev = true;
                }
            }
            CardNode::ListItem {
                title,
                subtitle,
                trailing,
                search_text,
                selected,
                disabled,
                ..
            } => {
                if let Some(mut t) = patch.title {
                    clamp_text(&mut t);
                    *title = t;
                }
                match patch.subtitle {
                    PatchField::Absent => {}
                    PatchField::Clear => *subtitle = None,
                    PatchField::Set(mut sub) => {
                        clamp_text(&mut sub);
                        *subtitle = (!sub.is_empty()).then_some(sub);
                    }
                }
                match patch.trailing {
                    PatchField::Absent => {}
                    PatchField::Clear => *trailing = None,
                    PatchField::Set(mut tr) => {
                        clamp_text(&mut tr);
                        *trailing = (!tr.is_empty()).then_some(tr);
                    }
                }
                match patch.search_text {
                    PatchField::Absent => {}
                    PatchField::Clear => *search_text = None,
                    PatchField::Set(mut st) => {
                        clamp_text(&mut st);
                        *search_text = (!st.is_empty()).then_some(st);
                    }
                }
                if let Some(sel) = patch.selected {
                    *selected = sel;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
            }
            CardNode::Text { text, tone, .. } => {
                if let Some(mut t) = patch.text {
                    clamp_text(&mut t);
                    *text = t;
                } else if let Some(add) = patch.append_text {
                    let combined_chars = text.chars().count() + add.chars().count();
                    if combined_chars > MAX_TEXT_CHARS {
                        return Err(UiTxError::BudgetExceeded(format!(
                            "node `{id}` text exceeds MAX_TEXT_CHARS ({MAX_TEXT_CHARS})"
                        )));
                    }
                    text.push_str(&add);
                }
                match patch.tone {
                    PatchField::Absent => {}
                    PatchField::Clear => *tone = None,
                    PatchField::Set(t) => *tone = Some(t),
                }
            }
            CardNode::Markdown { text, .. } => {
                if let Some(mut t) = patch.text {
                    clamp_text(&mut t);
                    *text = t;
                } else if let Some(add) = patch.append_text {
                    let combined_chars = text.chars().count() + add.chars().count();
                    if combined_chars > MAX_TEXT_CHARS {
                        return Err(UiTxError::BudgetExceeded(format!(
                            "node `{id}` text exceeds MAX_TEXT_CHARS ({MAX_TEXT_CHARS})"
                        )));
                    }
                    text.push_str(&add);
                }
            }
            CardNode::Progress {
                value, label, tone, ..
            } => {
                match patch.value {
                    PatchField::Absent => {}
                    PatchField::Clear => *value = None,
                    PatchField::Set(Value::Number(n)) => {
                        let f = n.as_f64().unwrap_or(0.0) as f32;
                        if !f.is_finite() {
                            return Err(UiTxError::InvalidPatch(
                                "progress value must be finite".to_owned(),
                            ));
                        }
                        *value = Some(f.clamp(0.0, 1.0));
                    }
                    PatchField::Set(other) => {
                        return Err(UiTxError::InvalidPatch(format!(
                            "progress value must be a number or null, got {other}"
                        )));
                    }
                }
                match patch.label {
                    PatchField::Absent => {}
                    PatchField::Clear => *label = None,
                    PatchField::Set(mut l) => {
                        clamp_text(&mut l);
                        *label = (!l.is_empty()).then_some(l);
                    }
                }
                match patch.tone {
                    PatchField::Absent => {}
                    PatchField::Clear => *tone = None,
                    PatchField::Set(t) => *tone = Some(t),
                }
            }
            CardNode::Button {
                label,
                variant,
                disabled,
                ..
            } => {
                match patch.label {
                    PatchField::Absent => {}
                    PatchField::Clear => *label = None,
                    PatchField::Set(mut l) => {
                        clamp_text(&mut l);
                        *label = Some(l);
                    }
                }
                match patch.variant {
                    PatchField::Absent => {}
                    PatchField::Clear => *variant = None,
                    PatchField::Set(mut v) => {
                        clamp_text(&mut v);
                        *variant = Some(v);
                    }
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
            }
            CardNode::Menu {
                label,
                variant,
                disabled,
                items,
                ..
            } => {
                match patch.label {
                    PatchField::Absent => {}
                    PatchField::Clear => *label = None,
                    PatchField::Set(mut l) => {
                        clamp_text(&mut l);
                        *label = Some(l);
                    }
                }
                match patch.variant {
                    PatchField::Absent => {}
                    PatchField::Clear => *variant = None,
                    PatchField::Set(mut v) => {
                        clamp_text(&mut v);
                        *variant = Some(v);
                    }
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
                if let Some(mut next_items) = patch.items {
                    sanitize_menu_items(&mut next_items);
                    *items = next_items;
                }
            }
            CardNode::Image {
                src,
                svg,
                data_uri,
                file_path,
                remote_url,
                ..
            } => {
                if let Some(new_src) = patch.src {
                    *src = new_src.clone();
                    resolve_image_into_fields(&new_src, svg, data_uri, file_path, remote_url);
                }
            }
            CardNode::Input {
                value,
                disabled,
                input_type,
                max_length,
                multiline,
                ..
            } => {
                if let PatchField::Set(val) = patch.value {
                    let s = match val {
                        Value::String(s) => s,
                        Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    let clean = sanitize_input_value_with_multiline(
                        &s,
                        input_type.as_deref(),
                        *max_length,
                        *multiline,
                    );
                    *value = clean.clone();
                    new_form_val = Some(Value::String(clean));
                    bump_ext_rev = true;
                } else if let PatchField::Clear = patch.value {
                    value.clear();
                    new_form_val = Some(Value::String(String::new()));
                    bump_ext_rev = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
            }
            CardNode::Select {
                value,
                options,
                disabled,
                ..
            } => {
                if let PatchField::Set(Value::String(v)) = patch.value {
                    *value = v.clone();
                    new_form_val = Some(Value::String(v));
                    bump_ext_rev = true;
                }
                if let Some(opts) = patch.options {
                    *options = opts;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
            }
            CardNode::Toggle {
                label,
                checked,
                disabled,
                ..
            } => {
                match patch.label {
                    PatchField::Absent => {}
                    PatchField::Clear => *label = None,
                    PatchField::Set(mut l) => {
                        clamp_text(&mut l);
                        *label = Some(l);
                    }
                }
                if let Some(c) = patch.checked {
                    *checked = c;
                    new_form_val = Some(Value::Bool(c));
                    bump_ext_rev = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
            }
            CardNode::Row { .. }
            | CardNode::Col { .. }
            | CardNode::Canvas { .. }
            | CardNode::Scroll { .. }
            | CardNode::Icon { .. }
            | CardNode::Divider { .. }
            | CardNode::Spacer { .. }
            | CardNode::Unknown => {}
        }

        let new_vis = self
            .nodes
            .get(&key)
            .map(CardNode::visibility)
            .unwrap_or_default();
        let new_bytes = self
            .nodes
            .get(&key)
            .map(CardNode::text_byte_len)
            .unwrap_or(0);
        self.adjust_text_bytes(old_bytes, new_bytes)?;

        if let Some(c) = new_collapsed {
            self.collapsed.insert(key, c);
        }
        if let Some(idx) = new_active_tab {
            self.active_tab.insert(key, idx);
        }
        if let Some(fv) = new_form_val {
            self.form_values.insert(id.to_owned(), fv);
            res.form_dirty = true;
        }
        if bump_ext_rev {
            self.bump_external_value_rev(key, res);
        }
        if old_vis.is_visible() && new_vis.is_hidden() {
            res.hidden_keys.push(key);
        }
        res.dirty_nodes.insert(key);
        // If visibility changed on a direct child of a list container, mark parent for nav refresh.
        if old_vis != new_vis
            && let Some(ParentSlot::Container(pk)) = self.parent_of.get(&key).copied()
        {
            res.dirty_containers.insert(pk);
        }
        Ok(())
    }

    fn adjust_text_bytes(&mut self, old_bytes: usize, new_bytes: usize) -> Result<(), UiTxError> {
        let next = self
            .total_text_bytes
            .saturating_sub(old_bytes)
            .saturating_add(new_bytes);
        if next > MAX_VIEW_TEXT_BYTES {
            return Err(UiTxError::BudgetExceeded(format!(
                "view text exceeds {MAX_VIEW_TEXT_BYTES} bytes"
            )));
        }
        self.total_text_bytes = next;
        Ok(())
    }

    fn apply_insert_children(
        &mut self,
        id: &str,
        pos: InsertPosition,
        new_children: Vec<CardNode>,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        if let Some(&(tabs_key, tab_idx)) = self.tab_id_to_slot.get(id) {
            let depth = self.node_depth(tabs_key);
            let mut added_keys = Vec::with_capacity(new_children.len());
            for ch in new_children {
                let ck = self.attach_subtree(
                    ch,
                    ParentSlot::TabPanel { tabs_key, tab_idx },
                    depth + 1,
                    true,
                    res,
                )?;
                added_keys.push(ck);
            }
            let list = self.tab_children.entry((tabs_key, tab_idx)).or_default();
            insert_into_vec(list, pos, added_keys);
            res.dirty_tab_panels.insert((tabs_key, tab_idx));
            return Ok(());
        }

        let key = *self
            .id_to_key
            .get(id)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        let is_container = self.nodes.get(&key).is_some_and(Self::is_container_node);
        if !is_container {
            return Err(UiTxError::InvalidTargetType {
                id: id.to_owned(),
                op: "insertChildren",
            });
        }
        let is_scroll = matches!(self.nodes.get(&key), Some(CardNode::Scroll { .. }));
        let depth = self.node_depth(key);
        let mut added_keys = Vec::with_capacity(new_children.len());
        for ch in new_children {
            let ck = self.attach_subtree(ch, ParentSlot::Container(key), depth + 1, true, res)?;
            added_keys.push(ck);
        }
        let list = self.children.entry(key).or_default();
        insert_into_vec(list, pos, added_keys);
        res.dirty_containers.insert(key);
        if is_scroll && matches!(pos, InsertPosition::Append) {
            res.appended_scrolls.insert(key);
        }
        Ok(())
    }

    fn apply_replace_children(
        &mut self,
        id: &str,
        new_children: Vec<CardNode>,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        if let Some(&(tabs_key, tab_idx)) = self.tab_id_to_slot.get(id) {
            let old = self
                .tab_children
                .remove(&(tabs_key, tab_idx))
                .unwrap_or_default();
            for ck in old {
                self.detach_subtree(ck, res);
            }
            let depth = self.node_depth(tabs_key);
            let mut next_keys = Vec::with_capacity(new_children.len());
            for ch in new_children {
                let ck = self.attach_subtree(
                    ch,
                    ParentSlot::TabPanel { tabs_key, tab_idx },
                    depth + 1,
                    true,
                    res,
                )?;
                next_keys.push(ck);
            }
            self.tab_children.insert((tabs_key, tab_idx), next_keys);
            res.dirty_tab_panels.insert((tabs_key, tab_idx));
            return Ok(());
        }

        let key = *self
            .id_to_key
            .get(id)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        let is_container = self.nodes.get(&key).is_some_and(Self::is_container_node);
        if !is_container {
            return Err(UiTxError::InvalidTargetType {
                id: id.to_owned(),
                op: "replaceChildren",
            });
        }
        let old = self.children.remove(&key).unwrap_or_default();
        for ck in old {
            self.detach_subtree(ck, res);
        }
        let depth = self.node_depth(key);
        let mut next_keys = Vec::with_capacity(new_children.len());
        for ch in new_children {
            let ck = self.attach_subtree(ch, ParentSlot::Container(key), depth + 1, true, res)?;
            next_keys.push(ck);
        }
        self.children.insert(key, next_keys);
        res.dirty_containers.insert(key);
        Ok(())
    }

    fn apply_remove_node(&mut self, id: &str, res: &mut ApplyResult) -> Result<(), UiTxError> {
        let key = *self
            .id_to_key
            .get(id)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        let slot = self
            .parent_of
            .get(&key)
            .copied()
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        match slot {
            ParentSlot::RootHeader => {
                if self.root_header == Some(key) {
                    self.root_header = None;
                    res.root_replaced = true;
                }
            }
            ParentSlot::RootBlocks => {
                self.root_blocks.retain(|k| *k != key);
                res.root_replaced = true;
            }
            ParentSlot::RootFooter => {
                if self.root_footer == Some(key) {
                    self.root_footer = None;
                    res.root_replaced = true;
                }
            }
            ParentSlot::Container(pk) => {
                if let Some(list) = self.children.get_mut(&pk) {
                    list.retain(|k| *k != key);
                }
                res.dirty_containers.insert(pk);
                if let Some(Some(active_k)) = self.active_list_key.get(&pk).copied()
                    && active_k == key
                {
                    let next = self.next_available_list_item(pk, None);
                    self.active_list_key.insert(pk, next);
                }
            }
            ParentSlot::TabPanel { tabs_key, tab_idx } => {
                if let Some(list) = self.tab_children.get_mut(&(tabs_key, tab_idx)) {
                    list.retain(|k| *k != key);
                }
                res.dirty_tab_panels.insert((tabs_key, tab_idx));
            }
        }
        self.detach_subtree(key, res);
        Ok(())
    }

    /// Moves a direct child inside `container_key` from `from_idx` to `to_idx`.
    /// Returns `(moved_item_id, new_order_ids)` on success, or `None` if no-op / out of bounds.
    pub fn reorder_child(
        &mut self,
        container_key: NodeKey,
        from_idx: usize,
        to_idx: usize,
    ) -> Option<(String, Vec<String>)> {
        let list = self.children.get_mut(&container_key)?;
        if from_idx >= list.len() || to_idx >= list.len() || from_idx == to_idx {
            return None;
        }
        let moved = list.remove(from_idx);
        list.insert(to_idx, moved);
        let order_keys = list.clone();
        let moved_id = self
            .nodes
            .get(&moved)
            .and_then(|n| n.id())
            .unwrap_or_default()
            .to_owned();
        let order = order_keys
            .into_iter()
            .map(|k| {
                self.nodes
                    .get(&k)
                    .and_then(|n| n.id())
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        Some((moved_id, order))
    }

    fn apply_replace_node(
        &mut self,
        id: &str,
        node: CardNode,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        let old_key = *self
            .id_to_key
            .get(id)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        let slot = self
            .parent_of
            .get(&old_key)
            .copied()
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        let depth = self.node_depth(old_key);

        // Detach old node first so reusing the same `id` succeeds with a brand-new `NodeKey`.
        self.detach_subtree(old_key, res);
        let new_key = self.attach_subtree(node, slot, depth, true, res)?;

        match slot {
            ParentSlot::RootHeader => {
                self.root_header = Some(new_key);
                res.root_replaced = true;
            }
            ParentSlot::RootBlocks => {
                if let Some(pos) = self.root_blocks.iter().position(|k| *k == old_key) {
                    self.root_blocks[pos] = new_key;
                }
                res.root_replaced = true;
            }
            ParentSlot::RootFooter => {
                self.root_footer = Some(new_key);
                res.root_replaced = true;
            }
            ParentSlot::Container(pk) => {
                if let Some(list) = self.children.get_mut(&pk)
                    && let Some(pos) = list.iter().position(|k| *k == old_key)
                {
                    list[pos] = new_key;
                }
                res.dirty_containers.insert(pk);
            }
            ParentSlot::TabPanel { tabs_key, tab_idx } => {
                if let Some(list) = self.tab_children.get_mut(&(tabs_key, tab_idx))
                    && let Some(pos) = list.iter().position(|k| *k == old_key)
                {
                    list[pos] = new_key;
                }
                res.dirty_tab_panels.insert((tabs_key, tab_idx));
            }
        }
        Ok(())
    }

    fn apply_set_state(
        &mut self,
        value: Value,
        merge: bool,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        let next_state = if merge {
            let mut base = if self.state.is_null() {
                Map::new()
            } else if let Value::Object(map) = self.state.clone() {
                map
            } else {
                return Err(UiTxError::InvalidPatch(
                    "cannot merge into non-object state; pass { merge: false }".to_owned(),
                ));
            };
            let Value::Object(incoming) = value else {
                return Err(UiTxError::InvalidPatch(
                    "setState with merge: true requires an object value".to_owned(),
                ));
            };
            for (k, v) in incoming {
                base.insert(k, v);
            }
            Value::Object(base)
        } else {
            value
        };

        if json_byte_size(&next_state) > MAX_STATE_BYTES {
            return Err(UiTxError::BudgetExceeded(format!(
                "view state exceeds {MAX_STATE_BYTES} bytes"
            )));
        }
        self.state = next_state;
        res.state_dirty = true;
        Ok(())
    }

    /// Returns the first non-disabled, non-hidden direct `listItem` child in `container`.
    fn next_available_list_item(
        &self,
        container: NodeKey,
        _after: Option<NodeKey>,
    ) -> Option<NodeKey> {
        let list = self.children.get(&container)?;
        list.iter().copied().find(|k| {
            matches!(
                self.nodes.get(k),
                Some(CardNode::ListItem { disabled: false, common, .. }) if common.hidden.is_visible()
            )
        })
    }

    /// Returns the live form values snapshot (`ev.values`).
    pub fn form_values_snapshot(&self) -> HashMap<String, Value> {
        self.form_values.clone()
    }

    /// Reconstructs a full nested `ResultCardDoc` from the flattened `UiModel`
    /// (for offline/test inspection and legacy snapshots).
    pub fn to_doc(&self) -> ResultCardDoc {
        let header = self
            .root_header
            .and_then(|k| self.materialize_node(k))
            .map(Box::new);
        let blocks = self
            .root_blocks
            .iter()
            .filter_map(|&k| self.materialize_node(k))
            .collect();
        let footer = self
            .root_footer
            .and_then(|k| self.materialize_node(k))
            .map(Box::new);
        ResultCardDoc {
            title: self.meta.title.clone(),
            icon: self.meta.icon.clone(),
            source: self.meta.source.clone(),
            width: self.meta.width,
            max_height: self.meta.max_height,
            frameless: self.meta.frameless,
            window: self.meta.window.clone(),
            styles: self.meta.styles.clone(),
            actions: self.meta.actions.clone(),
            shortcuts: self.meta.shortcuts.clone(),
            state: self.state.clone(),
            header,
            blocks,
            footer,
            copy_text: self.meta.copy_text.clone(),
            patched_revs: HashMap::new(),
        }
    }

    fn materialize_node(&self, key: NodeKey) -> Option<CardNode> {
        let mut node = self.nodes.get(&key)?.clone();
        match &mut node {
            CardNode::Row { children, .. }
            | CardNode::Col { children, .. }
            | CardNode::Canvas { children, .. }
            | CardNode::Scroll { children, .. }
            | CardNode::Group { children, .. } => {
                if let Some(ckeys) = self.children.get(&key) {
                    *children = ckeys
                        .iter()
                        .filter_map(|&ck| self.materialize_node(ck))
                        .collect();
                }
            }
            CardNode::Tabs { tabs, .. } => {
                for (idx, tab) in tabs.iter_mut().enumerate() {
                    if let Some(ckeys) = self.tab_children.get(&(key, idx)) {
                        tab.children = ckeys
                            .iter()
                            .filter_map(|&ck| self.materialize_node(ck))
                            .collect();
                    }
                }
            }
            _ => {}
        }
        Some(node)
    }

    /// Directly updates a user-edited form value (called natively on Input/Select/Toggle/Tabs edits).
    pub fn set_form_value(&mut self, id: &str, value: Value) {
        self.form_values.insert(id.to_owned(), value);
    }

    /// Directly updates a group's collapsed state (user interaction only — never mutates
    /// declarative `self.nodes` so future diff/sync preserves the user's fold state).
    pub fn set_collapsed(&mut self, key: NodeKey, is_collapsed: bool) {
        self.collapsed.insert(key, is_collapsed);
    }

    /// Directly updates a tabs node's active tab index and form value (user interaction
    /// only — never mutates declarative `self.nodes`).
    pub fn set_active_tab(&mut self, key: NodeKey, idx: usize) {
        self.active_tab.insert(key, idx);
        if let Some(CardNode::Tabs { common, tabs, .. }) = self.nodes.get(&key)
            && let Some(tab) = tabs.get(idx)
            && let Some(id) = common.id.as_deref()
        {
            self.form_values
                .insert(id.to_owned(), Value::String(tab.id.clone()));
        }
    }

    /// Legacy `Signal<ResultCardDoc>` bridge: updates changed properties and
    /// child lists *in place* while keeping matching `NodeKey`s alive so header
    /// inputs, focus, selection, and collapsed siblings are never torn down.
    ///
    /// Returns `None` if root shape changed so the caller can fall back to `Replace`.
    pub fn sync_from_doc_in_place(&mut self, next: &ResultCardDoc) -> Option<ApplyResult> {
        let mut staged = self.clone();
        let mut res = ApplyResult::empty();
        if staged.meta != ViewMeta::from_doc(next) {
            staged.meta = ViewMeta::from_doc(next);
            res.meta_dirty = true;
        }
        if staged.state != next.state {
            staged.state = next.state.clone();
            res.state_dirty = true;
        }
        if staged.root_header.is_some() != next.header.is_some()
            || staged.root_blocks.len() != next.blocks.len()
            || staged.root_footer.is_some() != next.footer.is_some()
        {
            return None;
        }
        if let (Some(hk), Some(hn)) = (staged.root_header, next.header.as_deref()) {
            staged.sync_node_in_place(hk, hn, &next.patched_revs, 0, &mut res)?;
        }
        for (i, bn) in next.blocks.iter().enumerate() {
            let bk = staged.root_blocks[i];
            staged.sync_node_in_place(bk, bn, &next.patched_revs, 0, &mut res)?;
        }
        if let (Some(fk), Some(fn_)) = (staged.root_footer, next.footer.as_deref()) {
            staged.sync_node_in_place(fk, fn_, &next.patched_revs, 0, &mut res)?;
        }
        staged.synced_patched_revs = next.patched_revs.clone();
        *self = staged;
        Some(res)
    }

    fn sync_node_in_place(
        &mut self,
        key: NodeKey,
        next: &CardNode,
        patched_revs: &HashMap<String, u64>,
        depth: usize,
        res: &mut ApplyResult,
    ) -> Option<()> {
        let old = self.nodes.get(&key)?.clone();
        if std::mem::discriminant(&old) != std::mem::discriminant(next) || old.id() != next.id() {
            return None;
        }
        let mut next_shell = next.clone();
        let mut next_children: Option<Vec<CardNode>> = None;
        let mut next_tab_children: Option<Vec<Vec<CardNode>>> = None;
        match &mut next_shell {
            CardNode::Row { children, .. }
            | CardNode::Col { children, .. }
            | CardNode::Canvas { children, .. }
            | CardNode::Scroll { children, .. }
            | CardNode::Group { children, .. } => {
                next_children = Some(std::mem::take(children));
            }
            CardNode::Tabs { tabs, .. } => {
                next_tab_children = Some(
                    tabs.iter_mut()
                        .map(|t| std::mem::take(&mut t.children))
                        .collect(),
                );
            }
            _ => {}
        }

        let id_opt = next_shell.id().map(str::to_owned);
        let bumped = id_opt.as_deref().is_some_and(|id| {
            patched_revs.get(id).copied().unwrap_or(0)
                != self.synced_patched_revs.get(id).copied().unwrap_or(0)
        });
        if old != next_shell || bumped {
            let old_bytes = old.text_byte_len();
            let new_bytes = next_shell.text_byte_len();
            self.adjust_text_bytes(old_bytes, new_bytes).ok()?;
            match (&old, &next_shell) {
                (CardNode::Group { collapsed: oc, .. }, CardNode::Group { collapsed: nc, .. })
                    if oc != nc || bumped =>
                {
                    self.collapsed.insert(key, *nc);
                }
                (
                    CardNode::Tabs {
                        value: ov, tabs, ..
                    },
                    CardNode::Tabs { value: nv, .. },
                ) if ov != nv || bumped => {
                    if let Some(idx) = tabs.iter().position(|t| t.id == *nv) {
                        self.active_tab.insert(key, idx);
                    }
                    if let Some(id) = id_opt.as_deref() {
                        self.form_values
                            .insert(id.to_owned(), Value::String(nv.clone()));
                        res.form_dirty = true;
                    }
                    self.bump_external_value_rev(key, res);
                }
                (CardNode::Input { value: ov, .. }, CardNode::Input { value: nv, .. })
                    if ov != nv || bumped =>
                {
                    if let Some(id) = id_opt.as_deref() {
                        self.form_values
                            .insert(id.to_owned(), Value::String(nv.clone()));
                        res.form_dirty = true;
                    }
                    self.bump_external_value_rev(key, res);
                }
                (CardNode::Select { value: ov, .. }, CardNode::Select { value: nv, .. })
                    if ov != nv || bumped =>
                {
                    if let Some(id) = id_opt.as_deref() {
                        self.form_values
                            .insert(id.to_owned(), Value::String(nv.clone()));
                        res.form_dirty = true;
                    }
                    self.bump_external_value_rev(key, res);
                }
                (CardNode::Toggle { checked: oc, .. }, CardNode::Toggle { checked: nc, .. })
                    if oc != nc || bumped =>
                {
                    if let Some(id) = id_opt.as_deref() {
                        self.form_values.insert(id.to_owned(), Value::Bool(*nc));
                        res.form_dirty = true;
                    }
                    self.bump_external_value_rev(key, res);
                }
                _ => {}
            }
            if old.visibility().is_visible() && next_shell.visibility().is_hidden() {
                res.hidden_keys.push(key);
            }
            self.nodes.insert(key, next_shell);
            res.dirty_nodes.insert(key);
        }

        if let Some(nch) = next_children {
            let cur_keys = self.children.get(&key).cloned().unwrap_or_default();
            if cur_keys.len() == nch.len()
                && cur_keys.iter().zip(nch.iter()).all(|(ck, cn)| {
                    self.nodes.get(ck).is_some_and(|co| {
                        std::mem::discriminant(co) == std::mem::discriminant(cn)
                            && co.id() == cn.id()
                    })
                })
            {
                for (ck, cn) in cur_keys.into_iter().zip(nch.iter()) {
                    self.sync_node_in_place(ck, cn, patched_revs, depth + 1, res)?;
                }
            } else {
                for ck in cur_keys {
                    self.detach_subtree(ck, res);
                }
                let mut rebuilt = Vec::with_capacity(nch.len());
                for cn in nch {
                    let ck = self
                        .attach_subtree(cn, ParentSlot::Container(key), depth + 1, false, res)
                        .ok()?;
                    rebuilt.push(ck);
                }
                self.children.insert(key, rebuilt);
                res.dirty_containers.insert(key);
            }
        }

        if let Some(tab_lists) = next_tab_children {
            for (tidx, nch) in tab_lists.into_iter().enumerate() {
                let cur_keys = self
                    .tab_children
                    .get(&(key, tidx))
                    .cloned()
                    .unwrap_or_default();
                if cur_keys.len() == nch.len()
                    && cur_keys.iter().zip(nch.iter()).all(|(ck, cn)| {
                        self.nodes.get(ck).is_some_and(|co| {
                            std::mem::discriminant(co) == std::mem::discriminant(cn)
                                && co.id() == cn.id()
                        })
                    })
                {
                    for (ck, cn) in cur_keys.into_iter().zip(nch.iter()) {
                        self.sync_node_in_place(ck, cn, patched_revs, depth + 1, res)?;
                    }
                } else {
                    for ck in cur_keys {
                        self.detach_subtree(ck, res);
                    }
                    let mut rebuilt = Vec::with_capacity(nch.len());
                    for cn in nch {
                        let ck = self
                            .attach_subtree(
                                cn,
                                ParentSlot::TabPanel {
                                    tabs_key: key,
                                    tab_idx: tidx,
                                },
                                depth + 1,
                                false,
                                res,
                            )
                            .ok()?;
                        rebuilt.push(ck);
                    }
                    self.tab_children.insert((key, tidx), rebuilt);
                    res.dirty_tab_panels.insert((key, tidx));
                }
            }
        }

        Some(())
    }

    /// Looks up a tab item metadata slice without cloning children.
    pub fn tab_item(&self, tabs_key: NodeKey, idx: usize) -> Option<&CardTabItem> {
        match self.nodes.get(&tabs_key) {
            Some(CardNode::Tabs { tabs, .. }) => tabs.get(idx),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum InsertPosition {
    Append,
    Prepend,
    At(usize),
}

fn insert_into_vec(list: &mut Vec<NodeKey>, pos: InsertPosition, mut added: Vec<NodeKey>) {
    match pos {
        InsertPosition::Append => list.extend(added),
        InsertPosition::Prepend => {
            added.extend(std::mem::take(list));
            *list = added;
        }
        InsertPosition::At(index) => {
            let at = index.min(list.len());
            list.splice(at..at, added);
        }
    }
}

// ---------------------------------------------------------------------------
// V1 compatibility `ResultCardDoc::apply_patch`
// ---------------------------------------------------------------------------

impl ResultCardDoc {
    /// Applies a V1-compatible partial patch to the node matching `target_id`.
    pub fn apply_patch(&mut self, target_id: &str, mut patch: CardNodePatch) -> bool {
        let mut count = 0usize;
        sanitize_style_ref(&mut patch.style);
        if let Some(sub) = &mut patch.subtitle {
            clamp_text(sub);
        }
        if let Some(tr) = &mut patch.trailing {
            clamp_text(tr);
        }
        if let Some(rep) = &mut patch.replace
            && sanitize_node(rep, 1, &mut count).is_err()
        {
            return false;
        }
        if let Some(children) = &mut patch.children {
            for ch in children {
                if sanitize_node(ch, 1, &mut count).is_err() {
                    return false;
                }
            }
        }
        let bump_value = patch.value.is_some() || patch.checked.is_some();
        let bump_collapsed = patch.collapsed.is_some();
        let applied = if let Some(header) = &mut self.header
            && v1_patch_node_recursive(header, target_id, &patch)
        {
            true
        } else if self
            .blocks
            .iter_mut()
            .any(|block| v1_patch_node_recursive(block, target_id, &patch))
        {
            true
        } else if let Some(footer) = &mut self.footer
            && v1_patch_node_recursive(footer, target_id, &patch)
        {
            true
        } else {
            false
        };
        if applied && (bump_value || bump_collapsed) {
            let rev = self.patched_revs.entry(target_id.to_owned()).or_insert(0);
            *rev += 1;
        }
        applied
    }
}

fn v1_apply_text_patch(target: &mut String, patch: &CardNodePatch) {
    if let Some(t) = &patch.text {
        *target = t.clone();
        clamp_text(target);
    } else if let Some(add) = &patch.append_text {
        target.push_str(add);
        clamp_text(target);
    }
}

fn v1_patch_node_recursive(node: &mut CardNode, target_id: &str, patch: &CardNodePatch) -> bool {
    if node.id() == Some(target_id) {
        if let Some(replacement) = &patch.replace {
            *node = (**replacement).clone();
            return true;
        }
        if let Some(common) = node.common_mut() {
            if let Some(h) = patch.hidden {
                common.hidden = h;
            }
            if let Some(st) = &patch.style {
                common.style = Some(st.clone());
            }
        }
        match node {
            CardNode::Group {
                title,
                status,
                collapsed,
                children,
                ..
            } => {
                if let Some(t) = &patch.title {
                    *title = t.clone();
                    clamp_text(title);
                }
                if let Some(s) = &patch.status {
                    *status = Some(s.clone());
                }
                if let Some(c) = patch.collapsed {
                    *collapsed = c;
                }
                if let Some(ch) = &patch.children {
                    *children = ch.clone();
                }
                return true;
            }
            CardNode::Tabs { value, .. } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(v) = &patch.value {
                    *value = v.clone();
                    hit = true;
                }
                return hit;
            }
            CardNode::ListItem {
                title,
                subtitle,
                trailing,
                selected,
                disabled,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(t) = &patch.title {
                    *title = t.clone();
                    clamp_text(title);
                    hit = true;
                }
                if let Some(sub) = &patch.subtitle {
                    let mut s = sub.clone();
                    clamp_text(&mut s);
                    *subtitle = (!s.is_empty()).then_some(s);
                    hit = true;
                }
                if let Some(tr) = &patch.trailing {
                    let mut s = tr.clone();
                    clamp_text(&mut s);
                    *trailing = (!s.is_empty()).then_some(s);
                    hit = true;
                }
                if let Some(sel) = patch.selected {
                    *selected = sel;
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            CardNode::Row { children, .. }
            | CardNode::Col { children, .. }
            | CardNode::Canvas { children, .. }
            | CardNode::Scroll { children, .. } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(ch) = &patch.children {
                    *children = ch.clone();
                    hit = true;
                }
                return hit;
            }
            CardNode::Text { text, .. } | CardNode::Markdown { text, .. } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if patch.text.is_some() || patch.append_text.is_some() {
                    v1_apply_text_patch(text, patch);
                    hit = true;
                }
                return hit;
            }
            CardNode::Progress { value, label, .. } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(v) = &patch.value
                    && let Ok(f) = v.parse::<f32>()
                {
                    *value = Some(f.clamp(0.0, 1.0));
                    hit = true;
                }
                if let Some(l) = &patch.label {
                    *label = Some(l.clone());
                    hit = true;
                }
                return hit;
            }
            CardNode::Icon { .. } | CardNode::Divider { .. } => {
                return patch.hidden.is_some() || patch.style.is_some();
            }
            CardNode::Spacer { .. } => {
                return patch.hidden.is_some();
            }
            CardNode::Button {
                label,
                variant,
                disabled,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(l) = &patch.label {
                    *label = Some(l.clone());
                    hit = true;
                }
                if let Some(v) = &patch.variant {
                    *variant = Some(v.clone());
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            CardNode::Menu {
                label,
                variant,
                disabled,
                items,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(l) = &patch.label {
                    *label = Some(l.clone());
                    hit = true;
                }
                if let Some(v) = &patch.variant {
                    *variant = Some(v.clone());
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                if let Some(next_items) = &patch.items {
                    let mut clean = next_items.clone();
                    sanitize_menu_items(&mut clean);
                    *items = clean;
                    hit = true;
                }
                return hit;
            }
            CardNode::Image {
                src,
                svg,
                data_uri,
                file_path,
                remote_url,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(new_src) = &patch.src {
                    *src = new_src.clone();
                    resolve_image_into_fields(new_src, svg, data_uri, file_path, remote_url);
                    hit = true;
                }
                return hit;
            }
            CardNode::Input {
                value,
                disabled,
                input_type,
                max_length,
                multiline,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(v) = &patch.value {
                    *value = sanitize_input_value_with_multiline(
                        v,
                        input_type.as_deref(),
                        *max_length,
                        *multiline,
                    );
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            CardNode::Select {
                value,
                options,
                disabled,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(v) = &patch.value {
                    *value = v.clone();
                    hit = true;
                }
                if let Some(opts) = &patch.options {
                    *options = opts.clone();
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            CardNode::Toggle {
                label,
                checked,
                disabled,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(l) = &patch.label {
                    *label = Some(l.clone());
                    hit = true;
                }
                if let Some(c) = patch.checked {
                    *checked = c;
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            CardNode::Unknown => return false,
        }
    }

    match node {
        CardNode::Row { children, .. }
        | CardNode::Col { children, .. }
        | CardNode::Canvas { children, .. }
        | CardNode::Scroll { children, .. }
        | CardNode::Group { children, .. } => {
            for ch in children {
                if v1_patch_node_recursive(ch, target_id, patch) {
                    return true;
                }
            }
        }
        CardNode::Tabs { tabs, .. } => {
            for tab in tabs {
                if tab.id == target_id {
                    let mut hit = false;
                    if let Some(lbl) = patch.label.as_ref().or(patch.title.as_ref()) {
                        tab.label = lbl.clone();
                        clamp_text(&mut tab.label);
                        hit = true;
                    }
                    if let Some(d) = patch.disabled {
                        tab.disabled = d;
                        hit = true;
                    }
                    if let Some(ch) = &patch.children {
                        tab.children = ch.clone();
                        hit = true;
                    }
                    return hit;
                }
                for ch in &mut tab.children {
                    if v1_patch_node_recursive(ch, target_id, patch) {
                        return true;
                    }
                }
            }
        }
        _ => {}
    }
    false
}

#[allow(dead_code)]
fn _keep_sanitize_action_map_used() {
    let _ = sanitize_action_map;
}

#[cfg(test)]
mod reorder_tests {
    use super::*;

    #[test]
    fn reorder_child_moves_items_and_rejects_noop_or_oob() {
        let doc: ResultCardDoc = serde_json::from_value(serde_json::json!({
            "blocks": [
                {
                    "type": "col",
                    "id": "list",
                    "reorderable": true,
                    "on": { "reorder": { "action": "on_reorder" } },
                    "children": [
                        { "type": "text", "id": "a", "text": "A" },
                        { "type": "text", "id": "b", "text": "B" },
                        { "type": "text", "id": "c", "text": "C" }
                    ]
                }
            ]
        }))
        .unwrap();
        let mut model = UiModel::from_doc(doc).unwrap();
        let list_key = model.id_to_key["list"];

        // Forward move: a -> index 2 => [b, c, a]
        assert_eq!(
            model.reorder_child(list_key, 0, 2),
            Some((
                "a".to_owned(),
                vec!["b".to_owned(), "c".to_owned(), "a".to_owned()]
            ))
        );
        // Backward move: a -> index 0 => [a, b, c]
        assert_eq!(
            model.reorder_child(list_key, 2, 0),
            Some((
                "a".to_owned(),
                vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
            ))
        );
        // No-op & out-of-bounds
        assert_eq!(model.reorder_child(list_key, 1, 1), None);
        assert_eq!(model.reorder_child(list_key, 0, 5), None);
        assert_eq!(model.reorder_child(list_key, 5, 0), None);
    }
}
