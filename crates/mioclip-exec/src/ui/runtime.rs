//! Runtime envelope ownership, execution registry (generation handoff + latest-wins
//! conflict policy), and multi-view `UiSession` navigation stack.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::ui::model::{ApplyResult, UiModel, UiModelEffect, UiTxError};
use crate::ui::ops::UiUpdate;
use crate::ui::sanitize::MAX_VIEW_STACK;
use crate::ui::schema::ResultCardDoc;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindowId(pub u64);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ViewId(pub u64);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExecutionId(pub u64);

/// Internal update envelope binding every UI update to the exact window, view,
/// document generation, script execution, and monotonic sequence that emitted it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiEnvelope {
    pub window_id: WindowId,
    pub view_id: ViewId,
    pub generation: u64,
    pub execution_id: ExecutionId,
    pub sequence: u64,
    pub update: UiUpdate,
    #[serde(default)]
    pub single_entry_ignore_missing: bool,
}

#[derive(Debug, Clone)]
struct ExecutionEntry {
    view_id: ViewId,
    bound_generation: u64,
    source_key: Option<String>,
    last_sequence: u64,
    cancel: Arc<AtomicBool>,
}

/// Tracks active script executions per window, enforcing cancellation, strict
/// per-execution sequence ordering, and generation handoff across `Replace`.
#[derive(Debug, Clone, Default)]
pub struct ExecutionRegistry {
    next_id: u64,
    entries: HashMap<ExecutionId, ExecutionEntry>,
    latest_registered_by_view: HashMap<ViewId, u64>,
}

impl ExecutionRegistry {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            entries: HashMap::new(),
            latest_registered_by_view: HashMap::new(),
        }
    }

    /// Starts a new script execution on `(view_id, generation)`.
    ///
    /// Default conflict policy (RFC §5.3): if `source_key` matches an active
    /// execution on the same `view_id`, cancels the prior execution (`latest-wins`).
    pub fn begin_execution(
        &mut self,
        view_id: ViewId,
        generation: u64,
        source_key: Option<String>,
    ) -> (ExecutionId, Arc<AtomicBool>) {
        if let Some(sk) = source_key.as_deref() {
            let stale: Vec<ExecutionId> = self
                .entries
                .iter()
                .filter(|(_, e)| e.view_id == view_id && e.source_key.as_deref() == Some(sk))
                .map(|(id, _)| *id)
                .collect();
            for id in stale {
                if let Some(e) = self.entries.remove(&id) {
                    e.cancel.store(true, Ordering::Release);
                }
            }
        }
        let id = ExecutionId(self.next_id);
        self.next_id += 1;
        self.latest_registered_by_view
            .entry(view_id)
            .and_modify(|v| *v = (*v).max(id.0))
            .or_insert(id.0);
        let cancel = Arc::new(AtomicBool::new(false));
        self.entries.insert(
            id,
            ExecutionEntry {
                view_id,
                bound_generation: generation,
                source_key,
                last_sequence: 0,
                cancel: Arc::clone(&cancel),
            },
        );
        (id, cancel)
    }

    /// Explicitly registers a pre-allocated execution ID (used when the host spawns
    /// a worker thread before the UI thread receives the first envelope).
    ///
    /// Enforces `latest-wins`: if a strictly newer execution ID has already been
    /// registered for `view_id`, older IDs are ignored and never resurrected.
    pub fn ensure_registered(&mut self, exec_id: ExecutionId, view_id: ViewId, generation: u64) {
        if self.entries.contains_key(&exec_id) {
            return;
        }
        let latest = self
            .latest_registered_by_view
            .get(&view_id)
            .copied()
            .unwrap_or(0);
        if exec_id.0 <= latest {
            return;
        }
        self.latest_registered_by_view.insert(view_id, exec_id.0);
        self.cancel_view(view_id, Some(exec_id));
        self.next_id = self.next_id.max(exec_id.0.saturating_add(1));
        self.entries.insert(
            exec_id,
            ExecutionEntry {
                view_id,
                bound_generation: generation,
                source_key: None,
                last_sequence: 0,
                cancel: Arc::new(AtomicBool::new(false)),
            },
        );
    }

    /// Cancels all executions bound to `view_id`, optionally sparing `except`.
    pub fn cancel_view(&mut self, view_id: ViewId, except: Option<ExecutionId>) {
        let to_cancel: Vec<ExecutionId> = self
            .entries
            .iter()
            .filter(|(id, e)| e.view_id == view_id && except != Some(**id))
            .map(|(id, _)| *id)
            .collect();
        for id in to_cancel {
            if let Some(e) = self.entries.remove(&id) {
                e.cancel.store(true, Ordering::Release);
            }
        }
    }

    /// Cancels all active executions in the window.
    pub fn cancel_all(&mut self) {
        for (_, e) in self.entries.drain() {
            e.cancel.store(true, Ordering::Release);
        }
    }

    /// Checks whether `env` is authorized to apply to `view_generation`.
    ///
    /// Supports **generation handoff**: if `env.execution_id` previously executed a
    /// successful `Replace` on `env.view_id`, its `bound_generation` was updated to
    /// the new `view_generation`, so subsequent envelopes from that same execution
    /// with the pre-send `generation` remain valid while stale executions are rejected.
    pub fn is_valid(&self, env: &UiEnvelope, view_generation: u64) -> bool {
        let Some(entry) = self.entries.get(&env.execution_id) else {
            return false;
        };
        if entry.cancel.load(Ordering::Acquire) {
            return false;
        }
        if entry.view_id != env.view_id {
            return false;
        }
        if env.sequence <= entry.last_sequence && env.sequence != 0 {
            return false;
        }
        env.generation == view_generation || entry.bound_generation == view_generation
    }

    fn mark_sequence(&mut self, exec_id: ExecutionId, sequence: u64) {
        if let Some(entry) = self.entries.get_mut(&exec_id)
            && sequence > entry.last_sequence
        {
            entry.last_sequence = sequence;
        }
    }

    fn handoff_generation(&mut self, exec_id: ExecutionId, view_id: ViewId, new_generation: u64) {
        if let Some(entry) = self.entries.get_mut(&exec_id) {
            entry.bound_generation = new_generation;
        }
        self.cancel_view(view_id, Some(exec_id));
    }

    pub fn is_cancelled(&self, exec_id: ExecutionId) -> bool {
        self.entries
            .get(&exec_id)
            .is_none_or(|e| e.cancel.load(Ordering::Acquire))
    }

    pub fn active_count(&self) -> usize {
        self.entries.len()
    }
}

/// One mounted page in a window's navigation stack.
#[derive(Debug, Clone)]
pub struct ViewInstance {
    pub id: ViewId,
    pub generation: u64,
    pub model: UiModel,
}

/// Result of routing a `UiEnvelope` through `UiSession::apply_envelope`.
#[derive(Debug, Clone)]
pub enum EnvelopeOutcome {
    Applied {
        view_id: ViewId,
        generation: u64,
        result: Box<ApplyResult>,
        pushed_view: Option<ViewId>,
        popped_view: Option<ViewId>,
        replaced_parent_view: Option<ViewId>,
        replaced_parent_result: Option<Box<ApplyResult>>,
        closed: bool,
    },
    Dropped(&'static str),
    Rejected(UiTxError),
}

/// Window-scoped runtime session holding the `ViewStack` (max depth 4) and `ExecutionRegistry`.
#[derive(Debug, Clone)]
pub struct UiSession {
    pub window_id: WindowId,
    pub closed: bool,
    pub stack: Vec<ViewInstance>,
    next_view_id: u64,
    pub executions: ExecutionRegistry,
}

impl UiSession {
    pub fn next_view_id(&self) -> u64 {
        self.next_view_id
    }
    pub fn new(window_id: WindowId, initial_doc: ResultCardDoc) -> Result<Self, UiTxError> {
        let model = UiModel::from_doc(initial_doc)?;
        Ok(Self {
            window_id,
            closed: false,
            stack: vec![ViewInstance {
                id: ViewId(1),
                generation: 1,
                model,
            }],
            next_view_id: 2,
            executions: ExecutionRegistry::new(),
        })
    }

    /// Creates a session whose initial root view has the explicit `view_id` and `generation`.
    pub fn with_root_view(
        window_id: WindowId,
        view_id: ViewId,
        generation: u64,
        initial_doc: ResultCardDoc,
    ) -> Result<Self, UiTxError> {
        let model = UiModel::from_doc(initial_doc)?;
        Ok(Self {
            window_id,
            closed: false,
            stack: vec![ViewInstance {
                id: view_id,
                generation,
                model,
            }],
            next_view_id: view_id.0.saturating_add(1),
            executions: ExecutionRegistry::new(),
        })
    }

    pub fn top(&self) -> Option<&ViewInstance> {
        self.stack.last()
    }

    pub fn top_mut(&mut self) -> Option<&mut ViewInstance> {
        self.stack.last_mut()
    }

    pub fn view_by_id(&self, id: ViewId) -> Option<&ViewInstance> {
        self.stack.iter().find(|v| v.id == id)
    }

    pub fn view_by_id_mut(&mut self, id: ViewId) -> Option<&mut ViewInstance> {
        self.stack.iter_mut().find(|v| v.id == id)
    }

    /// Registers a pre-allocated host execution only after validating window/view/generation
    /// ownership, so stale-generation or wrong-window envelopes can never cancel an active stream.
    pub fn ensure_execution_for_envelope(&mut self, env: &UiEnvelope) {
        if self.closed || env.window_id != self.window_id {
            return;
        }
        let Some(view) = self.stack.iter().find(|v| v.id == env.view_id) else {
            return;
        };
        if env.generation != view.generation {
            return;
        }
        self.executions
            .ensure_registered(env.execution_id, env.view_id, env.generation);
    }

    pub fn stack_depth(&self) -> usize {
        self.stack.len()
    }

    /// Routes an envelope strictly to its originating `view_id`, enforcing window
    /// ownership, execution validity, generation handoff, atomic transactions, and
    /// post-commit lifecycle transitions.
    pub fn apply_envelope(&mut self, env: UiEnvelope) -> EnvelopeOutcome {
        if self.closed {
            return EnvelopeOutcome::Dropped("window closed");
        }
        if env.window_id != self.window_id {
            return EnvelopeOutcome::Dropped("window id mismatch");
        }
        let Some(pos) = self.stack.iter().position(|v| v.id == env.view_id) else {
            return EnvelopeOutcome::Dropped("view no longer in stack");
        };
        let view_gen = self.stack[pos].generation;

        // Note: if the envelope is from a pre-registered host execution not yet inserted,
        // callers should register it via `executions.ensure_registered(...)` or
        // `executions.begin_execution(...)` first so unknown/stale executions are rejected.
        if !self.executions.is_valid(&env, view_gen) {
            return EnvelopeOutcome::Dropped("stale or cancelled execution");
        }

        let is_replace = matches!(env.update, UiUpdate::Replace { .. });
        // Stage mutations on a clone so lifecycle validation failures (e.g. MAX_VIEW_STACK)
        // never leave partial model changes committed.
        let mut staged_model = self.stack[pos].model.clone();
        let apply_res =
            staged_model.apply_update_in_place(env.update, env.single_entry_ignore_missing);

        let mut final_result = match apply_res {
            Ok(r) => r,
            Err(err) => {
                // Failed `Replace` MUST NOT advance `generation`.
                self.executions
                    .mark_sequence(env.execution_id, env.sequence);
                return EnvelopeOutcome::Rejected(err);
            }
        };

        // Pre-validate ALL post-commit lifecycle effects before mutating `self.stack`.
        let mut staged_push: Option<UiModel> = None;
        let mut staged_pop = false;
        let mut staged_pop_replace: Option<(UiModel, ApplyResult)> = None;
        let mut staged_close = false;
        let mut remaining_effects = Vec::with_capacity(final_result.effects.len());
        for eff in std::mem::take(&mut final_result.effects) {
            match eff {
                UiModelEffect::PushView(doc) => {
                    if self.stack.len() >= MAX_VIEW_STACK {
                        return EnvelopeOutcome::Rejected(UiTxError::BudgetExceeded(format!(
                            "view stack exceeds MAX_VIEW_STACK ({MAX_VIEW_STACK})"
                        )));
                    }
                    match UiModel::from_doc(*doc) {
                        Ok(model) => staged_push = Some(model),
                        Err(e) => return EnvelopeOutcome::Rejected(e),
                    }
                }
                UiModelEffect::PopView => {
                    if pos + 1 != self.stack.len() {
                        return EnvelopeOutcome::Rejected(UiTxError::InvalidPatch(
                            "only the top view may emit popView".to_owned(),
                        ));
                    }
                    staged_pop = true;
                }
                UiModelEffect::PopAndReplace(doc) => {
                    if pos + 1 != self.stack.len() {
                        return EnvelopeOutcome::Rejected(UiTxError::InvalidPatch(
                            "only the top view may emit popAndReplace".to_owned(),
                        ));
                    }
                    let parent_idx = if self.stack.len() > 1 {
                        self.stack.len() - 2
                    } else {
                        pos
                    };
                    let mut p_staged = if parent_idx == pos {
                        staged_model.clone()
                    } else {
                        self.stack[parent_idx].model.clone()
                    };
                    match p_staged.apply_update_in_place(UiUpdate::replace(*doc), false) {
                        Ok(p_res) => {
                            staged_pop = self.stack.len() > 1;
                            staged_pop_replace = Some((p_staged, p_res));
                        }
                        Err(e) => return EnvelopeOutcome::Rejected(e),
                    }
                }
                UiModelEffect::Close => {
                    staged_close = true;
                    remaining_effects.push(UiModelEffect::Close);
                }
                other => remaining_effects.push(other),
            }
        }

        // All checks passed: commit model, sequence, generation, and lifecycle transitions.
        self.stack[pos].model = staged_model;
        self.executions
            .mark_sequence(env.execution_id, env.sequence);
        let mut new_gen = self.stack[pos].generation;
        if is_replace && final_result.root_replaced {
            new_gen = new_gen.saturating_add(1);
            self.stack[pos].generation = new_gen;
            self.executions
                .handoff_generation(env.execution_id, env.view_id, new_gen);
        }

        let mut pushed_view = None;
        let mut popped_view = None;
        let mut replaced_parent_view = None;
        let mut replaced_parent_result = None;
        let mut closed = false;
        if let Some(model) = staged_push {
            let vid = ViewId(self.next_view_id);
            self.next_view_id += 1;
            self.stack.push(ViewInstance {
                id: vid,
                generation: 1,
                model,
            });
            pushed_view = Some(vid);
        }
        if staged_pop
            && self.stack.len() > 1
            && let Some(popped) = self.stack.pop()
        {
            self.executions.cancel_view(popped.id, None);
            popped_view = Some(popped.id);
        }
        if let Some((p_model, p_res)) = staged_pop_replace
            && let Some(parent) = self.stack.last_mut()
        {
            parent.model = p_model;
            parent.generation = parent.generation.saturating_add(1);
            self.executions.cancel_view(parent.id, None);
            replaced_parent_view = Some(parent.id);
            replaced_parent_result = Some(Box::new(p_res));
        }
        if staged_close {
            self.closed = true;
            self.executions.cancel_all();
            closed = true;
        }

        final_result.effects = remaining_effects;
        EnvelopeOutcome::Applied {
            view_id: env.view_id,
            generation: new_gen,
            result: Box::new(final_result),
            pushed_view,
            popped_view,
            replaced_parent_view,
            replaced_parent_result,
            closed,
        }
    }

    /// Replaces the top view document directly on behalf of the host without allocating
    /// an `ExecutionId` from `self.executions` (preventing collisions with `MODEL.next_exec_id`).
    pub fn replace_top_local(
        &mut self,
        doc: ResultCardDoc,
    ) -> Result<(ViewId, ApplyResult), UiTxError> {
        if self.closed {
            return Err(UiTxError::InvalidPatch("window closed".to_owned()));
        }
        let Some(top) = self.stack.last_mut() else {
            return Err(UiTxError::InvalidPatch("empty view stack".to_owned()));
        };
        let mut staged = top.model.clone();
        let res = staged.apply_update_in_place(UiUpdate::replace(doc), false)?;
        let vid = top.id;
        top.model = staged;
        top.generation = top.generation.saturating_add(1);
        self.executions.cancel_view(vid, None);
        Ok((vid, res))
    }

    /// Pops the top view in response to a user back-button or `Esc` press.
    /// Returns the popped `ViewId` if the stack had depth > 1.
    pub fn pop_view_user(&mut self) -> Option<ViewId> {
        if self.stack.len() <= 1 {
            return None;
        }
        let popped = self.stack.pop()?;
        self.executions.cancel_view(popped.id, None);
        Some(popped.id)
    }

    /// Marks the session closed and cancels all active executions.
    pub fn close(&mut self) {
        self.closed = true;
        self.executions.cancel_all();
    }
}
