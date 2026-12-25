//! M0-B Protocol Golden Tests (RFC v2.3 · Frozen).
//!
//! - G01–G04, G13–G14 anchor directly to the existing V1 `mioclip_exec::card` types.
//! - G05–G12 live in an isolated experimental module `proto` so formal `card.rs`
//!   remains completely untouched during M0.

use std::collections::HashMap;

use mioclip_exec::card::{CardEventPayload, CardNode, ResultCardDoc};
use serde_json::{Value, json};

#[test]
fn g01_v1_full_doc_deserialization() {
    let raw = json!({
        "title": "Full V1 Doc",
        "icon": "sparkles",
        "source": "hello world",
        "width": 460,
        "maxHeight": 540,
        "frameless": true,
        "window": {
            "movable": true,
            "closeOnBlur": true,
            "alwaysOnTop": false,
            "rememberPosition": "m0_full",
            "showCopy": false,
            "showPin": true,
            "showSettings": true
        },
        "styles": {
            "badge": {
                "fontSize": 11,
                "fontWeight": "semibold",
                "bg": { "light": "#007AFF", "dark": "#0A84FF" },
                "color": "#FFFFFF",
                "radius": 6,
                "padding": [2, 6]
            }
        },
        "actions": {
            "submitQuery": { "action": "search", "payload": { "source": "header" }, "debounceMs": 200 }
        },
        "state": { "page": 1, "tags": ["a", "b"] },
        "header": {
            "type": "input",
            "id": "q",
            "value": "hello",
            "on": { "submit": "submitQuery" }
        },
        "blocks": [
            { "type": "text", "id": "t1", "text": "body" }
        ],
        "footer": {
            "type": "row",
            "children": [
                { "type": "text", "text": "ready", "tone": "muted" }
            ]
        },
        "copyText": "hello world"
    });

    let doc = serde_json::from_value::<ResultCardDoc>(raw)
        .expect("deserialize full doc")
        .sanitize()
        .expect("sanitize full doc");

    assert_eq!(doc.title.as_deref(), Some("Full V1 Doc"));
    assert_eq!(doc.icon.as_deref(), Some("sparkles"));
    assert_eq!(doc.source.as_deref(), Some("hello world"));
    assert_eq!(doc.width, Some(460.0));
    assert_eq!(doc.max_height, Some(540.0));
    assert!(doc.frameless);
    assert_eq!(doc.window.remember_position_key(), Some("m0_full"));
    assert_eq!(doc.window.show_copy, Some(false));
    assert_eq!(doc.window.show_pin, Some(true));
    assert_eq!(doc.window.show_settings, Some(true));
    assert_eq!(doc.state, json!({ "page": 1, "tags": ["a", "b"] }));
    assert!(doc.header.is_some());
    assert!(doc.footer.is_some());
    assert_eq!(doc.copy_text.as_deref(), Some("hello world"));
    assert!(doc.styles.contains_key("badge"));
    assert!(doc.actions.contains_key("submitQuery"));
}

#[test]
fn g02_v1_all_17_node_variants() {
    let raw = json!({
        "blocks": [
            { "type": "row", "id": "n_row", "children": [] },
            { "type": "col", "id": "n_col", "children": [] },
            { "type": "canvas", "id": "n_canvas", "width": 120, "height": 60, "children": [] },
            { "type": "scroll", "id": "n_scroll", "direction": "vertical", "maxHeight": 120, "children": [] },
            { "type": "group", "id": "n_group", "title": "G", "collapsible": true, "children": [] },
            { "type": "tabs", "id": "n_tabs", "value": "a", "tabs": [{ "id": "a", "label": "A", "children": [] }] },
            { "type": "listItem", "id": "n_item", "title": "Item", "subtitle": "Sub", "trailing": "1" },
            { "type": "text", "id": "n_text", "text": "hello" },
            { "type": "markdown", "id": "n_md", "text": "**bold**" },
            { "type": "icon", "id": "n_icon", "name": "sparkles" },
            { "type": "image", "id": "n_img", "src": "https://example.com/a.png", "width": 32, "height": 32 },
            { "type": "divider", "id": "n_div" },
            { "type": "spacer", "id": "n_sp", "size": 8 },
            { "type": "button", "id": "n_btn", "label": "Go", "copy": "x" },
            { "type": "select", "id": "n_sel", "value": "en", "options": [{ "label": "EN", "value": "en" }] },
            { "type": "toggle", "id": "n_tog", "checked": true },
            { "type": "input", "id": "n_inp", "value": "hi\nthere", "multiline": true, "rows": 3 }
        ]
    });

    let doc = serde_json::from_value::<ResultCardDoc>(raw)
        .expect("deserialize 17 variants")
        .sanitize()
        .expect("sanitize 17 variants");

    assert_eq!(doc.blocks.len(), 17);
    assert!(matches!(doc.blocks[0], CardNode::Row { .. }));
    assert!(matches!(doc.blocks[1], CardNode::Col { .. }));
    assert!(matches!(doc.blocks[2], CardNode::Canvas { .. }));
    assert!(matches!(doc.blocks[3], CardNode::Scroll { .. }));
    assert!(matches!(doc.blocks[4], CardNode::Group { .. }));
    assert!(matches!(doc.blocks[5], CardNode::Tabs { .. }));
    assert!(matches!(doc.blocks[6], CardNode::ListItem { .. }));
    assert!(matches!(doc.blocks[7], CardNode::Text { .. }));
    assert!(matches!(doc.blocks[8], CardNode::Markdown { .. }));
    assert!(matches!(doc.blocks[9], CardNode::Icon { .. }));
    assert!(matches!(doc.blocks[10], CardNode::Image { .. }));
    assert!(matches!(doc.blocks[11], CardNode::Divider { .. }));
    assert!(matches!(doc.blocks[12], CardNode::Spacer { .. }));
    assert!(matches!(doc.blocks[13], CardNode::Button { .. }));
    assert!(matches!(doc.blocks[14], CardNode::Select { .. }));
    assert!(matches!(doc.blocks[15], CardNode::Toggle { .. }));
    assert!(matches!(doc.blocks[16], CardNode::Input { .. }));
}

#[test]
fn g03_v1_defaults_and_omitted_fields() {
    let raw = json!({
        "blocks": [
            { "type": "group", "id": "g1", "title": "Group" },
            { "type": "tabs", "id": "t1", "tabs": [{ "id": "first", "label": "First" }] },
            { "type": "input", "id": "i1" }
        ]
    });
    let doc = serde_json::from_value::<ResultCardDoc>(raw)
        .expect("deserialize defaults")
        .sanitize()
        .expect("sanitize defaults");

    assert_eq!(doc.state, Value::Null);
    assert!(!doc.frameless);
    assert!(!doc.window.is_movable());
    assert!(doc.window.is_close_on_blur());
    assert!(!doc.window.is_always_on_top());

    let CardNode::Group {
        common,
        collapsible,
        collapsed,
        ..
    } = &doc.blocks[0]
    else {
        panic!("expected group");
    };
    assert!(!*collapsible && !*collapsed && !common.hidden.is_hidden());

    let CardNode::Tabs { value, common, .. } = &doc.blocks[1] else {
        panic!("expected tabs");
    };
    assert_eq!(value, "first");
    assert!(!common.hidden.is_hidden());

    let CardNode::Input {
        common,
        value,
        disabled,
        multiline,
        ..
    } = &doc.blocks[2]
    else {
        panic!("expected input");
    };
    assert_eq!(value, "");
    assert!(!*disabled && !*multiline && !common.hidden.is_hidden());
}

#[test]
fn g04_unknown_node_graceful_fallback() {
    let raw = json!({
        "blocks": [
            { "type": "futureChart", "id": "c1", "series": [1, 2, 3] },
            { "type": "text", "id": "ok", "text": "still renders" }
        ]
    });
    let doc = serde_json::from_value::<ResultCardDoc>(raw)
        .expect("deserialize with unknown node")
        .sanitize()
        .expect("sanitize with unknown node");

    assert!(matches!(doc.blocks[0], CardNode::Unknown));
    assert!(!doc.blocks[0].is_hidden());
    assert!(matches!(doc.blocks[1], CardNode::Text { .. }));
}

#[test]
fn g13_existing_multi_engine_translate_doc_and_mixed_patch_compat() {
    let raw = json!({
        "frameless": true,
        "width": 440,
        "maxHeight": 580,
        "window": { "movable": true, "showCopy": false, "showSettings": true },
        "copyText": "start",
        "state": { "query": "start", "from": "auto", "to": "zh-CN" },
        "styles": {
            "examTag": {
                "fontSize": 10.5,
                "color": { "light": "#5C5C62", "dark": "#C7C7CC" },
                "bg": { "light": "#0000000D", "dark": "#FFFFFF14" },
                "padding": [1, 6],
                "radius": 5
            }
        },
        "actions": {
            "retranslate": { "action": "retranslate" },
            "clearQuery": { "setValues": { "query": "" } }
        },
        "header": {
            "type": "col",
            "gap": "xs",
            "children": [
                { "type": "input", "id": "query", "value": "start", "variant": "ghost", "on": { "submit": "retranslate" } },
                {
                    "type": "row",
                    "gap": "xs",
                    "drag": true,
                    "children": [
                        { "type": "select", "id": "from", "value": "auto", "variant": "ghost", "options": [{ "label": "自动检测", "value": "auto" }], "on": { "change": "retranslate" } },
                        { "type": "select", "id": "to", "value": "zh-CN", "variant": "ghost", "options": [{ "label": "中文（简体）", "value": "zh-CN" }], "on": { "change": "retranslate" } },
                        { "type": "button", "copy": "{{values.query}}" },
                        { "type": "button", "on": { "press": "clearQuery" } }
                    ]
                }
            ]
        },
        "blocks": [
            { "type": "group", "id": "google", "title": "Google 翻译", "collapsible": true, "status": "loading", "children": [{ "type": "text", "text": "翻译中…" }] },
            { "type": "group", "id": "mymemory", "title": "MyMemory", "collapsible": true, "status": "loading", "children": [{ "type": "text", "text": "翻译中…" }] },
            { "type": "group", "id": "youdao", "title": "有道查词与翻译", "collapsible": true, "status": "ok", "children": [{ "type": "text", "text": "开始" }] },
            { "type": "group", "id": "remote_demo", "title": "远程图片", "collapsible": true, "collapsed": true, "children": [{ "type": "image", "src": "https://mioclip.github.io/favicon.png", "width": 64, "height": 64 }] }
        ]
    });

    let mut doc = serde_json::from_value::<ResultCardDoc>(raw)
        .expect("deserialize stranslate doc")
        .sanitize()
        .expect("sanitize stranslate doc");
    assert_eq!(doc.blocks.len(), 4);

    // V1 mixed patch: status + collapsed + hidden + children on the same Group.
    let mixed_patch = serde_json::from_value(json!({
        "status": "ok",
        "collapsed": false,
        "hidden": false,
        "children": [{ "type": "markdown", "text": "**开始**" }]
    }))
    .expect("deserialize mixed patch");
    assert!(doc.apply_patch("google", mixed_patch));
    let CardNode::Group {
        common,
        status,
        collapsed,
        children,
        ..
    } = &doc.blocks[0]
    else {
        panic!("expected group");
    };
    assert_eq!(status.as_deref(), Some("ok"));
    assert!(!*collapsed && !common.hidden.is_hidden());
    assert_eq!(children.len(), 1);

    // Experimental RFC v2.3 normalization rule: mixed patch expands atomically; conflicts reject.
    let expanded = proto::normalize_js_patch(
        "google",
        json!({
            "status": "ok",
            "collapsed": false,
            "children": [{ "type": "text", "text": "done" }]
        }),
    )
    .expect("mixed status+children must normalize");
    assert_eq!(expanded.len(), 2);
    assert!(matches!(expanded[0], proto::UiOp::PatchNode { .. }));
    assert!(matches!(expanded[1], proto::UiOp::ReplaceChildren { .. }));

    assert!(
        proto::normalize_js_patch("google", json!({ "children": [], "appendChildren": [] }))
            .is_err(),
        "mutually exclusive structure ops must be rejected"
    );
    assert!(
        proto::normalize_js_patch("google", json!({ "remove": true, "status": "ok" })).is_err(),
        "remove combined with other mutations must be rejected"
    );
}

#[test]
fn g14_existing_event_payload_and_hidden_field_snapshot_compat() {
    // Hidden form fields remain present in defaults/event snapshots (RFC v2.3 §4.2).
    let doc = serde_json::from_value::<ResultCardDoc>(json!({
        "blocks": [
            { "type": "input", "id": "token", "value": "secret-val", "hidden": true },
            { "type": "input", "id": "visible", "value": "hello" }
        ]
    }))
    .expect("deserialize hidden field doc")
    .sanitize()
    .expect("sanitize hidden field doc");
    let defaults = doc.collect_default_values();
    assert_eq!(defaults.get("token"), Some(&json!("secret-val")));
    assert_eq!(defaults.get("visible"), Some(&json!("hello")));

    let mut values = HashMap::new();
    values.insert("from".to_owned(), json!("auto"));
    values.insert("to".to_owned(), json!("en"));
    values.insert("token".to_owned(), json!("secret-val"));
    let ev = CardEventPayload {
        event: "change".to_owned(),
        component: "select".to_owned(),
        id: "to".to_owned(),
        action: Some("retranslate".to_owned()),
        payload: Some(json!({ "origin": "header" })),
        value: Some(json!("en")),
        values,
        state: json!({ "turn": 2 }),
        text: "hello".to_owned(),
    };

    let encoded = serde_json::to_value(&ev).expect("serialize event payload");
    assert_eq!(encoded["event"], "change");
    assert_eq!(encoded["component"], "select");
    assert_eq!(encoded["id"], "to");
    assert_eq!(encoded["action"], "retranslate");
    assert_eq!(encoded["value"], "en");
    assert_eq!(encoded["values"]["to"], "en");
    assert_eq!(encoded["values"]["token"], "secret-val");
    assert_eq!(encoded["state"]["turn"], 2);
    assert_eq!(encoded["text"], "hello");

    let round_trip: CardEventPayload =
        serde_json::from_value(encoded).expect("deserialize event payload");
    assert_eq!(round_trip, ev);
}

/// Experimental standalone RFC v2.3 protocol module (does not modify `card.rs`).
mod proto {
    use std::fmt;

    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned};
    use serde_json::Value;

    /// Three-state patch field with custom JSON Serde:
    /// - omitted field -> `Absent`
    /// - explicit `null` -> `Clear`
    /// - explicit value -> `Set(T)`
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
    }

    impl<T: Serialize> Serialize for PatchField<T> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            match self {
                Self::Absent | Self::Clear => serializer.serialize_none(),
                Self::Set(v) => v.serialize(serializer),
            }
        }
    }

    impl<'de, T: Deserialize<'de>> Deserialize<'de> for PatchField<T> {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let opt = Option::<T>::deserialize(deserializer)?;
            Ok(match opt {
                None => Self::Clear,
                Some(v) => Self::Set(v),
            })
        }
    }

    /// Three-state visibility accepting V1 booleans plus `"collapse"` / `"keepSpace"`.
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

                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("boolean or \"collapse\" | \"keepSpace\"")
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
                        other => Err(E::custom(format!("invalid hidden value: {other}"))),
                    }
                }
            }
            deserializer.deserialize_any(VisVisitor)
        }
    }

    #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct NodeCommon {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub id: Option<String>,
        #[serde(default, skip_serializing_if = "NodeVisibility::is_visible")]
        pub hidden: NodeVisibility,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub rect: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub style: Option<Value>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename_all = "camelCase")]
    pub enum ProtoNode {
        Text {
            #[serde(flatten)]
            common: NodeCommon,
            #[serde(default)]
            text: String,
        },
        Progress {
            #[serde(flatten)]
            common: NodeCommon,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            value: Option<f32>,
        },
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(untagged)]
    pub enum PatchValue {
        Number(f64),
        Text(String),
        Bool(bool),
    }

    #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct NodePropsPatch {
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        pub value: PatchField<PatchValue>,
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        pub text: PatchField<String>,
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        pub status: PatchField<String>,
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        pub collapsed: PatchField<bool>,
        #[serde(default, skip_serializing_if = "PatchField::is_absent")]
        pub hidden: PatchField<NodeVisibility>,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum BatchMode {
        #[default]
        Atomic,
        BestEffort,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(
        tag = "kind",
        rename_all = "camelCase",
        rename_all_fields = "camelCase"
    )]
    pub enum UiUpdate {
        Batch {
            ops: Vec<UiOp>,
            #[serde(default)]
            mode: BatchMode,
        },
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
    pub enum UiOp {
        PatchNode {
            id: String,
            patch: Box<NodePropsPatch>,
        },
        AppendChildren {
            id: String,
            children: Vec<ProtoNode>,
        },
        ReplaceChildren {
            id: String,
            children: Vec<ProtoNode>,
        },
        RemoveNode {
            id: String,
        },
        SetMeta {
            #[serde(default, skip_serializing_if = "PatchField::is_absent")]
            title: PatchField<String>,
            #[serde(default, skip_serializing_if = "PatchField::is_absent")]
            source: PatchField<String>,
            #[serde(default, skip_serializing_if = "PatchField::is_absent")]
            copy_text: PatchField<String>,
        },
        Toast {
            message: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            tone: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            duration_ms: Option<u32>,
        },
        Close,
    }

    pub fn normalize_js_patch(id: &str, raw: Value) -> Result<Vec<UiOp>, String> {
        let Some(mut obj) = raw.as_object().cloned() else {
            return Err("patch must be an object".into());
        };
        let has_remove = obj
            .remove("remove")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let children = obj.remove("children");
        let append = obj.remove("appendChildren");
        let prepend = obj.remove("prependChildren");
        let insert_at = obj.remove("insertAt");

        let struct_count = [
            children.is_some(),
            append.is_some(),
            prepend.is_some(),
            insert_at.is_some(),
        ]
        .into_iter()
        .filter(|&b| b)
        .count();

        if has_remove {
            if struct_count > 0 || !obj.is_empty() {
                return Err("remove cannot be combined with other mutations".into());
            }
            return Ok(vec![UiOp::RemoveNode { id: id.to_owned() }]);
        }
        if struct_count > 1 {
            return Err("conflicting structural patch fields".into());
        }

        let mut ops = Vec::new();
        if !obj.is_empty() {
            let patch: NodePropsPatch =
                serde_json::from_value(Value::Object(obj)).map_err(|e| e.to_string())?;
            ops.push(UiOp::PatchNode {
                id: id.to_owned(),
                patch: Box::new(patch),
            });
        }
        if let Some(ch) = children {
            let nodes: Vec<ProtoNode> = serde_json::from_value(ch).map_err(|e| e.to_string())?;
            ops.push(UiOp::ReplaceChildren {
                id: id.to_owned(),
                children: nodes,
            });
        } else if let Some(ch) = append {
            let nodes: Vec<ProtoNode> = serde_json::from_value(ch).map_err(|e| e.to_string())?;
            ops.push(UiOp::AppendChildren {
                id: id.to_owned(),
                children: nodes,
            });
        }
        Ok(ops)
    }

    pub fn from_json<T: DeserializeOwned + fmt::Debug>(v: Value) -> Result<T, serde_json::Error> {
        serde_json::from_value(v)
    }
}

#[test]
fn g05_node_common_flatten_and_visibility_three_states() {
    let raw = json!({
        "type": "text",
        "id": "t1",
        "hidden": true,
        "rect": { "x": 10, "y": 20 },
        "style": { "fontSize": 13 },
        "text": "hello"
    });
    let node: proto::ProtoNode = proto::from_json(raw).expect("deserialize flattened node");
    let out = serde_json::to_value(&node).expect("serialize flattened node");
    assert_eq!(out["type"], "text");
    assert_eq!(out["id"], "t1");
    assert_eq!(out["hidden"], true);
    assert_eq!(out["rect"]["x"], 10);
    assert_eq!(out["style"]["fontSize"], 13);
    assert_eq!(out["text"], "hello");

    let n_vis: proto::ProtoNode =
        proto::from_json(json!({ "type": "text", "hidden": false })).unwrap();
    let n_col_bool: proto::ProtoNode =
        proto::from_json(json!({ "type": "text", "hidden": true })).unwrap();
    let n_col_str: proto::ProtoNode =
        proto::from_json(json!({ "type": "text", "hidden": "collapse" })).unwrap();
    let n_keep: proto::ProtoNode =
        proto::from_json(json!({ "type": "text", "hidden": "keepSpace" })).unwrap();

    let vis = |n: &proto::ProtoNode| match n {
        proto::ProtoNode::Text { common, .. } | proto::ProtoNode::Progress { common, .. } => {
            common.hidden
        }
    };
    assert_eq!(vis(&n_vis), proto::NodeVisibility::Visible);
    assert_eq!(vis(&n_col_bool), proto::NodeVisibility::Collapse);
    assert_eq!(vis(&n_col_str), proto::NodeVisibility::Collapse);
    assert_eq!(vis(&n_keep), proto::NodeVisibility::KeepSpace);
    assert_eq!(
        serde_json::to_value(&n_keep).unwrap()["hidden"],
        "keepSpace"
    );
    assert!(
        proto::from_json::<proto::ProtoNode>(json!({ "type": "text", "hidden": "bogus" })).is_err()
    );
}

#[test]
fn g06_ui_op_camel_case_fields_copy_text_and_duration_ms() {
    let meta: proto::UiOp = proto::from_json(json!({
        "op": "setMeta",
        "title": "New Title",
        "copyText": null
    }))
    .expect("deserialize setMeta");
    let meta_json = serde_json::to_value(&meta).expect("serialize setMeta");
    assert_eq!(meta_json["op"], "setMeta");
    assert_eq!(meta_json["title"], "New Title");
    assert!(meta_json.get("source").is_none());
    assert_eq!(meta_json["copyText"], Value::Null);

    let toast: proto::UiOp = proto::from_json(json!({
        "op": "toast",
        "message": "Saved",
        "tone": "success",
        "durationMs": 2500
    }))
    .expect("deserialize toast");
    let toast_json = serde_json::to_value(&toast).expect("serialize toast");
    assert_eq!(toast_json["op"], "toast");
    assert_eq!(toast_json["durationMs"], 2500);
    assert!(toast_json.get("duration_ms").is_none());
}

#[test]
fn g07_patch_field_absent_when_omitted() {
    let patch: proto::NodePropsPatch = proto::from_json(json!({})).expect("deserialize empty");
    assert_eq!(patch.value, proto::PatchField::Absent);
    assert_eq!(patch.text, proto::PatchField::Absent);
    assert_eq!(patch.hidden, proto::PatchField::Absent);
    assert_eq!(serde_json::to_value(&patch).unwrap(), json!({}));
}

#[test]
fn g08_patch_field_clear_on_explicit_null() {
    let patch: proto::NodePropsPatch =
        proto::from_json(json!({ "value": null })).expect("deserialize explicit null");
    assert_eq!(patch.value, proto::PatchField::Clear);
    assert_eq!(patch.text, proto::PatchField::Absent);
    assert_eq!(
        serde_json::to_value(&patch).unwrap(),
        json!({ "value": null })
    );
}

#[test]
fn g09_patch_field_set_number_and_string() {
    let num_patch: proto::NodePropsPatch =
        proto::from_json(json!({ "value": 0.5 })).expect("deserialize float");
    assert_eq!(
        num_patch.value,
        proto::PatchField::Set(proto::PatchValue::Number(0.5))
    );
    assert_eq!(
        serde_json::to_value(&num_patch).unwrap(),
        json!({ "value": 0.5 })
    );

    let str_patch: proto::NodePropsPatch =
        proto::from_json(json!({ "value": "ja", "text": "hello" })).expect("deserialize string");
    assert_eq!(
        str_patch.value,
        proto::PatchField::Set(proto::PatchValue::Text("ja".into()))
    );
    assert_eq!(str_patch.text, proto::PatchField::Set("hello".into()));
    assert_eq!(
        serde_json::to_value(&str_patch).unwrap(),
        json!({ "value": "ja", "text": "hello" })
    );
}

#[test]
fn g10_batch_mode_defaults_to_atomic() {
    let upd: proto::UiUpdate = proto::from_json(json!({
        "kind": "batch",
        "ops": [
            { "op": "patchNode", "id": "p", "patch": { "value": 0.8 } }
        ]
    }))
    .expect("deserialize batch default mode");
    let proto::UiUpdate::Batch { mode, ops } = upd;
    assert_eq!(mode, proto::BatchMode::Atomic);
    assert_eq!(ops.len(), 1);
}

#[test]
fn g11_batch_mode_best_effort_round_trip() {
    let upd: proto::UiUpdate = proto::from_json(json!({
        "kind": "batch",
        "mode": "bestEffort",
        "ops": [
            { "op": "removeNode", "id": "old" }
        ]
    }))
    .expect("deserialize bestEffort");
    let json = serde_json::to_value(&upd).expect("serialize bestEffort");
    assert_eq!(json["kind"], "batch");
    assert_eq!(json["mode"], "bestEffort");
    let back: proto::UiUpdate = proto::from_json(json).expect("round-trip bestEffort");
    assert_eq!(back, upd);
}

#[test]
fn g12_unknown_ui_op_is_rejected() {
    let res: Result<proto::UiOp, _> = proto::from_json(json!({
        "op": "futureUnsupportedOp",
        "foo": 123
    }));
    assert!(res.is_err(), "unknown UiOp must be rejected, not ignored");
}
