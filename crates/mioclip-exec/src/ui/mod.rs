//! Declarative UI engine protocol, pure-Rust state model, and runtime envelopes.
//!
//! Extensions emit pure JSON node trees via `mioclip.showUI(...)` and incremental
//! atomic updates via `mioclip.patchUI(...)`, `mioclip.setUIState(...)`,
//! `mioclip.toast(...)`, `mioclip.pushUI(...)`, and `mioclip.popUI()`.
//! The host executes updates inside a pure-Rust transaction engine without keeping
//! a JS VM alive, and re-enters the extension statelessly on callback events.

pub mod model;
pub mod normalize;
pub mod ops;
pub mod runtime;
pub mod sanitize;
pub mod schema;

#[cfg(test)]
mod tests;

pub use model::{ApplyResult, NodeKey, ParentSlot, UiModel, UiModelEffect, UiTxError, ViewMeta};
pub use normalize::{normalize_batch_json, normalize_single_patch_json, parse_card_doc_json};
pub use ops::{
    BatchMode, CardNodePatch, LiveCardUpdate, NodePropsPatch, PatchField, UiOp, UiUpdate,
};
pub use runtime::{
    EnvelopeOutcome, ExecutionId, ExecutionRegistry, UiEnvelope, UiSession, ViewId, ViewInstance,
    WindowId,
};
pub use sanitize::{
    MAX_BATCH_OPS, MAX_DEPTH, MAX_NODES, MAX_STATE_BYTES, MAX_TEXT_CHARS, MAX_UPDATE_JSON_BYTES,
    MAX_VIEW_STACK, MAX_VIEW_TEXT_BYTES, interpolate_card_values, interpolate_template,
    sanitize_input_value, sanitize_input_value_with_multiline,
};
pub use schema::{
    BubbleWindowOpts, CardActionRef, CardActionSpec, CardColor, CardEventPayload, CardMenuItem,
    CardNode, CardPadding, CardRect, CardSelectOption, CardTabItem, ConfirmSpec, NodeCommon,
    NodeStyle, NodeVisibility, ResultCardDoc, ScrollToSpec, StyleRef, ToastSpec,
};
