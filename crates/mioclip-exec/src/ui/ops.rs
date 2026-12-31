//! Typed UI update protocol: `PatchField<T>`, `BatchMode`, `UiUpdate`, `UiOp`,
//! `NodePropsPatch`, and V1-compatible `UiNodePatch`.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::ui::schema::{NodeVisibility, StyleRef, UiDoc, UiMenuItem, UiNode, UiSelectOption};

/// Three-state patch field distinguishing absent (leave unchanged), explicit `null`
/// (clear/reset to default), and explicit value (`Set(T)`).
///
/// JSON contract:
/// - `{}` -> `PatchField::Absent` (when paired with `#[serde(default)]`)
/// - `{"field": null}` -> `PatchField::Clear`
/// - `{"field": value}` -> `PatchField::Set(value)`
#[derive(Debug, Clone, Default, PartialEq)]
pub enum PatchField<T> {
    #[default]
    Absent,
    Clear,
    Set(T),
}

impl<T> PatchField<T> {
    pub fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }

    pub fn is_present(&self) -> bool {
        !self.is_absent()
    }

    pub fn as_option(&self) -> Option<&T> {
        match self {
            Self::Set(v) => Some(v),
            Self::Absent | Self::Clear => None,
        }
    }
}

impl<T: Serialize> Serialize for PatchField<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Absent => serializer.serialize_none(),
            Self::Clear => serializer.serialize_none(),
            Self::Set(v) => v.serialize(serializer),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for PatchField<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Option::<T>::deserialize(deserializer)? {
            None => Ok(Self::Clear),
            Some(v) => Ok(Self::Set(v)),
        }
    }
}

/// Transaction mode for `UiUpdate::Batch`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BatchMode {
    #[default]
    Atomic,
    BestEffort,
}

fn default_true() -> bool {
    true
}

/// Normalized top-level UI update sent across the unified live/offline channel.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UiUpdate {
    Replace {
        doc: Box<UiDoc>,
    },
    Batch {
        ops: Vec<UiOp>,
        #[serde(default)]
        mode: BatchMode,
    },
}

impl UiUpdate {
    pub fn replace(doc: UiDoc) -> Self {
        Self::Replace { doc: Box::new(doc) }
    }

    pub fn single_op(op: UiOp) -> Self {
        Self::Batch {
            ops: vec![op],
            mode: BatchMode::Atomic,
        }
    }

    pub fn batch(ops: Vec<UiOp>, mode: BatchMode) -> Self {
        Self::Batch { ops, mode }
    }
}

/// Atomic normalized UI operations. Unknown `op` tags are explicitly rejected.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UiOp {
    PatchNode {
        id: String,
        patch: Box<NodePropsPatch>,
    },
    AppendChildren {
        id: String,
        children: Vec<UiNode>,
    },
    PrependChildren {
        id: String,
        children: Vec<UiNode>,
    },
    InsertChildren {
        id: String,
        index: usize,
        children: Vec<UiNode>,
    },
    RemoveNode {
        id: String,
    },
    ReplaceNode {
        id: String,
        node: Box<UiNode>,
    },
    ReplaceChildren {
        id: String,
        children: Vec<UiNode>,
    },
    SetState {
        value: Value,
        #[serde(default = "default_true")]
        merge: bool,
    },
    SetMeta {
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        title: PatchField<String>,
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        source: PatchField<String>,
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        copy_text: PatchField<String>,
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        timers: PatchField<Vec<crate::ui::schema::UiTimerSpec>>,
    },
    Toast {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
    },
    Focus {
        id: String,
    },
    ScrollTo {
        id: String,
        to: String,
    },
    PushView {
        doc: Box<UiDoc>,
    },
    PopView,
    PopAndReplace {
        doc: Box<UiDoc>,
    },
    Close,
}

impl UiOp {
    pub fn is_lifecycle(&self) -> bool {
        matches!(
            self,
            Self::PushView { .. } | Self::PopView | Self::PopAndReplace { .. } | Self::Close
        )
    }
}

/// Property-only node patch payload used by `UiOp::PatchNode`.
///
/// Clearable fields (`style`, `value`, `subtitle`, `trailing`, `status`, `label`, `tone`)
/// use `PatchField<T>` so explicit `null` clears back to default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodePropsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub status: PatchField<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub mode: PatchField<String>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub label: PatchField<String>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub variant: PatchField<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub style: PatchField<StyleRef>,
    /// Unified value patch: `String` for `input`/`select`/`tabs`, `f32` (`0..=1`) or `null` for `progress`.
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub value: PatchField<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub unit: PatchField<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_value: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<NodeVisibility>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<UiSelectOption>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<UiMenuItem>>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub subtitle: PatchField<String>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub trailing: PatchField<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub tone: PatchField<String>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub search_text: PatchField<String>,
    #[serde(default, skip_serializing_if = "PatchField::is_absent")]
    pub context_menu: PatchField<Vec<UiMenuItem>>,
}

impl NodePropsPatch {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.status.is_absent()
            && self.collapsed.is_none()
            && self.text.is_none()
            && self.append_text.is_none()
            && self.original.is_none()
            && self.modified.is_none()
            && self.mode.is_absent()
            && self.label.is_absent()
            && self.variant.is_absent()
            && self.disabled.is_none()
            && self.src.is_none()
            && self.style.is_absent()
            && self.value.is_absent()
            && self.checked.is_none()
            && self.hidden.is_none()
            && self.options.is_none()
            && self.subtitle.is_absent()
            && self.trailing.is_absent()
            && self.items.is_none()
            && self.selected.is_none()
            && self.tone.is_absent()
            && self.search_text.is_absent()
            && self.context_menu.is_absent()
    }

    pub fn from_v1_patch(p: &UiNodePatch) -> Self {
        let opt_to_pf = |o: &Option<String>| match o {
            Some(s) => PatchField::Set(s.clone()),
            None => PatchField::Absent,
        };
        Self {
            title: p.title.clone(),
            status: opt_to_pf(&p.status),
            collapsed: p.collapsed,
            text: p.text.clone(),
            append_text: p.append_text.clone(),
            original: p.original.clone(),
            modified: p.modified.clone(),
            mode: opt_to_pf(&p.mode),
            label: opt_to_pf(&p.label),
            variant: opt_to_pf(&p.variant),
            disabled: p.disabled,
            src: p.src.clone(),
            style: match &p.style {
                Some(s) => PatchField::Set(s.clone()),
                None => PatchField::Absent,
            },
            value: match &p.value {
                Some(v) => PatchField::Set(Value::String(v.clone())),
                None => PatchField::Absent,
            },
            checked: p.checked,
            min: None,
            max: None,
            step: None,
            unit: PatchField::Absent,
            show_value: None,
            hidden: p.hidden,
            options: p.options.clone(),
            items: p.items.clone(),
            subtitle: opt_to_pf(&p.subtitle),
            trailing: opt_to_pf(&p.trailing),
            selected: p.selected,
            tone: PatchField::Absent,
            search_text: PatchField::Absent,
            context_menu: match &p.context_menu {
                Some(items) => PatchField::Set(items.clone()),
                None => PatchField::Absent,
            },
        }
    }
}

/// V1-compatible combined patch structure retained for `UiDoc::apply_patch`
/// and existing Rust callers/tests.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiNodePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<StyleRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<NodeVisibility>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<UiSelectOption>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<UiMenuItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_menu: Option<Vec<UiMenuItem>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<UiNode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace: Option<Box<UiNode>>,
}
