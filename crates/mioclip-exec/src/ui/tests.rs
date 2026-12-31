use std::collections::HashMap;

use serde_json::{Value, json};

use crate::ui::model::{NodeKey, UiModel, UiModelEffect, UiTxError};
use crate::ui::normalize::{normalize_batch_json, normalize_single_patch_json, parse_ui_doc_json};
use crate::ui::ops::{BatchMode, NodePropsPatch, PatchField, UiOp, UiUpdate};
use crate::ui::runtime::{EnvelopeOutcome, UiEnvelope, UiSession, ViewId, WindowId};
use crate::ui::sanitize::{
    MAX_BATCH_OPS, MAX_NODES, MAX_STATE_BYTES, MAX_TEXT_CHARS, MAX_UPDATE_JSON_BYTES,
    MAX_VIEW_STACK, interpolate_template, interpolate_ui_values, sanitize_input_value,
    sanitize_input_value_with_multiline,
};
use crate::ui::schema::{BubbleWindowOpts, NodeVisibility, UiDoc, UiNode};

#[test]
fn sanitize_clamps_styles_and_normalizes_button_shorthand_preserving_multi_events() {
    let raw = json!({
        "width": 9999,
        "maxHeight": 50,
        "styles": {
            "badge": { "fontSize": 99, "radius": 80, "borderWidth": 9, "opacity": 2.5 }
        },
        "header": {
            "type": "row",
            "children": [
                { "type": "select", "id": "to", "value": "zh-CN", "options": [{ "label": "中文", "value": "zh-CN" }] },
                { "type": "toggle", "id": "auto_speak", "checked": true },
                {
                    "type": "button",
                    "id": "copy_btn",
                    "label": "Copy",
                    "copy": "hello",
                    "on": {
                        "rightClick": { "action": "alt_copy", "payload": { "mode": "raw" } }
                    }
                }
            ]
        },
        "blocks": []
    });
    let doc = serde_json::from_value::<UiDoc>(raw)
        .unwrap()
        .sanitize()
        .expect("sanitize");
    assert_eq!(doc.width, Some(720.0));
    assert_eq!(doc.max_height, Some(160.0));
    let badge = &doc.styles["badge"];
    assert_eq!(badge.font_size, Some(48.0));
    assert_eq!(badge.radius, Some(24.0));
    assert_eq!(badge.border_width, Some(2.0));
    assert_eq!(badge.opacity, Some(1.0));

    let defaults = doc.collect_default_values();
    assert_eq!(defaults["to"], json!("zh-CN"));
    assert_eq!(defaults["auto_speak"], json!(true));

    let Some(UiNode::Row { children, .. }) = doc.header.as_deref() else {
        panic!("expected row header");
    };
    let UiNode::Button { on, .. } = &children[2] else {
        panic!("expected button");
    };
    assert_eq!(
        doc.resolve_action(&on["press"]).unwrap().copy.as_deref(),
        Some("hello")
    );
    assert_eq!(
        doc.resolve_action(&on["rightClick"])
            .unwrap()
            .action
            .as_deref(),
        Some("alt_copy")
    );
}

#[test]
fn input_sanitization_named_actions_debounce_and_interpolation_work() {
    assert_eq!(sanitize_input_value("a\nb\rc", None, None), "abc");
    assert_eq!(
        sanitize_input_value("-12ab34", Some("integer"), Some(4)),
        "-123"
    );
    assert_eq!(
        sanitize_input_value("-12.3.4xyz", Some("number"), Some(6)),
        "-12.34"
    );
    assert_eq!(
        sanitize_input_value("你好世界和平", None, Some(4)),
        "你好世界"
    );
    assert_eq!(
        sanitize_input_value_with_multiline("a\r\nb\rc\nd", None, None, true),
        "a\nb\nc\nd"
    );
    assert_eq!(
        sanitize_input_value_with_multiline("line1\r\nline2", None, Some(7), true),
        "line1\nl"
    );

    let mut vals = HashMap::new();
    vals.insert("query".into(), json!("rust"));
    vals.insert("count".into(), json!(3));
    assert_eq!(
        interpolate_ui_values(
            "search={{values.query}}&n={{values.count}}&x={{values.miss}}",
            &vals
        ),
        "search=rust&n=3&x="
    );

    let state = json!({
        "user": { "name": "Alice", "items": [{ "label": "First" }] },
        "a": { "b": { "c": { "d": { "e": "too-deep" } } } }
    });
    assert_eq!(
        interpolate_template(
            "q={{values.query}}|u={{state.user.name}}|i={{state.user.items.0.label}}|d={{state.a.b.c.d.e}}",
            &vals,
            &state
        ),
        "q=rust|u=Alice|i=First|d="
    );
}

#[test]
fn sanitize_rejects_excessive_nesting() {
    let mut node = json!({ "type": "text", "text": "leaf" });
    for _ in 0..10 {
        node = json!({ "type": "col", "children": [node] });
    }
    let doc: UiDoc = serde_json::from_value(json!({ "blocks": [node] })).unwrap();
    assert!(doc.sanitize().is_err());
}

#[test]
fn apply_patch_updates_nested_group_in_place() {
    let mut doc = serde_json::from_value::<UiDoc>(json!({
        "blocks": [
            {
                "type": "group",
                "id": "deepl",
                "title": "DeepL",
                "status": "loading",
                "collapsible": true,
                "children": [{ "type": "text", "text": "Loading..." }]
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .unwrap();

    let patched = doc.apply_patch(
        "deepl",
        serde_json::from_value(json!({
            "status": "ok",
            "children": [{ "type": "markdown", "text": "**你好**" }]
        }))
        .unwrap(),
    );
    assert!(patched);
    let UiNode::Group {
        status, children, ..
    } = &doc.blocks[0]
    else {
        panic!("expected group");
    };
    assert_eq!(status.as_deref(), Some("ok"));
    assert_eq!(children.len(), 1);
}

#[test]
fn node_visibility_and_patch_field_serde_contracts() {
    let v_false: NodeVisibility = serde_json::from_str("false").unwrap();
    let v_true: NodeVisibility = serde_json::from_str("true").unwrap();
    let v_col: NodeVisibility = serde_json::from_str("\"collapse\"").unwrap();
    let v_keep: NodeVisibility = serde_json::from_str("\"keepSpace\"").unwrap();
    assert_eq!(v_false, NodeVisibility::Visible);
    assert_eq!(v_true, NodeVisibility::Collapse);
    assert_eq!(v_col, NodeVisibility::Collapse);
    assert_eq!(v_keep, NodeVisibility::KeepSpace);
    assert!(serde_json::from_str::<NodeVisibility>("\"bogus\"").is_err());
    assert_eq!(
        serde_json::to_string(&NodeVisibility::KeepSpace).unwrap(),
        "\"keepSpace\""
    );

    let p_absent: NodePropsPatch = serde_json::from_str("{}").unwrap();
    let p_clear: NodePropsPatch = serde_json::from_str(r#"{"value":null,"style":null}"#).unwrap();
    let p_set: NodePropsPatch = serde_json::from_str(r#"{"value":0.5}"#).unwrap();
    assert_eq!(p_absent.value, PatchField::Absent);
    assert_eq!(p_clear.value, PatchField::Clear);
    assert_eq!(p_clear.style, PatchField::Clear);
    assert_eq!(p_set.value, PatchField::Set(json!(0.5)));

    let op_json = serde_json::to_value(UiOp::SetMeta {
        title: PatchField::Set("Hello".into()),
        source: PatchField::Absent,
        copy_text: PatchField::Clear,
        timers: PatchField::Absent,
    })
    .unwrap();
    assert_eq!(op_json["op"], "setMeta");
    assert_eq!(op_json["title"], "Hello");
    assert!(op_json.get("source").is_none());
    assert_eq!(op_json["copyText"], Value::Null);

    let toast_json = serde_json::to_value(UiOp::Toast {
        message: "Saved".into(),
        tone: Some("success".into()),
        duration_ms: Some(1500),
    })
    .unwrap();
    assert_eq!(toast_json["durationMs"], 1500);

    // Unknown op must be rejected explicitly.
    assert!(serde_json::from_value::<UiOp>(json!({ "op": "telekinesis" })).is_err());
    // Unknown node type gracefully degrades to Unknown.
    let node: UiNode =
        serde_json::from_value(json!({ "type": "futureWidget", "id": "fw" })).unwrap();
    assert!(matches!(node, UiNode::Unknown));
}

#[test]
fn normalize_expands_v1_mixed_patch_and_rejects_conflicts() {
    let ops = normalize_single_patch_json(
        "deepl",
        r#"{"status":"ok","collapsed":false,"children":[{"type":"markdown","text":"**hi**"}]}"#,
    )
    .unwrap();
    assert_eq!(ops.len(), 2);
    assert!(matches!(ops[0], UiOp::PatchNode { .. }));
    assert!(matches!(ops[1], UiOp::ReplaceChildren { .. }));

    // Conflicting structural ops rejected.
    assert!(normalize_single_patch_json("box", r#"{"children":[],"appendChildren":[]}"#).is_err());
    // remove + other rejected.
    assert!(normalize_single_patch_json("box", r#"{"remove":true,"text":"nope"}"#).is_err());
    // V1 replace-wins compatibility on single entry.
    let rep = normalize_single_patch_json(
        "box",
        r#"{"text":"ignored","replace":{"type":"text","id":"box","text":"new"}}"#,
    )
    .unwrap();
    assert_eq!(rep.len(), 1);
    assert!(matches!(rep[0], UiOp::ReplaceNode { .. }));

    // Batch > MAX_BATCH_OPS rejected without truncation.
    let big_ops: Vec<Value> = (0..=MAX_BATCH_OPS)
        .map(|i| json!({ "op": "toast", "message": format!("m{i}") }))
        .collect();
    assert!(normalize_batch_json(&serde_json::to_string(&big_ops).unwrap(), None).is_err());

    // Raw JSON > MAX_UPDATE_JSON_BYTES rejected before parsing.
    let huge = format!(r#"{{"text":"{}"}}"#, "a".repeat(MAX_UPDATE_JSON_BYTES + 16));
    assert!(parse_ui_doc_json(&huge).is_err());
    assert!(normalize_single_patch_json("x", &huge).is_err());
}

#[test]
fn atomic_batch_rolls_back_all_mutations_and_defers_effects() {
    let doc: UiDoc = serde_json::from_value(json!({
        "state": { "turn": 0 },
        "blocks": [
            { "type": "col", "id": "chat", "children": [] },
            { "type": "input", "id": "prompt", "value": "hello world" }
        ]
    }))
    .unwrap();
    let mut model = UiModel::from_doc(doc).unwrap();

    // Failing atomic batch: missing target at step 3 rolls back appendChildren + prompt clear + setState + toast.
    let err = model.apply_update(
        UiUpdate::batch(
            vec![
                UiOp::AppendChildren {
                    id: "chat".into(),
                    children: vec![
                        serde_json::from_value(
                            json!({ "type": "text", "id": "m1", "text": "msg" }),
                        )
                        .unwrap(),
                    ],
                },
                UiOp::PatchNode {
                    id: "prompt".into(),
                    patch: Box::new(NodePropsPatch {
                        value: PatchField::Set(json!("")),
                        ..Default::default()
                    }),
                },
                UiOp::SetState {
                    value: json!({ "turn": 1 }),
                    merge: true,
                },
                UiOp::Toast {
                    message: "sent".into(),
                    tone: Some("success".into()),
                    duration_ms: None,
                },
                UiOp::PatchNode {
                    id: "missing_id".into(),
                    patch: Box::new(NodePropsPatch {
                        text: Some("boom".into()),
                        ..Default::default()
                    }),
                },
            ],
            BatchMode::Atomic,
        ),
        false,
    );
    assert!(matches!(err, Err(UiTxError::MissingTarget(_))));
    assert!(!model.id_to_key.contains_key("m1"));
    assert_eq!(model.form_values["prompt"], json!("hello world"));
    assert_eq!(model.state, json!({ "turn": 0 }));

    // BestEffort commits valid ops and skips the failing one.
    let res = model
        .apply_update(
            UiUpdate::batch(
                vec![
                    UiOp::PatchNode {
                        id: "missing_id".into(),
                        patch: Box::new(NodePropsPatch {
                            text: Some("skip".into()),
                            ..Default::default()
                        }),
                    },
                    UiOp::SetState {
                        value: json!({ "turn": 2 }),
                        merge: true,
                    },
                    UiOp::Toast {
                        message: "ok".into(),
                        tone: None,
                        duration_ms: None,
                    },
                ],
                BatchMode::BestEffort,
            ),
            false,
        )
        .unwrap();
    assert_eq!(model.state, json!({ "turn": 2 }));
    assert!(
        res.effects
            .iter()
            .any(|e| matches!(e, UiModelEffect::Toast(_)))
    );
}

#[test]
fn duplicate_id_strict_rejection_and_delete_then_recreate_gets_fresh_key() {
    let doc: UiDoc = serde_json::from_value(json!({
        "blocks": [
            { "type": "col", "id": "list", "children": [
                { "type": "input", "id": "item", "value": "old" }
            ]},
            { "type": "tabs", "id": "tabs", "tabs": [
                { "id": "tab_a", "label": "A", "children": [] }
            ]}
        ]
    }))
    .unwrap();
    let mut model = UiModel::from_doc(doc).unwrap();
    let old_key = model.id_to_key["item"];
    model.set_form_value("item", json!("user-edited"));

    // Duplicate node id rejected.
    assert!(matches!(
        model.apply_update(
            UiUpdate::single_op(UiOp::AppendChildren {
                id: "list".into(),
                children: vec![
                    serde_json::from_value(json!({ "type": "text", "id": "item", "text": "dup" }))
                        .unwrap()
                ],
            }),
            false,
        ),
        Err(UiTxError::DuplicateId(_))
    ));
    // Colliding with tab.id rejected (shared view namespace).
    assert!(matches!(
        model.apply_update(
            UiUpdate::single_op(UiOp::AppendChildren {
                id: "list".into(),
                children: vec![
                    serde_json::from_value(json!({ "type": "text", "id": "tab_a", "text": "dup" }))
                        .unwrap()
                ],
            }),
            false,
        ),
        Err(UiTxError::DuplicateId(_))
    ));

    // Same-batch remove + recreate assigns brand-new NodeKey and drops old form state.
    model
        .apply_update(
            UiUpdate::batch(
                vec![
                    UiOp::RemoveNode { id: "item".into() },
                    UiOp::AppendChildren {
                        id: "list".into(),
                        children: vec![
                            serde_json::from_value(
                                json!({ "type": "input", "id": "item", "value": "fresh" }),
                            )
                            .unwrap(),
                        ],
                    },
                ],
                BatchMode::Atomic,
            ),
            false,
        )
        .unwrap();
    let new_key = model.id_to_key["item"];
    assert_ne!(old_key, new_key);
    assert_eq!(new_key, NodeKey(old_key.0 + 1).max(new_key));
    assert_eq!(model.form_values["item"], json!("fresh"));
}

#[test]
fn budgets_set_state_null_merge_and_lifecycle_op_position() {
    let doc: UiDoc = serde_json::from_value(json!({
        "blocks": [
            { "type": "col", "id": "root", "children": [] },
            { "type": "text", "id": "t", "text": "a" }
        ]
    }))
    .unwrap();
    let mut model = UiModel::from_doc(doc).unwrap();
    assert!(model.state.is_null());

    // null state + merge: true treated as empty object.
    model
        .apply_update(
            UiUpdate::single_op(UiOp::SetState {
                value: json!({ "k": 1 }),
                merge: true,
            }),
            false,
        )
        .unwrap();
    assert_eq!(model.state, json!({ "k": 1 }));

    // State > 256 KiB rejected.
    let big_state = json!({ "blob": "x".repeat(MAX_STATE_BYTES + 10) });
    assert!(matches!(
        model.apply_update(
            UiUpdate::single_op(UiOp::SetState {
                value: big_state,
                merge: false,
            }),
            false,
        ),
        Err(UiTxError::BudgetExceeded(_))
    ));

    // appendText > 32,000 chars rejected.
    assert!(matches!(
        model.apply_update(
            UiUpdate::single_op(UiOp::PatchNode {
                id: "t".into(),
                patch: Box::new(NodePropsPatch {
                    append_text: Some("z".repeat(MAX_TEXT_CHARS + 5)),
                    ..Default::default()
                }),
            }),
            false,
        ),
        Err(UiTxError::BudgetExceeded(_))
    ));

    // Node count > MAX_NODES rejected.
    let many: Vec<UiNode> = (0..MAX_NODES)
        .map(|i| serde_json::from_value(json!({ "type": "text", "text": format!("{i}") })).unwrap())
        .collect();
    assert!(matches!(
        model.apply_update(
            UiUpdate::single_op(UiOp::AppendChildren {
                id: "root".into(),
                children: many,
            }),
            false,
        ),
        Err(UiTxError::BudgetExceeded(_))
    ));

    // Lifecycle op not at end of batch rejected.
    assert!(matches!(
        model.apply_update(
            UiUpdate::batch(
                vec![
                    UiOp::PopView,
                    UiOp::Toast {
                        message: "after".into(),
                        tone: None,
                        duration_ms: None,
                    },
                ],
                BatchMode::Atomic,
            ),
            false,
        ),
        Err(UiTxError::InvalidLifecycleOpPosition)
    ));
}

#[test]
fn ui_session_generation_handoff_view_isolation_and_close() {
    let root: UiDoc = serde_json::from_value(json!({
        "title": "Root",
        "blocks": [{ "type": "text", "id": "out", "text": "v1" }]
    }))
    .unwrap();
    let mut session = UiSession::new(WindowId(1), root).unwrap();
    let root_vid = session.top().unwrap().id;
    let init_gen = session.top().unwrap().generation;

    // Two concurrent executions start on root.
    let (exec_old, cancel_old) =
        session
            .executions
            .begin_execution(root_vid, init_gen, Some("old".into()));
    let (exec_new, _cancel_new) =
        session
            .executions
            .begin_execution(root_vid, init_gen, Some("new".into()));

    // exec_new calls showUI -> patchUI -> patchUI all with pre-send `init_gen`.
    let doc_a: UiDoc = serde_json::from_value(json!({
        "title": "A",
        "blocks": [{ "type": "text", "id": "out", "text": "A0" }]
    }))
    .unwrap();
    let out1 = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: root_vid,
        generation: init_gen,
        execution_id: exec_new,
        sequence: 1,
        update: UiUpdate::replace(doc_a),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(out1, EnvelopeOutcome::Applied { .. }));
    assert!(cancel_old.load(std::sync::atomic::Ordering::Acquire));

    let out2 = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: root_vid,
        generation: init_gen,
        execution_id: exec_new,
        sequence: 2,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "out".into(),
            patch: Box::new(NodePropsPatch {
                append_text: Some("-A1".into()),
                ..Default::default()
            }),
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(out2, EnvelopeOutcome::Applied { .. }));

    // Stale execution from before Replace is dropped.
    let stale = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: root_vid,
        generation: init_gen,
        execution_id: exec_old,
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "out".into(),
            patch: Box::new(NodePropsPatch {
                text: Some("STALE".into()),
                ..Default::default()
            }),
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(stale, EnvelopeOutcome::Dropped(_)));

    // PushView up to MAX_VIEW_STACK (4) and ensure updates to parent route to parent, not top.
    for i in 1..MAX_VIEW_STACK {
        let cur_top = session.top().unwrap().id;
        let cur_gen = session.top().unwrap().generation;
        let (ex, _) = session.executions.begin_execution(cur_top, cur_gen, None);
        let child_doc: UiDoc = serde_json::from_value(json!({
            "title": format!("Child {i}"),
            "blocks": [{ "type": "text", "id": "out", "text": "child" }]
        }))
        .unwrap();
        let o = session.apply_envelope(UiEnvelope {
            window_id: WindowId(1),
            view_id: cur_top,
            generation: cur_gen,
            execution_id: ex,
            sequence: 1,
            update: UiUpdate::single_op(UiOp::PushView {
                doc: Box::new(child_doc),
            }),
            single_entry_ignore_missing: false,
        });
        assert!(matches!(
            o,
            EnvelopeOutcome::Applied {
                pushed_view: Some(_),
                ..
            }
        ));
    }
    assert_eq!(session.stack_depth(), MAX_VIEW_STACK);

    // 5th view rejected by MAX_VIEW_STACK.
    let cur_top = session.top().unwrap().id;
    let cur_gen = session.top().unwrap().generation;
    let (ex_over, _) = session.executions.begin_execution(cur_top, cur_gen, None);
    let over = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: cur_top,
        generation: cur_gen,
        execution_id: ex_over,
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PushView {
            doc: Box::new(UiDoc::default()),
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(
        over,
        EnvelopeOutcome::Rejected(UiTxError::BudgetExceeded(_))
    ));

    // Update targeting root_vid while child is on top updates ONLY root_vid.
    let o_bg = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: root_vid,
        generation: init_gen,
        execution_id: exec_new,
        sequence: 3,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "out".into(),
            patch: Box::new(NodePropsPatch {
                append_text: Some("-BG".into()),
                ..Default::default()
            }),
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(o_bg, EnvelopeOutcome::Applied { view_id, .. } if view_id == ViewId(1)));
    let root_doc = session.view_by_id(root_vid).unwrap().model.to_doc();
    let UiNode::Text {
        text: root_text, ..
    } = &root_doc.blocks[0]
    else {
        panic!("expected text");
    };
    assert_eq!(root_text, "A0-A1-BG");
    let top_doc = session.top().unwrap().model.to_doc();
    let UiNode::Text { text: top_text, .. } = &top_doc.blocks[0] else {
        panic!("expected text");
    };
    assert_eq!(top_text, "child");

    // Closing session cancels everything and drops later messages.
    session.close();
    let after_close = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: root_vid,
        generation: init_gen,
        execution_id: exec_new,
        sequence: 4,
        update: UiUpdate::single_op(UiOp::Toast {
            message: "late".into(),
            tone: None,
            duration_ms: None,
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(after_close, EnvelopeOutcome::Dropped(_)));
}

#[test]
fn bubble_window_opts_resizable_implies_movable_and_panel_window() {
    let r = BubbleWindowOpts {
        resizable: Some(true),
        min_width: Some(100),
        min_height: Some(50),
        ..Default::default()
    }
    .sanitized();
    assert!(r.is_resizable());
    assert!(r.is_movable());
    assert!(r.uses_panel_window());
    assert_eq!(r.min_width, Some(220));
    assert_eq!(r.min_height, Some(160));
}

#[test]
fn progress_node_sanitizes_and_patches_with_null_clear() {
    let doc: UiDoc = serde_json::from_value(json!({
        "blocks": [
            { "type": "progress", "id": "p", "value": 1.8, "label": "Downloading" }
        ]
    }))
    .unwrap();
    let mut model = UiModel::from_doc(doc).unwrap();
    let key = model.id_to_key["p"];
    assert!(matches!(
        model.nodes[&key],
        UiNode::Progress {
            value: Some(1.0),
            ..
        }
    ));

    // Set to 0.4.
    model
        .apply_update(
            UiUpdate::single_op(UiOp::PatchNode {
                id: "p".into(),
                patch: Box::new(serde_json::from_str(r#"{"value":0.4}"#).unwrap()),
            }),
            false,
        )
        .unwrap();
    assert!(
        matches!(model.nodes[&key], UiNode::Progress { value: Some(v), .. } if (v - 0.4).abs() < 1e-4)
    );

    // Clear with explicit null -> indeterminate.
    model
        .apply_update(
            UiUpdate::single_op(UiOp::PatchNode {
                id: "p".into(),
                patch: Box::new(serde_json::from_str(r#"{"value":null}"#).unwrap()),
            }),
            false,
        )
        .unwrap();
    assert!(matches!(
        model.nodes[&key],
        UiNode::Progress { value: None, .. }
    ));
}

#[test]
fn menu_node_sanitizes_items_placement_and_patches() {
    let doc: UiDoc = serde_json::from_value(json!({
        "blocks": [
            {
                "type": "menu",
                "id": "more_auto",
                "label": "更多",
                "placement": "invalid",
                "align": "end",
                "width": 999,
                "items": [
                    { "id": "export", "label": "导出", "icon": "download", "action": "do_export" },
                    { "divider": true },
                    {
                        "id": "del",
                        "label": "删除",
                        "tone": "danger",
                        "action": "do_delete",
                        "confirm": { "title": "确认删除？", "message": "删除后不可恢复" }
                    }
                ]
            },
            {
                "type": "menu",
                "id": "more_top",
                "placement": "TOP",
                "items": [{ "id": "up", "label": "上拉项", "action": "go_up" }]
            }
        ]
    }))
    .unwrap();
    let mut model = UiModel::from_doc(doc).unwrap();
    let k_auto = model.id_to_key["more_auto"];
    let k_top = model.id_to_key["more_top"];

    match &model.nodes[&k_auto] {
        UiNode::Menu {
            placement,
            align,
            width,
            items,
            ..
        } => {
            assert_eq!(placement.as_deref(), Some("auto"));
            assert_eq!(align.as_deref(), Some("end"));
            assert_eq!(*width, Some(360.0));
            assert_eq!(items.len(), 3);
            assert!(items[1].divider);
            assert!(items[0].on.contains_key("press"));
            assert!(items[2].on.contains_key("press"));
        }
        other => panic!("expected UiNode::Menu, got {other:?}"),
    }
    match &model.nodes[&k_top] {
        UiNode::Menu { placement, .. } => assert_eq!(placement.as_deref(), Some("top")),
        other => panic!("expected UiNode::Menu, got {other:?}"),
    }

    // Patch label, disabled, and items.
    model
        .apply_update(
            UiUpdate::single_op(UiOp::PatchNode {
                id: "more_auto".into(),
                patch: Box::new(
                    serde_json::from_str(
                        r#"{"label":"操作","disabled":true,"items":[{"id":"only","label":"唯一项","action":"one"}]}"#,
                    )
                    .unwrap(),
                ),
            }),
            false,
        )
        .unwrap();
    match &model.nodes[&k_auto] {
        UiNode::Menu {
            label,
            disabled,
            items,
            ..
        } => {
            assert_eq!(label.as_deref(), Some("操作"));
            assert!(*disabled);
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].label, "唯一项");
            assert!(items[0].on.contains_key("press"));
        }
        other => panic!("expected UiNode::Menu, got {other:?}"),
    }
}

#[test]
fn pop_and_replace_pops_top_replaces_parent_and_button_variant_patches() {
    let root: UiDoc = serde_json::from_value(json!({
        "title": "Settings",
        "blocks": [
            { "type": "button", "id": "save_btn", "label": "Save", "variant": "primary", "action": "save" }
        ]
    }))
    .unwrap();
    let mut session = UiSession::new(WindowId(1), root).unwrap();

    // Button variant patch updates in place.
    let (eid, _) = session.executions.begin_execution(ViewId(1), 1, None);
    let pv = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: eid,
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "save_btn".into(),
            patch: Box::new(
                serde_json::from_str(r#"{"variant":"secondary","label":"Saved"}"#).unwrap(),
            ),
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(pv, EnvelopeOutcome::Applied { .. }));
    let btn_key = session.view_by_id(ViewId(1)).unwrap().model.id_to_key["save_btn"];
    assert!(matches!(
        &session.view_by_id(ViewId(1)).unwrap().model.nodes[&btn_key],
        UiNode::Button { variant: Some(v), label: Some(l), .. } if v == "secondary" && l == "Saved"
    ));

    // Push child view, then PopAndReplace returns to stack depth 1 with updated parent.
    let old_btn_key = session.view_by_id(ViewId(1)).unwrap().model.id_to_key["save_btn"];
    let sub: UiDoc = serde_json::from_value(json!({
        "title": "Edit",
        "blocks": [{ "type": "text", "text": "Editing" }]
    }))
    .unwrap();
    let pushed = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: eid,
        sequence: 2,
        update: UiUpdate::single_op(UiOp::PushView { doc: Box::new(sub) }),
        single_entry_ignore_missing: false,
    });
    let sub_vid = match pushed {
        EnvelopeOutcome::Applied {
            pushed_view: Some(v),
            ..
        } => v,
        other => panic!("expected pushed view, got {other:?}"),
    };
    assert_eq!(session.stack_depth(), 2);

    let (eid2, _) = session.executions.begin_execution(sub_vid, 1, None);
    let updated_parent: UiDoc = serde_json::from_value(json!({
        "title": "Settings Updated",
        "blocks": [{ "type": "text", "id": "done", "text": "Fresh List" }]
    }))
    .unwrap();
    let out = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: sub_vid,
        generation: 1,
        execution_id: eid2,
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PopAndReplace {
            doc: Box::new(updated_parent),
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(
        out,
        EnvelopeOutcome::Applied {
            popped_view: Some(p),
            replaced_parent_view: Some(ViewId(1)),
            ..
        } if p == sub_vid
    ));
    assert_eq!(session.stack_depth(), 1);
    assert_eq!(session.top().unwrap().id, ViewId(1));
    assert_eq!(session.top().unwrap().generation, 2);
    assert_eq!(
        session.top().unwrap().model.meta.title.as_deref(),
        Some("Settings Updated")
    );
    let new_done_key = session.view_by_id(ViewId(1)).unwrap().model.id_to_key["done"];
    assert_ne!(
        new_done_key, old_btn_key,
        "PopAndReplace must allocate fresh monotonic NodeKeys instead of reusing old keys"
    );
}

#[test]
fn atomic_batch_rejects_push_over_stack_limit_without_mutating_model() {
    let make_doc = |t: &str| {
        serde_json::from_value::<UiDoc>(json!({
            "title": t,
            "blocks": [{ "type": "text", "id": "lbl", "text": t }]
        }))
        .unwrap()
    };
    let mut session = UiSession::new(WindowId(1), make_doc("v1")).unwrap();
    let mut cur_vid = ViewId(1);
    for i in 2..=MAX_VIEW_STACK {
        let (eid, _) = session.executions.begin_execution(cur_vid, 1, None);
        let out = session.apply_envelope(UiEnvelope {
            window_id: WindowId(1),
            view_id: cur_vid,
            generation: 1,
            execution_id: eid,
            sequence: 1,
            update: UiUpdate::single_op(UiOp::PushView {
                doc: Box::new(make_doc(&format!("v{i}"))),
            }),
            single_entry_ignore_missing: false,
        });
        cur_vid = match out {
            EnvelopeOutcome::Applied {
                pushed_view: Some(v),
                ..
            } => v,
            other => panic!("expected push {i}, got {other:?}"),
        };
    }
    assert_eq!(session.stack_depth(), MAX_VIEW_STACK);

    let (eid, _) = session.executions.begin_execution(cur_vid, 1, None);
    let rejected = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: cur_vid,
        generation: 1,
        execution_id: eid,
        sequence: 1,
        update: UiUpdate::batch(
            vec![
                UiOp::PatchNode {
                    id: "lbl".into(),
                    patch: Box::new(serde_json::from_str(r#"{"text":"MUTATED"}"#).unwrap()),
                },
                UiOp::PushView {
                    doc: Box::new(make_doc("overflow")),
                },
            ],
            BatchMode::Atomic,
        ),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(rejected, EnvelopeOutcome::Rejected(_)));
    let top_key = session.top().unwrap().model.id_to_key["lbl"];
    assert!(matches!(
        &session.top().unwrap().model.nodes[&top_key],
        UiNode::Text { text, .. } if text == "v4"
    ));
}

#[test]
fn ensure_registered_enforces_latest_wins_and_prevents_stale_resurrection() {
    use crate::ui::ExecutionId;

    let make_doc = |t: &str| {
        serde_json::from_value::<UiDoc>(json!({
            "title": t,
            "blocks": [{ "type": "text", "id": "lbl", "text": t }]
        }))
        .unwrap()
    };
    let mut session = UiSession::new(WindowId(1), make_doc("init")).unwrap();
    session
        .executions
        .ensure_registered(ExecutionId(10), ViewId(1), 1);
    session
        .executions
        .ensure_registered(ExecutionId(20), ViewId(1), 1);
    // Stale execution ID lower than latest MUST be ignored even if never registered before.
    session
        .executions
        .ensure_registered(ExecutionId(15), ViewId(1), 1);

    let stale_out = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: ExecutionId(15),
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "lbl".into(),
            patch: Box::new(serde_json::from_str(r#"{"text":"STALE"}"#).unwrap()),
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(stale_out, EnvelopeOutcome::Dropped(_)));

    let old_out = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: ExecutionId(10),
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "lbl".into(),
            patch: Box::new(serde_json::from_str(r#"{"text":"OLD"}"#).unwrap()),
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(old_out, EnvelopeOutcome::Dropped(_)));

    let fresh_out = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: ExecutionId(20),
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "lbl".into(),
            patch: Box::new(serde_json::from_str(r#"{"text":"FRESH"}"#).unwrap()),
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(fresh_out, EnvelopeOutcome::Applied { .. }));
}

#[test]
fn non_top_view_cannot_pop_top_subview() {
    let make_doc = |t: &str| {
        serde_json::from_value::<UiDoc>(json!({
            "title": t,
            "blocks": [{ "type": "text", "id": "lbl", "text": t }]
        }))
        .unwrap()
    };
    let mut session = UiSession::new(WindowId(1), make_doc("root")).unwrap();
    let (e1, _) = session.executions.begin_execution(ViewId(1), 1, None);
    let pushed = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: e1,
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PushView {
            doc: Box::new(make_doc("child")),
        }),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(
        pushed,
        EnvelopeOutcome::Applied {
            pushed_view: Some(_),
            ..
        }
    ));
    assert_eq!(session.stack_depth(), 2);

    let (e2, _) = session.executions.begin_execution(ViewId(1), 1, None);
    let rejected = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: e2,
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PopView),
        single_entry_ignore_missing: false,
    });
    assert!(matches!(rejected, EnvelopeOutcome::Rejected(_)));
    assert_eq!(session.stack_depth(), 2);
}

#[test]
fn active_list_key_clears_on_replace_and_disable() {
    let doc: UiDoc = serde_json::from_value(serde_json::json!({
        "blocks": [{
            "type": "col",
            "id": "list",
            "keyboardNav": true,
            "children": [
                { "type": "listItem", "id": "item1", "title": "One" },
                { "type": "listItem", "id": "item2", "title": "Two" }
            ]
        }]
    }))
    .unwrap();
    let mut model = UiModel::from_doc(doc).unwrap();
    let list_key = model.id_to_key["list"];
    let item1_key = model.id_to_key["item1"];
    let item2_key = model.id_to_key["item2"];
    model.active_list_key.insert(list_key, Some(item1_key));

    // Disabling active item advances to item2 and marks list dirty.
    let res = model
        .apply_update(
            UiUpdate::single_op(UiOp::PatchNode {
                id: "item1".into(),
                patch: Box::new(serde_json::from_str(r#"{"disabled":true}"#).unwrap()),
            }),
            false,
        )
        .unwrap();
    assert!(res.dirty_containers.contains(&list_key));
    assert_eq!(model.active_list_key.get(&list_key), Some(&Some(item2_key)));

    // replaceChildren clears active_list_key to None while keeping keyboardNav registration.
    let res2 = model
        .apply_update(
            UiUpdate::single_op(UiOp::ReplaceChildren {
                id: "list".into(),
                children: vec![
                    serde_json::from_value(
                        serde_json::json!({ "type": "listItem", "id": "item3", "title": "Three" }),
                    )
                    .unwrap(),
                ],
            }),
            false,
        )
        .unwrap();
    assert!(res2.dirty_containers.contains(&list_key));
    assert_eq!(model.active_list_key.get(&list_key), Some(&None));
}

#[test]
fn stale_generation_envelope_with_higher_exec_id_does_not_kill_active_stream() {
    use crate::ui::ExecutionId;

    let make_doc = |t: &str| {
        serde_json::from_value::<UiDoc>(json!({
            "title": t,
            "blocks": [{ "type": "text", "id": "lbl", "text": t }]
        }))
        .unwrap()
    };
    let mut session = UiSession::new(WindowId(1), make_doc("init")).unwrap();
    let e5 = ExecutionId(5);
    let e6 = ExecutionId(6);

    // Execution 5 replaces root -> generation advances from 1 to 2 with handoff.
    let env_rep = UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: e5,
        sequence: 1,
        update: UiUpdate::replace(make_doc("gen2")),
        single_entry_ignore_missing: false,
    };
    session.ensure_execution_for_envelope(&env_rep);
    assert!(matches!(
        session.apply_envelope(env_rep),
        EnvelopeOutcome::Applied { generation: 2, .. }
    ));

    // A late envelope from execution 6 (higher ID, stale generation 1) arrives.
    let env_stale = UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: e6,
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "lbl".into(),
            patch: Box::new(serde_json::from_str(r#"{"text":"STALE"}"#).unwrap()),
        }),
        single_entry_ignore_missing: false,
    };
    session.ensure_execution_for_envelope(&env_stale);
    assert!(matches!(
        session.apply_envelope(env_stale),
        EnvelopeOutcome::Dropped(_)
    ));

    // Execution 5 MUST still be alive and able to patch gen 2.
    let env_live = UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 2,
        execution_id: e5,
        sequence: 2,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "lbl".into(),
            patch: Box::new(serde_json::from_str(r#"{"text":"LIVE"}"#).unwrap()),
        }),
        single_entry_ignore_missing: false,
    };
    session.ensure_execution_for_envelope(&env_live);
    assert!(matches!(
        session.apply_envelope(env_live),
        EnvelopeOutcome::Applied { .. }
    ));
}

#[test]
fn replace_top_local_does_not_collide_with_host_execution_ids() {
    use crate::ui::ExecutionId;

    let make_doc = |t: &str| {
        serde_json::from_value::<UiDoc>(json!({
            "title": t,
            "blocks": [{ "type": "text", "id": "lbl", "text": t }]
        }))
        .unwrap()
    };
    let mut session = UiSession::new(WindowId(1), make_doc("init")).unwrap();
    let e1 = UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: ExecutionId(1),
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "lbl".into(),
            patch: Box::new(serde_json::from_str(r#"{"text":"e1"}"#).unwrap()),
        }),
        single_entry_ignore_missing: false,
    };
    session.ensure_execution_for_envelope(&e1);
    assert!(matches!(
        session.apply_envelope(e1),
        EnvelopeOutcome::Applied { .. }
    ));

    // Host replaces top doc twice locally (must NOT consume ExecutionId(2) or (3)).
    session.replace_top_local(make_doc("local1")).unwrap();
    session.replace_top_local(make_doc("local2")).unwrap();
    assert_eq!(session.top().unwrap().generation, 3);

    // Subsequent host dispatch allocates ExecutionId(2) at sequence 1 on gen 3.
    let e2 = UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 3,
        execution_id: ExecutionId(2),
        sequence: 1,
        update: UiUpdate::single_op(UiOp::PatchNode {
            id: "lbl".into(),
            patch: Box::new(serde_json::from_str(r#"{"text":"e2"}"#).unwrap()),
        }),
        single_entry_ignore_missing: false,
    };
    session.ensure_execution_for_envelope(&e2);
    assert!(matches!(
        session.apply_envelope(e2),
        EnvelopeOutcome::Applied { .. }
    ));
}

#[test]
fn normalize_single_patch_accepts_youdao_children_with_inline_style_and_rejects_map_speak() {
    let ok_payload = json!({
        "status": "ok",
        "children": [
            { "type": "text", "text": "hello", "size": "lg", "weight": "semibold" },
            {
                "type": "row",
                "children": [{ "type": "text", "text": "CET4", "style": "examTag" }],
                "gap": "xs",
                "wrap": true
            },
            {
                "type": "row",
                "children": [
                    { "type": "text", "text": "n.", "tone": "muted", "size": "xs", "style": { "minWidth": 26 } },
                    { "type": "text", "text": "招呼", "size": "sm", "style": { "flex": 1 } }
                ],
                "gap": "xs",
                "align": "start"
            },
            {
                "type": "row",
                "children": [
                    { "type": "spacer", "size": 0 },
                    { "type": "text", "text": "foo", "size": "sm", "style": { "flex": 1 } }
                ],
                "gap": "xs",
                "align": "start"
            },
            { "type": "divider" },
            {
                "type": "row",
                "children": [
                    { "type": "button", "icon": "volume2", "speak": "hello", "tooltip": "朗读词头" },
                    { "type": "button", "icon": "copy", "copy": "hello\nn. 招呼", "tooltip": "复制释义" }
                ],
                "gap": "xs"
            }
        ]
    });
    let ops = normalize_single_patch_json("youdao", &ok_payload.to_string())
        .expect("valid youdao patch with inline style should deserialize");
    assert_eq!(ops.len(), 2);

    let bad_payload = json!({
        "status": "ok",
        "children": [
            {
                "type": "row",
                "children": [
                    { "type": "button", "icon": "volume2", "speak": { "l": { "i": "hello" } }, "tooltip": "朗读词头" }
                ],
                "gap": "xs"
            }
        ]
    });
    let err = normalize_single_patch_json("youdao", &bad_payload.to_string()).unwrap_err();
    assert!(
        err.contains("invalid children array: invalid type: map, expected a string"),
        "unexpected error: {err}"
    );
}

#[test]
fn parse_and_patch_reject_deeply_nested_json_before_deserializing() {
    use crate::ui::normalize::parse_ui_doc_json;

    let mut nested = String::new();
    for _ in 0..60 {
        nested.push_str(r#"{"a":"#);
    }
    nested.push('1');
    for _ in 0..60 {
        nested.push('}');
    }
    let err = parse_ui_doc_json(&nested).unwrap_err();
    assert!(
        err.contains("nesting depth exceeds limit"),
        "unexpected error: {err}"
    );

    let err_patch = normalize_single_patch_json("root", &nested).unwrap_err();
    assert!(
        err_patch.contains("nesting depth exceeds limit"),
        "unexpected error: {err_patch}"
    );
}

#[test]
fn scroll_virtualized_and_estimated_item_height_sanitize() {
    use crate::ui::normalize::parse_ui_doc_json;

    let raw = json!({
        "blocks": [{
            "type": "scroll",
            "id": "vlist",
            "height": 300,
            "virtualized": true,
            "estimatedItemHeight": 9999,
            "children": [
                { "type": "listItem", "id": "it-1", "title": "Alpha" }
            ]
        }]
    })
    .to_string();
    let doc = parse_ui_doc_json(&raw).expect("valid virtualized scroll doc");
    match &doc.blocks[0] {
        UiNode::Scroll {
            virtualized,
            estimated_item_height,
            ..
        } => {
            assert!(*virtualized);
            assert_eq!(*estimated_item_height, Some(600.0));
        }
        other => panic!("expected Scroll, got {other:?}"),
    }
}

#[test]
fn row_supports_on_press_hover_bg_and_style_patch() {
    use crate::ui::normalize::parse_ui_doc_json;

    let raw = json!({
        "blocks": [{
            "type": "row",
            "id": "r1",
            "style": {
                "padding": [8, 10],
                "radius": 8,
                "hoverBg": { "light": "#0000000D", "dark": "#FFFFFF14" }
            },
            "on": {
                "press": { "action": "openItem", "payload": { "id": 42 } }
            },
            "children": [
                { "type": "text", "id": "t1", "text": "Row label" }
            ]
        }]
    })
    .to_string();
    let doc = parse_ui_doc_json(&raw).expect("valid clickable row doc");
    let mut model = UiModel::from_doc(doc).expect("row model builds");
    let row_key = model.id_to_key["r1"];
    match &model.nodes[&row_key] {
        UiNode::Row { common, on, .. } => {
            assert!(on.contains_key("press"));
            let Some(crate::ui::StyleRef::Inline(st)) = &common.style else {
                panic!("expected inline style");
            };
            assert!(st.hover_bg.is_some());
        }
        other => panic!("expected Row, got {other:?}"),
    }

    model
        .apply_update(
            UiUpdate::single_op(UiOp::PatchNode {
                id: "r1".into(),
                patch: Box::new(
                    serde_json::from_value(json!({
                        "style": {
                            "bg": { "light": "#007AFF1C", "dark": "#0A84FF33" },
                            "hoverBg": { "light": "#0000000D", "dark": "#FFFFFF14" }
                        }
                    }))
                    .unwrap(),
                ),
            }),
            false,
        )
        .expect("patchNode style succeeds");
    match &model.nodes[&row_key] {
        UiNode::Row { common, .. } => {
            let Some(crate::ui::StyleRef::Inline(st)) = &common.style else {
                panic!("expected patched inline style");
            };
            assert!(st.bg.is_some());
            assert!(st.hover_bg.is_some());
        }
        other => panic!("expected Row, got {other:?}"),
    }
}

#[test]
fn virtualized_list_with_100_rich_rows_passes_budget() {
    use crate::ui::normalize::parse_ui_doc_json;

    let rows: Vec<serde_json::Value> = (0..100)
        .map(|i| {
            json!({
                "type": "row",
                "id": format!("clip-item-{i}"),
                "gap": "xs",
                "align": "center",
                "style": {
                    "padding": [7, 10],
                    "radius": 8,
                    "minHeight": 52,
                    "hoverBg": { "light": "#0000000D", "dark": "#FFFFFF14" }
                },
                "children": [
                    {
                        "type": "row",
                        "id": format!("clip-main-{i}"),
                        "gap": "sm",
                        "align": "center",
                        "style": { "flex": 1 },
                        "on": { "press": { "action": "paste", "payload": { "id": i } } },
                        "children": [
                            {
                                "type": "col",
                                "gap": "none",
                                "style": { "flex": 1 },
                                "children": [
                                    { "type": "text", "text": format!("Entry {i}"), "weight": "medium" },
                                    { "type": "text", "text": "12 chars · app · 12:00", "tone": "muted" }
                                ]
                            }
                        ]
                    },
                    { "type": "button", "id": format!("clip-pin-{i}"), "icon": "star", "variant": "ghost" },
                    { "type": "button", "id": format!("clip-plain-{i}"), "icon": "eraser", "variant": "ghost" },
                    { "type": "button", "id": format!("clip-act-{i}"), "icon": "zap", "variant": "ghost" },
                    { "type": "button", "id": format!("clip-copy-{i}"), "icon": "copy", "variant": "ghost" },
                    { "type": "button", "id": format!("clip-del-{i}"), "icon": "trash", "variant": "ghost" }
                ]
            })
        })
        .collect();
    let raw = json!({
        "blocks": [{
            "type": "scroll",
            "id": "clipList",
            "virtualized": true,
            "estimatedItemHeight": 64,
            "height": 440,
            "children": rows
        }]
    })
    .to_string();
    let doc = parse_ui_doc_json(&raw).expect("100 rich rows must fit budget");
    let model = UiModel::from_doc(doc).expect("100 rich rows model builds");
    assert!(model.nodes.len() >= 1_000);
}

#[test]
fn scroll_to_op_normalizes_reveal_alignments() {
    let doc: UiDoc = serde_json::from_value(json!({
        "blocks": [{ "type": "text", "id": "row-1", "text": "hello" }]
    }))
    .unwrap();
    let mut model = UiModel::from_doc(doc).unwrap();
    for (input, expected) in [
        ("top", "top"),
        ("bottom", "bottom"),
        ("nearest", "nearest"),
        ("START", "start"),
        ("center", "center"),
        ("end", "end"),
        ("invalid", "bottom"),
    ] {
        let res = model
            .apply_update(
                UiUpdate::single_op(UiOp::ScrollTo {
                    id: "row-1".into(),
                    to: input.into(),
                }),
                false,
            )
            .expect("scrollTo applies");
        assert!(
            matches!(
                res.effects.as_slice(),
                [UiModelEffect::ScrollTo { to, .. }] if to == expected
            ),
            "expected {expected} for input {input}, got {:?}",
            res.effects
        );
    }
}

#[test]
fn in_place_fast_path_applies_streaming_ops_and_guards_text_budget() {
    let doc: UiDoc = serde_json::from_value(json!({
        "title": "Stream",
        "blocks": [{ "type": "text", "id": "body", "text": "hello" }]
    }))
    .unwrap();
    let mut session = UiSession::new(WindowId(1), doc).unwrap();
    let (eid, _) = session.executions.begin_execution(ViewId(1), 1, None);

    let patch_ok = UiUpdate::single_op(UiOp::PatchNode {
        id: "body".into(),
        patch: Box::new(serde_json::from_value(json!({ "appendText": " world" })).unwrap()),
    });
    assert!(
        session
            .view_by_id(ViewId(1))
            .unwrap()
            .model
            .can_apply_atomically_in_place(&patch_ok)
    );
    let out = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: eid,
        sequence: 1,
        update: patch_ok,
        single_entry_ignore_missing: false,
    });
    assert!(matches!(out, EnvelopeOutcome::Applied { .. }));
    let k = session.view_by_id(ViewId(1)).unwrap().model.id_to_key["body"];
    assert!(matches!(
        &session.view_by_id(ViewId(1)).unwrap().model.nodes[&k],
        UiNode::Text { text, .. } if text == "hello world"
    ));

    // A patch exceeding MAX_VIEW_TEXT_BYTES falls back to staged clone and rejects cleanly.
    let huge = "x".repeat(crate::ui::MAX_VIEW_TEXT_BYTES);
    let patch_too_big = UiUpdate::single_op(UiOp::PatchNode {
        id: "body".into(),
        patch: Box::new(serde_json::from_value(json!({ "appendText": huge })).unwrap()),
    });
    assert!(
        !session
            .view_by_id(ViewId(1))
            .unwrap()
            .model
            .can_apply_atomically_in_place(&patch_too_big)
    );
    let err_out = session.apply_envelope(UiEnvelope {
        window_id: WindowId(1),
        view_id: ViewId(1),
        generation: 1,
        execution_id: eid,
        sequence: 2,
        update: patch_too_big,
        single_entry_ignore_missing: false,
    });
    assert!(matches!(
        err_out,
        EnvelopeOutcome::Rejected(UiTxError::BudgetExceeded(_))
    ));
    assert!(matches!(
        &session.view_by_id(ViewId(1)).unwrap().model.nodes[&k],
        UiNode::Text { text, .. } if text == "hello world"
    ));
}

#[test]
fn ui_doc_timers_sanitize_and_set_meta_updates_or_clears() {
    let mut raw_timers = Vec::new();
    raw_timers.push(json!({ "id": "  ", "intervalMs": 500 }));
    raw_timers.push(json!({ "id": "fast", "intervalMs": 10, "action": "tick" }));
    raw_timers.push(json!({ "id": "fast", "intervalMs": 5000, "action": "dup" }));
    for i in 0..10 {
        raw_timers.push(json!({ "id": format!("t{i}"), "intervalMs": 1000 }));
    }
    let doc: UiDoc = serde_json::from_value(json!({
        "timers": raw_timers,
        "blocks": [{ "type": "text", "id": "lbl", "text": "timer" }]
    }))
    .unwrap();
    let mut session = UiSession::new(WindowId(1), doc).unwrap();
    let timers = &session.view_by_id(ViewId(1)).unwrap().model.meta.timers;
    assert_eq!(timers.len(), crate::ui::MAX_TIMERS_PER_VIEW);
    assert_eq!(timers[0].id, "fast");
    assert_eq!(timers[0].interval_ms, crate::ui::MIN_TIMER_INTERVAL_MS);
    assert_eq!(timers[0].action.as_deref(), Some("tick"));
    assert!(timers[0].enabled);

    let (eid, _) = session.executions.begin_execution(ViewId(1), 1, None);
    let set_op = UiUpdate::single_op(UiOp::SetMeta {
        title: PatchField::Absent,
        source: PatchField::Absent,
        copy_text: PatchField::Absent,
        timers: PatchField::Set(vec![crate::ui::UiTimerSpec {
            id: "clock".into(),
            interval_ms: 99_999_999,
            action: None,
            payload: Some(json!({ "zone": "UTC" })),
            enabled: true,
        }]),
    });
    assert!(matches!(
        session.apply_envelope(UiEnvelope {
            window_id: WindowId(1),
            view_id: ViewId(1),
            generation: 1,
            execution_id: eid,
            sequence: 1,
            update: set_op,
            single_entry_ignore_missing: false,
        }),
        EnvelopeOutcome::Applied { .. }
    ));
    let updated = &session.view_by_id(ViewId(1)).unwrap().model.meta.timers;
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].id, "clock");
    assert_eq!(updated[0].interval_ms, crate::ui::MAX_TIMER_INTERVAL_MS);

    let clear_op = UiUpdate::single_op(UiOp::SetMeta {
        title: PatchField::Absent,
        source: PatchField::Absent,
        copy_text: PatchField::Absent,
        timers: PatchField::Clear,
    });
    assert!(matches!(
        session.apply_envelope(UiEnvelope {
            window_id: WindowId(1),
            view_id: ViewId(1),
            generation: 1,
            execution_id: eid,
            sequence: 2,
            update: clear_op,
            single_entry_ignore_missing: false,
        }),
        EnvelopeOutcome::Applied { .. }
    ));
    assert!(
        session
            .view_by_id(ViewId(1))
            .unwrap()
            .model
            .meta
            .timers
            .is_empty()
    );
}

#[test]
fn node_common_context_menu_sanitizes_and_patches_set_clear() {
    let raw = json!({
        "blocks": [
            {
                "type": "row",
                "id": "clip-item-1",
                "contextMenu": [
                    { "id": "actions", "label": "Run actions", "action": "triggerActions", "payload": { "id": 1 } },
                    { "divider": true },
                    { "id": "del", "label": "Delete", "tone": "danger", "action": "delete", "payload": { "id": 1 } }
                ],
                "children": [{ "type": "text", "text": "hello" }]
            },
            {
                "type": "row",
                "id": "empty-menu-row",
                "contextMenu": [],
                "children": [{ "type": "text", "text": "world" }]
            }
        ]
    });
    let doc = serde_json::from_value::<UiDoc>(raw)
        .unwrap()
        .sanitize()
        .expect("sanitize");

    let UiNode::Row { common, .. } = &doc.blocks[0] else {
        panic!("expected row");
    };
    let items = common.context_menu.as_ref().expect("contextMenu kept");
    assert_eq!(items.len(), 3);
    assert_eq!(
        doc.resolve_action(&items[0].on["press"])
            .unwrap()
            .action
            .as_deref(),
        Some("triggerActions")
    );
    assert!(items[1].divider);
    assert_eq!(items[2].tone.as_deref(), Some("danger"));

    let UiNode::Row {
        common: empty_c, ..
    } = &doc.blocks[1]
    else {
        panic!("expected empty-menu row");
    };
    assert!(empty_c.context_menu.is_none());

    let mut session = UiSession::new(WindowId(1), doc).expect("session");
    let (eid, _) = session.executions.begin_execution(ViewId(1), 1, None);
    let patch_set = UiUpdate::single_op(UiOp::PatchNode {
        id: "clip-item-1".to_owned(),
        patch: Box::new(NodePropsPatch {
            context_menu: PatchField::Set(vec![
                serde_json::from_value(json!({
                    "id": "copy",
                    "label": "Copy only",
                    "action": "copy"
                }))
                .unwrap(),
            ]),
            ..Default::default()
        }),
    });
    assert!(matches!(
        session.apply_envelope(UiEnvelope {
            window_id: WindowId(1),
            view_id: ViewId(1),
            generation: 1,
            execution_id: eid,
            sequence: 1,
            update: patch_set,
            single_entry_ignore_missing: false,
        }),
        EnvelopeOutcome::Applied { .. }
    ));
    let view = session.view_by_id(ViewId(1)).unwrap();
    let key = *view.model.id_to_key.get("clip-item-1").unwrap();
    let UiNode::Row { common, .. } = view.model.nodes.get(&key).unwrap() else {
        panic!("expected row");
    };
    assert_eq!(common.context_menu.as_ref().unwrap().len(), 1);
    assert_eq!(
        view.model.nodes.get(&key).unwrap().text_byte_len(),
        "Copy only".len()
    );

    let patch_clear = UiUpdate::single_op(UiOp::PatchNode {
        id: "clip-item-1".to_owned(),
        patch: Box::new(NodePropsPatch {
            context_menu: PatchField::Clear,
            ..Default::default()
        }),
    });
    assert!(matches!(
        session.apply_envelope(UiEnvelope {
            window_id: WindowId(1),
            view_id: ViewId(1),
            generation: 1,
            execution_id: eid,
            sequence: 2,
            update: patch_clear,
            single_entry_ignore_missing: false,
        }),
        EnvelopeOutcome::Applied { .. }
    ));
    let view = session.view_by_id(ViewId(1)).unwrap();
    let UiNode::Row { common, .. } = view.model.nodes.get(&key).unwrap() else {
        panic!("expected row");
    };
    assert!(common.context_menu.is_none());
}

#[test]
fn file_drop_action_sanitizes_and_resolves_on_doc_and_nodes() {
    let raw = json!({
        "actions": {
            "handleDrop": { "action": "onFiles", "payload": { "source": "doc" } }
        },
        "on": {
            "fileDrop": "handleDrop"
        },
        "blocks": [
            {
                "type": "col",
                "id": "dropzone",
                "on": {
                    "fileDrop": { "action": "zoneDrop", "debounceMs": 99999 }
                },
                "children": []
            },
            {
                "type": "canvas",
                "id": "cvs",
                "on": {
                    "fileDrop": "handleDrop"
                },
                "children": []
            }
        ]
    });
    let doc = serde_json::from_value::<UiDoc>(raw)
        .unwrap()
        .sanitize()
        .expect("sanitize");
    assert_eq!(
        doc.resolve_action(&doc.on["fileDrop"])
            .unwrap()
            .action
            .as_deref(),
        Some("onFiles")
    );
    let zone_on = doc.blocks[0].on().expect("col has on");
    let zone_spec = doc.resolve_action(&zone_on["fileDrop"]).unwrap();
    assert_eq!(zone_spec.action.as_deref(), Some("zoneDrop"));
    assert_eq!(zone_spec.debounce_ms, Some(5_000));
    let cvs_on = doc.blocks[1].on().expect("canvas has on");
    assert_eq!(
        doc.resolve_action(&cvs_on["fileDrop"])
            .unwrap()
            .action
            .as_deref(),
        Some("onFiles")
    );
}

#[test]
fn slider_sanitizes_registers_form_value_and_patches() {
    let raw = json!({
        "blocks": [
            {
                "type": "slider",
                "id": "quality",
                "label": "Quality",
                "unit": "%",
                "min": 10,
                "max": 100,
                "step": 5,
                "value": 150,
                "on": { "change": { "action": "setQuality" } }
            }
        ]
    });
    let doc = serde_json::from_value::<UiDoc>(raw)
        .unwrap()
        .sanitize()
        .expect("sanitize slider");
    let mut session = UiSession::new(WindowId(1), doc).expect("create session");
    let view = session.view_by_id(ViewId(1)).unwrap();
    // Out-of-range initial value 150 clamps to max=100 and seeds form_values.
    assert_eq!(view.model.form_values.get("quality"), Some(&json!(100.0)));

    let (eid, _) = session.executions.begin_execution(ViewId(1), 1, None);
    let patch_op = UiUpdate::single_op(UiOp::PatchNode {
        id: "quality".into(),
        patch: Box::new(NodePropsPatch {
            value: PatchField::Set(json!(45)),
            min: Some(20.0),
            max: Some(80.0),
            label: PatchField::Set("JPEG Quality".into()),
            unit: PatchField::Set("pt".into()),
            disabled: Some(true),
            ..Default::default()
        }),
    });
    assert!(matches!(
        session.apply_envelope(UiEnvelope {
            window_id: WindowId(1),
            view_id: ViewId(1),
            generation: 1,
            execution_id: eid,
            sequence: 1,
            update: patch_op,
            single_entry_ignore_missing: false,
        }),
        EnvelopeOutcome::Applied { .. }
    ));

    let view = session.view_by_id(ViewId(1)).unwrap();
    assert_eq!(view.model.form_values.get("quality"), Some(&json!(45.0)));
    let key = view.model.id_to_key["quality"];
    match &view.model.nodes[&key] {
        UiNode::Slider {
            value,
            min,
            max,
            label,
            unit,
            disabled,
            ..
        } => {
            assert_eq!(*value, 45.0);
            assert_eq!(*min, 20.0);
            assert_eq!(*max, 80.0);
            assert_eq!(label.as_deref(), Some("JPEG Quality"));
            assert_eq!(unit.as_deref(), Some("pt"));
            assert!(*disabled);
        }
        other => panic!("expected slider, got {other:?}"),
    }
}

#[test]
fn diff_node_parses_sanitizes_and_patches_live() {
    let raw = serde_json::json!({
        "title": "Diff Card",
        "blocks": [
            {
                "type": "diff",
                "id": "d1",
                "original": "hello old world",
                "modified": "hello new",
                "mode": "SPLIT",
                "originalLabel": "Before",
                "modifiedLabel": "After",
                "showModeSwitch": true
            }
        ]
    })
    .to_string();
    let doc = parse_ui_doc_json(&raw).expect("diff doc parses");
    let mut session = UiSession::new(WindowId(1), doc).unwrap();
    let (eid, _) = session
        .executions
        .begin_execution(ViewId(1), 1, Some("diff".into()));

    let key = session.view_by_id(ViewId(1)).unwrap().model.id_to_key["d1"];
    match &session.view_by_id(ViewId(1)).unwrap().model.nodes[&key] {
        UiNode::Diff {
            original,
            modified,
            mode,
            original_label,
            modified_label,
            show_mode_switch,
            ..
        } => {
            assert_eq!(original, "hello old world");
            assert_eq!(modified, "hello new");
            assert_eq!(mode.as_deref(), Some("split"));
            assert_eq!(original_label.as_deref(), Some("Before"));
            assert_eq!(modified_label.as_deref(), Some("After"));
            assert!(*show_mode_switch);
        }
        other => panic!("expected diff node, got {other:?}"),
    }

    let upd = UiUpdate::single_op(UiOp::PatchNode {
        id: "d1".into(),
        patch: Box::new(NodePropsPatch {
            append_text: Some(" world!".into()),
            mode: PatchField::Set("inline".into()),
            ..Default::default()
        }),
    });
    assert!(matches!(
        session.apply_envelope(UiEnvelope {
            window_id: WindowId(1),
            view_id: ViewId(1),
            generation: 1,
            execution_id: eid,
            sequence: 1,
            update: upd,
            single_entry_ignore_missing: false,
        }),
        EnvelopeOutcome::Applied { .. }
    ));

    match &session.view_by_id(ViewId(1)).unwrap().model.nodes[&key] {
        UiNode::Diff { modified, mode, .. } => {
            assert_eq!(modified, "hello new world!");
            assert_eq!(mode.as_deref(), Some("inline"));
        }
        other => panic!("expected diff node, got {other:?}"),
    }
}
