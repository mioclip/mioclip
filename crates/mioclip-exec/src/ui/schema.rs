//! Declarative UI schema types: `UiDoc`, `NodeCommon`, `NodeVisibility`,
//! 18 orthogonal `UiNode` primitives, styles, actions, and event payloads.

use std::collections::HashMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

pub use crate::BubbleWindowOpts;

/// Three-state node visibility encoded in the single `hidden` JSON field.
///
/// - `false` (default) -> `Visible`
/// - `true` | `"collapse"` -> `Collapse` (`Display::None`, zero layout/gap)
/// - `"keepSpace"` -> `KeepSpace` (`Visibility::Hidden`, keeps layout frame)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NodeVisibility {
    #[default]
    Visible,
    Collapse,
    KeepSpace,
}

impl NodeVisibility {
    pub fn is_visible(&self) -> bool {
        matches!(self, Self::Visible)
    }

    pub fn is_hidden(&self) -> bool {
        !self.is_visible()
    }

    pub fn keeps_space(&self) -> bool {
        matches!(self, Self::KeepSpace)
    }
}

impl Serialize for NodeVisibility {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Visible => serializer.serialize_bool(false),
            Self::Collapse => serializer.serialize_bool(true),
            Self::KeepSpace => serializer.serialize_str("keepSpace"),
        }
    }
}

impl<'de> Deserialize<'de> for NodeVisibility {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct VisVisitor;
        impl serde::de::Visitor<'_> for VisVisitor {
            type Value = NodeVisibility;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("boolean, \"collapse\", or \"keepSpace\"")
            }

            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(if v {
                    NodeVisibility::Collapse
                } else {
                    NodeVisibility::Visible
                })
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                match v {
                    "collapse" => Ok(NodeVisibility::Collapse),
                    "keepSpace" => Ok(NodeVisibility::KeepSpace),
                    other => Err(E::invalid_value(serde::de::Unexpected::Str(other), &self)),
                }
            }
        }
        deserializer.deserialize_any(VisVisitor)
    }
}

/// Shared layout/identity/visibility properties flattened onto every `UiNode`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeCommon {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "NodeVisibility::is_visible")]
    pub hidden: NodeVisibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<UiRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<StyleRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_menu: Option<Vec<UiMenuItem>>,
}

/// Single color token (`"#FF3B30"`, `"primary"`, etc.) or adaptive light/dark pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UiColor {
    Single(String),
    Adaptive { light: String, dark: String },
}

/// Box padding: uniform, `[vertical, horizontal]`, or `[top, right, bottom, left]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UiPadding {
    Uniform(f32),
    Pair([f32; 2]),
    Quad([f32; 4]),
}

impl UiPadding {
    pub(crate) fn clamp(self) -> Self {
        let c = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 48.0)
            } else {
                0.0
            }
        };
        match self {
            Self::Uniform(v) => Self::Uniform(c(v)),
            Self::Pair([v, h]) => Self::Pair([c(v), c(h)]),
            Self::Quad([t, r, b, l]) => Self::Quad([c(t), c(r), c(b), c(l)]),
        }
    }

    pub fn to_quad(self) -> [f32; 4] {
        match self {
            Self::Uniform(v) => [v, v, v, v],
            Self::Pair([v, h]) => [v, h, v, h],
            Self::Quad(q) => q,
        }
    }
}

/// Absolute placement inside a `Canvas` container (`GUI.xxx(new Rect(...))`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiRect {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<f32>,
}

impl UiRect {
    pub(crate) fn clamp(mut self) -> Self {
        let c_pos = |v: Option<f32>| v.filter(|x| x.is_finite()).map(|x| x.clamp(-200.0, 1200.0));
        let c_sz = |v: Option<f32>| v.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1200.0));
        self.x = c_pos(self.x);
        self.y = c_pos(self.y);
        self.right = c_pos(self.right);
        self.bottom = c_pos(self.bottom);
        self.w = c_sz(self.w);
        self.h = c_sz(self.h);
        self
    }
}

/// Typed `GUIStyle`-like visual overrides safe for native rendering.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_weight: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mono: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_lines: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<UiColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<UiColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hover_bg: Option<UiColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_color: Option<UiColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding: Option<UiPadding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flex: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
}

impl NodeStyle {
    pub(crate) fn clamp(&mut self) {
        let c = |v: &mut Option<f32>, lo: f32, hi: f32| {
            *v = v.filter(|x| x.is_finite()).map(|x| x.clamp(lo, hi));
        };
        c(&mut self.font_size, 10.0, 48.0);
        c(&mut self.radius, 0.0, 24.0);
        c(&mut self.border_width, 0.0, 2.0);
        c(&mut self.width, 0.0, 1200.0);
        c(&mut self.height, 0.0, 1200.0);
        c(&mut self.min_width, 0.0, 1200.0);
        c(&mut self.max_width, 0.0, 1200.0);
        c(&mut self.min_height, 0.0, 1200.0);
        c(&mut self.max_height, 0.0, 1200.0);
        c(&mut self.flex, 0.0, 12.0);
        c(&mut self.opacity, 0.0, 1.0);
        if let Some(p) = self.padding {
            self.padding = Some(p.clamp());
        }
        if let Some(n) = self.max_lines {
            self.max_lines = Some(n.clamp(1, 200));
        }
    }
}

/// Reference to a named style in `UiDoc::styles` or an inline override.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StyleRef {
    Named(String),
    Inline(Box<NodeStyle>),
}

/// Declarative native confirmation dialog specification attached to an action.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmSpec {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_label: Option<String>,
    #[serde(default)]
    pub destructive: bool,
}

/// Declarative host toast notification specification.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToastSpec {
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
}

/// Imperative scroll target specification attached to an action.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrollToSpec {
    pub id: String,
    #[serde(default = "default_scroll_to")]
    pub to: String,
}

fn default_scroll_to() -> String {
    "bottom".to_owned()
}

/// Declarative action specification attached to a component event slot
/// (`on: { press, rightClick, change, toggle, submit, fileDrop }`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiActionSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speak: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detach: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pop: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_settings: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toast: Option<ToastSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<ConfirmSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_to: Option<ScrollToSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_values: Option<HashMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debounce_ms: Option<u32>,
}

impl UiActionSpec {
    pub(crate) fn clamp(&mut self) {
        if let Some(ms) = self.debounce_ms {
            self.debounce_ms = Some(ms.min(5_000));
        }
        if let Some(t) = &mut self.toast {
            t.duration_ms = Some(t.duration_ms.unwrap_or(1_800).clamp(800, 10_000));
            crate::ui::sanitize::clamp_text(&mut t.message);
        }
        if let Some(c) = &mut self.confirm {
            crate::ui::sanitize::clamp_text(&mut c.title);
            crate::ui::sanitize::clamp_text(&mut c.message);
        }
        if let Some(sc) = &mut self.scroll_to
            && !matches!(
                sc.to.as_str(),
                "top" | "bottom" | "nearest" | "start" | "center" | "end"
            )
        {
            sc.to = "bottom".to_owned();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.copy.is_none()
            && self.paste.is_none()
            && self.speak.is_none()
            && self.audio_url.is_none()
            && self.open_url.is_none()
            && self.detach.is_none()
            && self.pin.is_none()
            && self.close.is_none()
            && self.pop.is_none()
            && self.open_settings.is_none()
            && self.toast.is_none()
            && self.confirm.is_none()
            && self.focus.is_none()
            && self.scroll_to.is_none()
            && self.set_values.as_ref().is_none_or(HashMap::is_empty)
            && !self.has_callback()
    }

    pub fn has_callback(&self) -> bool {
        self.action.as_deref().is_some_and(|s| !s.trim().is_empty())
    }
}

/// Reference to a reusable named action in `UiDoc::actions` or an inline spec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UiActionRef {
    Named(String),
    Inline(Box<UiActionSpec>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiSelectOption {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiMenuItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub divider: bool,
    #[serde(default)]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speak: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detach: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pop: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_settings: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<ConfirmSpec>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub on: HashMap<String, UiActionRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiTabItem {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub children: Vec<UiNode>,
}

/// 18 orthogonal declarative UI primitives (+ `Unknown` fallback).
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum UiNode {
    Row {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        #[serde(default)]
        wrap: bool,
        #[serde(default)]
        drag: bool,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    #[serde(rename_all = "camelCase")]
    Col {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        #[serde(default)]
        drag: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter_by: Option<String>,
        #[serde(default)]
        keyboard_nav: bool,
        #[serde(default)]
        reorderable: bool,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    Canvas {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f32>,
        #[serde(default)]
        drag: bool,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    #[serde(rename_all = "camelCase")]
    Scroll {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_height: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scrollbar: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter_by: Option<String>,
        #[serde(default)]
        keyboard_nav: bool,
        #[serde(default)]
        reorderable: bool,
        #[serde(default)]
        virtualized: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        estimated_item_height: Option<f32>,
        #[serde(default)]
        auto_scroll_bottom: bool,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    Group {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default)]
        collapsible: bool,
        #[serde(default)]
        collapsed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    #[serde(rename_all = "camelCase")]
    Tabs {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<String>,
        #[serde(default)]
        tabs: Vec<UiTabItem>,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
    },
    #[serde(rename_all = "camelCase")]
    ListItem {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trailing: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search_text: Option<String>,
        #[serde(default)]
        selected: bool,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copy: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paste: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speak: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        open_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        close: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        payload: Option<Value>,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
    },
    Text {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        weight: Option<String>,
        #[serde(default)]
        mono: bool,
    },
    Markdown {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        text: String,
    },
    #[serde(rename_all = "camelCase")]
    Diff {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        original: String,
        #[serde(default)]
        modified: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        original_label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        modified_label: Option<String>,
        #[serde(default)]
        show_mode_switch: bool,
        #[serde(default)]
        mono: bool,
    },
    Icon {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Image {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        src: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        svg: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data_uri: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fit: Option<String>,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
    },
    Progress {
        #[serde(flatten)]
        common: NodeCommon,
        /// `0.0..=1.0` for determinate bar; `None` (`null`/omitted) for indeterminate bar.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
    },
    Divider {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        vertical: bool,
    },
    Spacer {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<f32>,
    },
    #[serde(rename_all = "camelCase")]
    Button {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tooltip: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<String>,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copy: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paste: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speak: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lang: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        open_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detach: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pin: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        close: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        open_settings: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        payload: Option<Value>,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
    },
    #[serde(rename_all = "camelCase")]
    Menu {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tooltip: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placement: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<f32>,
        #[serde(default)]
        disabled: bool,
        #[serde(default)]
        items: Vec<UiMenuItem>,
    },
    #[serde(rename_all = "camelCase")]
    Select {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<String>,
        #[serde(default)]
        options: Vec<UiSelectOption>,
        #[serde(default)]
        searchable: bool,
        #[serde(default)]
        clearable: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        empty_text: Option<String>,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
    },
    #[serde(rename_all = "camelCase")]
    Toggle {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default)]
        checked: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<String>,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
    },
    #[serde(rename_all = "camelCase")]
    Slider {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        value: f64,
        #[serde(default)]
        min: f64,
        #[serde(default = "default_slider_max")]
        max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
        #[serde(default = "default_timer_enabled")]
        show_value: bool,
        #[serde(default)]
        disabled: bool,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
    },
    #[serde(rename_all = "camelCase")]
    Input {
        #[serde(flatten)]
        common: NodeCommon,
        #[serde(default)]
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_length: Option<u32>,
        #[serde(default)]
        multiline: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rows: Option<u8>,
        #[serde(default)]
        disabled: bool,
        #[serde(default)]
        read_only: bool,
        #[serde(default)]
        auto_focus: bool,
        #[serde(default, skip_serializing_if = "HashMap::is_empty")]
        on: HashMap<String, UiActionRef>,
    },
    /// Forward-compatibility fallback for unknown future component types.
    #[serde(other)]
    Unknown,
}

impl UiNode {
    pub fn common(&self) -> Option<&NodeCommon> {
        match self {
            Self::Row { common, .. }
            | Self::Col { common, .. }
            | Self::Canvas { common, .. }
            | Self::Scroll { common, .. }
            | Self::Group { common, .. }
            | Self::Tabs { common, .. }
            | Self::ListItem { common, .. }
            | Self::Text { common, .. }
            | Self::Markdown { common, .. }
            | Self::Diff { common, .. }
            | Self::Icon { common, .. }
            | Self::Image { common, .. }
            | Self::Progress { common, .. }
            | Self::Divider { common, .. }
            | Self::Spacer { common, .. }
            | Self::Button { common, .. }
            | Self::Menu { common, .. }
            | Self::Select { common, .. }
            | Self::Toggle { common, .. }
            | Self::Slider { common, .. }
            | Self::Input { common, .. } => Some(common),
            Self::Unknown => None,
        }
    }

    pub fn common_mut(&mut self) -> Option<&mut NodeCommon> {
        match self {
            Self::Row { common, .. }
            | Self::Col { common, .. }
            | Self::Canvas { common, .. }
            | Self::Scroll { common, .. }
            | Self::Group { common, .. }
            | Self::Tabs { common, .. }
            | Self::ListItem { common, .. }
            | Self::Text { common, .. }
            | Self::Markdown { common, .. }
            | Self::Diff { common, .. }
            | Self::Icon { common, .. }
            | Self::Image { common, .. }
            | Self::Progress { common, .. }
            | Self::Divider { common, .. }
            | Self::Spacer { common, .. }
            | Self::Button { common, .. }
            | Self::Menu { common, .. }
            | Self::Select { common, .. }
            | Self::Toggle { common, .. }
            | Self::Slider { common, .. }
            | Self::Input { common, .. } => Some(common),
            Self::Unknown => None,
        }
    }

    pub fn id(&self) -> Option<&str> {
        self.common()
            .and_then(|c| c.id.as_deref())
            .filter(|s| !s.is_empty())
    }

    pub fn visibility(&self) -> NodeVisibility {
        self.common().map(|c| c.hidden).unwrap_or_default()
    }

    pub fn on(&self) -> Option<&HashMap<String, UiActionRef>> {
        match self {
            Self::Row { on, .. }
            | Self::Col { on, .. }
            | Self::Canvas { on, .. }
            | Self::Scroll { on, .. }
            | Self::Group { on, .. }
            | Self::Tabs { on, .. }
            | Self::ListItem { on, .. }
            | Self::Image { on, .. }
            | Self::Button { on, .. }
            | Self::Select { on, .. }
            | Self::Toggle { on, .. }
            | Self::Slider { on, .. }
            | Self::Input { on, .. } => Some(on),
            _ => None,
        }
    }

    /// Returns whether this node is hidden (`Collapse` or `KeepSpace`).
    pub fn is_hidden(&self) -> bool {
        self.visibility().is_hidden()
    }

    /// Returns the component type name used in event payloads.
    pub fn component_name(&self) -> &'static str {
        match self {
            Self::Row { .. } => "row",
            Self::Col { .. } => "col",
            Self::Canvas { .. } => "canvas",
            Self::Scroll { .. } => "scroll",
            Self::Group { .. } => "group",
            Self::Tabs { .. } => "tabs",
            Self::ListItem { .. } => "listItem",
            Self::Text { .. } => "text",
            Self::Markdown { .. } => "markdown",
            Self::Diff { .. } => "diff",
            Self::Icon { .. } => "icon",
            Self::Image { .. } => "image",
            Self::Progress { .. } => "progress",
            Self::Divider { .. } => "divider",
            Self::Spacer { .. } => "spacer",
            Self::Button { .. } => "button",
            Self::Menu { .. } => "menu",
            Self::Select { .. } => "select",
            Self::Toggle { .. } => "toggle",
            Self::Slider { .. } => "slider",
            Self::Input { .. } => "input",
            Self::Unknown => "unknown",
        }
    }

    /// Estimates UTF-8 byte size of visible/stored textual content for view budgets.
    pub fn text_byte_len(&self) -> usize {
        let base = match self {
            Self::Text { text, .. } | Self::Markdown { text, .. } => text.len(),
            Self::Diff {
                original, modified, ..
            } => original.len() + modified.len(),
            Self::Group { title, status, .. } => {
                title.len() + status.as_deref().map_or(0, str::len)
            }
            Self::ListItem {
                title,
                subtitle,
                trailing,
                search_text,
                ..
            } => {
                title.len()
                    + subtitle.as_deref().map_or(0, str::len)
                    + trailing.as_deref().map_or(0, str::len)
                    + search_text.as_deref().map_or(0, str::len)
            }
            Self::Progress { label, .. }
            | Self::Button { label, .. }
            | Self::Toggle { label, .. } => label.as_deref().map_or(0, str::len),
            Self::Slider { label, unit, .. } => {
                label.as_deref().map_or(0, str::len) + unit.as_deref().map_or(0, str::len)
            }
            Self::Input {
                value, placeholder, ..
            }
            | Self::Select {
                value, placeholder, ..
            } => value.len() + placeholder.as_deref().map_or(0, str::len),
            Self::Tabs { tabs, .. } => tabs.iter().map(|t| t.label.len()).sum(),
            _ => 0,
        };
        let menu_bytes = self
            .common()
            .and_then(|c| c.context_menu.as_deref())
            .map_or(0, |items| {
                items.iter().map(|item| item.label.len()).sum::<usize>()
            });
        base + menu_bytes
    }
}

fn default_timer_enabled() -> bool {
    true
}

fn default_slider_max() -> f64 {
    100.0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiTimerSpec {
    pub id: String,
    pub interval_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    #[serde(default = "default_timer_enabled")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiDoc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<f32>,
    #[serde(default)]
    pub frameless: bool,
    #[serde(default, skip_serializing_if = "BubbleWindowOpts::is_empty")]
    pub window: BubbleWindowOpts,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub styles: HashMap<String, NodeStyle>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub actions: HashMap<String, UiActionSpec>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub shortcuts: HashMap<String, UiActionRef>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub on: HashMap<String, UiActionRef>,
    #[serde(default)]
    pub state: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<Box<UiNode>>,
    #[serde(default)]
    pub blocks: Vec<UiNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footer: Option<Box<UiNode>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timers: Vec<UiTimerSpec>,
    /// Internal per-id revision counter bumped when a control's `value`, `checked`,
    /// or `collapsed` field is explicitly patched so the UI still syncs even if the
    /// target value equals the document's original value.
    #[serde(skip)]
    pub patched_revs: HashMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiEventPayload {
    pub event: String,
    pub component: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default)]
    pub values: HashMap<String, Value>,
    #[serde(default)]
    pub state: Value,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub window_pinned: bool,
}
