#![allow(unused_imports)]

use std::{
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use crate::mock::*;
use mioclip_app::{
    AboutFixture, SelectionBarOverlayFixture, StartupHudFixture, TestHost, TestHostProps,
    ToolbarFixture, TooltipFixture,
    backend::{
        ActionOffer, AppBackend, AppRuleItem, AppSnapshot, BackupPreview, BackupRestoreReport,
        BackupSummary, BatchUpdateItem, BatchUpdatePreview, BatchUpdateResult, ChoiceItem,
        CloudSyncPublicConfig, CloudTestReport, CloudUploadReport, ExtensionAppFilterView,
        ExtensionField, ExtensionItem, ExtensionSourceFile, ExtensionSourceView, InstallPreview,
        ListSubField, LocalBoxFuture, RuleItemView, RuleSubscriptionView, S3PublicConfig,
        SaveCloudSyncInput, StoreCatalog, StoreExtensionItem, StoreInstallResult,
        StoreSourceProbeResult, SubProbePreview, SyncResult, TodayStats, UsageBucket, UsageReport,
        UsageTriggers, WebDavPublicConfig,
    },
    build_app_with_backend, register_test_fixture,
    updater::{AppUpdateInfo, ShellInfo, UpdateDriver, UpdateFuture, UpdateProgress},
};
use nsh_core::{
    geometry::{Points, Size},
    platform::Os,
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root, windowed_root_with};

#[test]
fn card_scroll_viewport_never_clips_below_bubble_and_scroll_node_works() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_ui};
    use mioclip_app::ui::ui_engine::UiCallbacks;
    use mioclip_exec::ui::UiDoc;
    use nsh_core::prelude::*;

    // Case 1: Tall card with fixed header + fixed footer + 18 blocks inside maxHeight: 420.
    let tall_blocks: Vec<serde_json::Value> = (0..18)
        .map(|i| {
            serde_json::json!({
                "type": "group",
                "id": format!("blk_{i}"),
                "title": format!("Engine {i}"),
                "children": [
                    { "type": "text", "text": format!("Line A for engine {i}") },
                    { "type": "text", "text": format!("Line B for engine {i}") }
                ]
            })
        })
        .collect();
    let tall_doc = serde_json::from_value::<UiDoc>(serde_json::json!({
        "frameless": true,
        "width": 420,
        "maxHeight": 420,
        "header": {
            "type": "col",
            "id": "card_header",
            "gap": "sm",
            "children": [
                { "type": "text", "text": "Header Line 1", "size": "lg" },
                { "type": "text", "text": "Header Line 2", "size": "sm" },
                { "type": "text", "text": "Header Line 3", "size": "sm" }
            ]
        },
        "blocks": tall_blocks,
        "footer": {
            "type": "row",
            "id": "card_footer",
            "children": [
                { "type": "text", "text": "Pinned Footer Status", "size": "xs" }
            ]
        }
    }))
    .unwrap()
    .sanitize()
    .unwrap();

    let fid1 = register_test_fixture(move || {
        let doc_sig = signal(tall_doc.clone());
        let state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "all".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 901,
            window: tall_doc.window.clone(),
            ui_doc: Some(tall_doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        view()
            .p(px(16.0))
            .w(px(560.0))
            .h(px(720.0))
            .child(result_bubble_with_ui(
                state,
                Some(doc_sig),
                Some(UiCallbacks::default()),
                |_| {},
                |_| {},
                |_| {},
                || {},
                None,
            ))
            .into_element()
    });

    let cfg1 = EngineConfig {
        viewport: Size::new(Points(560.0), Points(720.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid1,
        }))
    };
    let mut app1 = Headless::start(cfg1).expect("start tall scroll card test");
    app1.wait_for("id:result-bubble")?;
    app1.wait_for("id:card-blocks-scroll")?;
    app1.wait_for("id:card-node-card_footer")?;

    let screen1 = app1.screen();
    let bubble = screen1
        .layout("id:result-bubble")?
        .ok_or("missing result-bubble")?;
    let scroll_rect = screen1
        .layout("id:card-blocks-scroll")?
        .ok_or("missing card-blocks-scroll")?;
    let footer = screen1
        .layout("id:card-node-card_footer")?
        .ok_or("missing card_footer")?;

    let by0 = bubble.bounds.origin.y.0;
    let bh = bubble.bounds.size.height.0;
    let sy0 = scroll_rect.bounds.origin.y.0;
    let sh = scroll_rect.bounds.size.height.0;
    let fy0 = footer.bounds.origin.y.0;
    let fh = footer.bounds.size.height.0;

    assert!(
        bh <= 421.0,
        "tall card exceeded maxHeight: bubble={bubble:?}"
    );
    assert!(
        sh >= 120.0,
        "scroll viewport collapsed too small: scroll={scroll_rect:?}, bubble={bubble:?}, footer={footer:?}"
    );
    assert!(
        sy0 + sh <= by0 + bh + 1.0,
        "scroll viewport clipped below bubble: scroll={scroll_rect:?}, bubble={bubble:?}, footer={footer:?}"
    );
    assert!(
        fy0 + fh <= by0 + bh + 1.0,
        "footer clipped below bubble: footer={footer:?}, bubble={bubble:?}, scroll={scroll_rect:?}"
    );
    assert!(
        fy0 >= sy0 + sh - 1.0,
        "footer overlaps scroll viewport: footer={footer:?}, scroll={scroll_rect:?}"
    );

    // Case 2: Short card in maxHeight: 500 should shrink-wrap cleanly.
    let short_doc = serde_json::from_value::<UiDoc>(serde_json::json!({
        "frameless": true,
        "width": 360,
        "maxHeight": 500,
        "blocks": [
            { "type": "text", "text": "Short line 1" },
            { "type": "text", "text": "Short line 2" }
        ]
    }))
    .unwrap()
    .sanitize()
    .unwrap();

    let fid2 = register_test_fixture(move || {
        let doc_sig = signal(short_doc.clone());
        let state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 2,
            place: BarPlace::Below,
            text: "hi".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 902,
            window: short_doc.window.clone(),
            ui_doc: Some(short_doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        view()
            .p(px(16.0))
            .w(px(560.0))
            .h(px(720.0))
            .child(result_bubble_with_ui(
                state,
                Some(doc_sig),
                Some(UiCallbacks::default()),
                |_| {},
                |_| {},
                |_| {},
                || {},
                None,
            ))
            .into_element()
    });

    let cfg2 = EngineConfig {
        viewport: Size::new(Points(560.0), Points(720.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid2,
        }))
    };
    let mut app2 = Headless::start(cfg2).expect("start short card test");
    app2.wait_for("id:result-bubble")?;
    let short_bubble = app2
        .screen()
        .layout("id:result-bubble")?
        .ok_or("missing short bubble")?;
    assert!(
        short_bubble.bounds.size.height.0 < 260.0,
        "short card stretched unexpectedly: {short_bubble:?}"
    );

    // Case 3: Explicit UiNode::Scroll (vertical maxHeight: 120 + horizontal).
    let inner_rows: Vec<serde_json::Value> = (0..12)
        .map(|i| serde_json::json!({ "type": "text", "text": format!("Inner item {i}") }))
        .collect();
    let h_items: Vec<serde_json::Value> = (0..8)
        .map(|i| serde_json::json!({ "type": "text", "text": format!("Chip-{i}") }))
        .collect();
    let scroll_node_doc = serde_json::from_value::<UiDoc>(serde_json::json!({
        "title": "Scroll Primitive",
        "width": 360,
        "maxHeight": 500,
        "blocks": [
            {
                "type": "scroll",
                "id": "inner_scroll",
                "maxHeight": 120,
                "gap": "xs",
                "children": inner_rows
            },
            {
                "type": "scroll",
                "id": "h_scroll",
                "direction": "horizontal",
                "gap": "sm",
                "children": h_items
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .unwrap();

    let fid3 = register_test_fixture(move || {
        let doc_sig = signal(scroll_node_doc.clone());
        let state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 3,
            place: BarPlace::Below,
            text: "scroll".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 903,
            window: scroll_node_doc.window.clone(),
            ui_doc: Some(scroll_node_doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        view()
            .p(px(16.0))
            .w(px(560.0))
            .h(px(720.0))
            .child(result_bubble_with_ui(
                state,
                Some(doc_sig),
                Some(UiCallbacks::default()),
                |_| {},
                |_| {},
                |_| {},
                || {},
                None,
            ))
            .into_element()
    });

    let cfg3 = EngineConfig {
        viewport: Size::new(Points(560.0), Points(720.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid3,
        }))
    };
    let mut app3 = Headless::start(cfg3).expect("start scroll node test");
    app3.wait_for("id:card-node-inner_scroll")?;
    app3.wait_for("id:card-node-h_scroll")?;
    let inner_layout = app3
        .screen()
        .layout("id:card-node-inner_scroll")?
        .ok_or("missing inner_scroll")?;
    assert!(
        inner_layout.bounds.size.height.0 <= 122.0,
        "vertical UiNode::Scroll did not clamp maxHeight: {inner_layout:?}"
    );
    Ok(())
}

#[test]
fn card_multiline_input_renders_tall_and_preserves_newlines() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_ui};
    use mioclip_app::ui::ui_engine::UiCallbacks;
    use mioclip_exec::ui::UiDoc;
    use nsh_core::prelude::*;

    let captured = Arc::new(Mutex::new(None::<String>));
    let cap_ui = Arc::clone(&captured);

    let doc = serde_json::from_value::<UiDoc>(serde_json::json!({
        "title": "Multiline Input",
        "width": 400,
        "maxHeight": 420,
        "blocks": [
            {
                "type": "input",
                "id": "note",
                "multiline": true,
                "rows": 4,
                "value": "line 1\nline 2",
                "placeholder": "Enter multiline note..."
            },
            {
                "type": "button",
                "id": "send",
                "label": "Send",
                "action": "submit_note"
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .unwrap();

    let fid = register_test_fixture(move || {
        let doc_sig = signal(doc.clone());
        let state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "note".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 950,
            window: doc.window.clone(),
            ui_doc: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let cap = Arc::clone(&cap_ui);
        let cbs = UiCallbacks {
            on_event: Rc::new(move |ev| {
                if ev.action.as_deref() == Some("submit_note") {
                    *cap.lock().unwrap() = ev
                        .values
                        .get("note")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned);
                }
            }),
            ..Default::default()
        };
        view()
            .p(px(16.0))
            .w(px(520.0))
            .h(px(520.0))
            .child(result_bubble_with_ui(
                state,
                Some(doc_sig),
                Some(cbs),
                |_| {},
                |_| {},
                |_| {},
                || {},
                None,
            ))
            .into_element()
    });

    let cfg = EngineConfig {
        viewport: Size::new(Points(520.0), Points(520.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    let mut app = Headless::start(cfg).expect("start multiline input test");
    app.wait_for("id:card-input-note")?;
    let inp_layout = app
        .screen()
        .layout("id:card-input-note")?
        .ok_or("missing card-input-note")?;
    assert!(
        inp_layout.bounds.size.height.0 >= 70.0,
        "multiline input height too small: {inp_layout:?}"
    );

    app.press("id:card-btn-send")?;
    assert_eq!(captured.lock().unwrap().as_deref(), Some("line 1\nline 2"));
    Ok(())
}

#[test]
fn card_tabs_list_item_hidden_and_select_options_work() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_ui};
    use mioclip_app::ui::ui_engine::UiCallbacks;
    use mioclip_exec::ui::{UiDoc, UiNodePatch};
    use nsh_base::button;
    use nsh_core::prelude::*;

    let last_events = Arc::new(Mutex::new(Vec::<(String, String, Option<String>)>::new()));
    let ev_ui = Arc::clone(&last_events);

    let doc = serde_json::from_value::<UiDoc>(serde_json::json!({
        "title": "V1 Primitives",
        "width": 440,
        "maxHeight": 540,
        "blocks": [
            {
                "type": "tabs",
                "id": "mode",
                "value": "dict",
                "variant": "segmented",
                "on": { "change": { "action": "tab_changed" } },
                "tabs": [
                    {
                        "id": "dict",
                        "label": "词典",
                        "icon": "book",
                        "children": [
                            { "type": "text", "id": "dict_body", "text": "词典专属内容" }
                        ]
                    },
                    {
                        "id": "ai",
                        "label": "AI",
                        "icon": "sparkles",
                        "children": [
                            { "type": "text", "id": "ai_body", "text": "AI 专属内容" }
                        ]
                    }
                ]
            },
            {
                "type": "tabs",
                "id": "subtabs",
                "value": "t1",
                "variant": "underline",
                "tabs": [
                    { "id": "t1", "label": "概要", "children": [{ "type": "text", "text": "概要内容" }] },
                    { "id": "t2", "label": "详情", "children": [{ "type": "text", "text": "详情内容" }] }
                ]
            },
            {
                "type": "listItem",
                "id": "item_1",
                "icon": "sparkles",
                "title": "历史记录一",
                "subtitle": "副标题说明",
                "trailing": "12:00",
                "action": "open_item"
            },
            {
                "type": "text",
                "id": "hide_me",
                "text": "可隐藏提示"
            },
            {
                "type": "select",
                "id": "lang_sel",
                "value": "en",
                "options": [
                    { "label": "English", "value": "en" }
                ]
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .unwrap();

    let fid = register_test_fixture(move || {
        let doc_sig = signal(doc.clone());
        let state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "v1".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 960,
            window: doc.window.clone(),
            ui_doc: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let ev_cb = Arc::clone(&ev_ui);
        let cbs = UiCallbacks {
            on_event: Rc::new(move |ev| {
                ev_cb.lock().unwrap().push((
                    ev.component,
                    ev.id,
                    ev.value.and_then(|v| v.as_str().map(str::to_owned)),
                ));
            }),
            ..Default::default()
        };
        view()
            .p(px(16.0))
            .w(px(560.0))
            .h(px(640.0))
            .child(result_bubble_with_ui(
                state,
                Some(doc_sig),
                Some(cbs),
                |_| {},
                |_| {},
                |_| {},
                || {},
                None,
            ))
            .child(
                button()
                    .test_id("patch-tab-dict")
                    .on_press(move || {
                        if let Some(mut d) = doc_sig.try_get() {
                            d.apply_patch(
                                "mode",
                                UiNodePatch {
                                    value: Some("dict".into()),
                                    ..Default::default()
                                },
                            );
                            let _ = doc_sig.try_set(d);
                        }
                    })
                    .child(text("ToDict")),
            )
            .child(
                button()
                    .test_id("patch-item")
                    .on_press(move || {
                        if let Some(mut d) = doc_sig.try_get() {
                            d.apply_patch(
                                "item_1",
                                UiNodePatch {
                                    selected: Some(true),
                                    trailing: Some("已选中".into()),
                                    ..Default::default()
                                },
                            );
                            let _ = doc_sig.try_set(d);
                        }
                    })
                    .child(text("PatchItem")),
            )
            .child(
                button()
                    .test_id("patch-hide")
                    .on_press(move || {
                        if let Some(mut d) = doc_sig.try_get() {
                            d.apply_patch(
                                "hide_me",
                                UiNodePatch {
                                    hidden: Some(mioclip_exec::ui::NodeVisibility::Collapse),
                                    ..Default::default()
                                },
                            );
                            let _ = doc_sig.try_set(d);
                        }
                    })
                    .child(text("Hide")),
            )
            .child(
                button()
                    .test_id("patch-show")
                    .on_press(move || {
                        if let Some(mut d) = doc_sig.try_get() {
                            d.apply_patch(
                                "hide_me",
                                UiNodePatch {
                                    hidden: Some(mioclip_exec::ui::NodeVisibility::Visible),
                                    ..Default::default()
                                },
                            );
                            let _ = doc_sig.try_set(d);
                        }
                    })
                    .child(text("Show")),
            )
            .child(
                button()
                    .test_id("patch-select-opts")
                    .on_press(move || {
                        if let Some(mut d) = doc_sig.try_get() {
                            d.apply_patch(
                                "lang_sel",
                                UiNodePatch {
                                    options: Some(vec![
                                        mioclip_exec::ui::UiSelectOption {
                                            label: "English".into(),
                                            value: "en".into(),
                                            ..Default::default()
                                        },
                                        mioclip_exec::ui::UiSelectOption {
                                            label: "日本語".into(),
                                            value: "ja".into(),
                                            ..Default::default()
                                        },
                                    ]),
                                    value: Some("ja".into()),
                                    ..Default::default()
                                },
                            );
                            let _ = doc_sig.try_set(d);
                        }
                    })
                    .child(text("PatchSel")),
            )
            .into_element()
    });

    let cfg = EngineConfig {
        viewport: Size::new(Points(560.0), Points(640.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    let mut app = Headless::start(cfg).expect("start v1 primitives test");
    app.wait_for("词典专属内容")?;
    assert!(!app.screen().shows("AI 专属内容"));
    app.wait_for("概要内容")?;
    app.wait_for("历史记录一")?;
    app.wait_for("副标题说明")?;
    app.wait_for("12:00")?;
    app.wait_for("可隐藏提示")?;
    app.wait_for("English")?;

    // Switch segmented tab locally & verify lazy mount/unmount + on.change payload.
    app.press("id:card-tab-mode-ai")?;
    app.wait_for("AI 专属内容")?;
    app.wait_for_gone("text:/词典专属内容/", Duration::from_secs(1))?;
    assert!(
        last_events
            .lock()
            .unwrap()
            .iter()
            .any(|(comp, id, val)| comp == "tabs" && id == "mode" && val.as_deref() == Some("ai"))
    );

    // Programmatic patchUI switches tab back.
    app.press("id:patch-tab-dict")?;
    app.wait_for("词典专属内容")?;

    // ListItem press & patch.
    app.press("id:card-list-item-item_1")?;
    assert!(
        last_events
            .lock()
            .unwrap()
            .iter()
            .any(|(comp, id, _)| comp == "listItem" && id == "item_1")
    );
    app.press("id:patch-item")?;
    app.wait_for("已选中")?;

    // Global hidden patch hide & restore.
    app.press("id:patch-hide")?;
    app.wait_for_gone("text:/可隐藏提示/", Duration::from_secs(1))?;
    app.press("id:patch-show")?;
    app.wait_for("可隐藏提示")?;

    // Select dynamic options + value patch.
    app.press("id:patch-select-opts")?;
    app.wait_for("日本語")?;

    Ok(())
}

#[test]
fn ui_engine_keyed_preservation_and_tristate_visibility() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{
        BatchMode, ExecutionId, NodePropsPatch, NodeVisibility, UiDoc, UiEnvelope, UiOp, UiUpdate,
        ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let doc: UiDoc = serde_json::from_value(serde_json::json!({
        "blocks": [
            {
                "type": "col",
                "id": "list",
                "gap": "xs",
                "children": [
                    { "type": "text", "id": "sib_top", "text": "Top" },
                    { "type": "input", "id": "ed", "value": "init" },
                    {
                        "type": "row",
                        "id": "vis_row",
                        "gap": "xs",
                        "children": [
                            { "type": "text", "id": "vis_target", "text": "Hint" },
                            { "type": "text", "id": "vis_anchor", "text": "Anchor" }
                        ]
                    }
                ]
            }
        ]
    }))
    .unwrap();

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(10), doc.clone());
        let seq = stored(1_u64);
        let send = {
            let s = sess.clone();
            move |upd: UiUpdate| {
                let n = seq
                    .try_with(|v| {
                        let cur = *v;
                        *v += 1;
                        cur
                    })
                    .unwrap_or(1);
                s.apply_envelope(UiEnvelope {
                    window_id: WindowId(10),
                    view_id: ViewId(1),
                    generation: 1,
                    execution_id: ExecutionId(1),
                    sequence: n,
                    update: upd,
                    single_entry_ignore_missing: false,
                });
            }
        };
        let s_prepend = send.clone();
        let s_append = send.clone();
        let s_keep = send.clone();
        let s_col = send.clone();
        let s_vis = send.clone();

        view()
            .p(px(16.0))
            .w(px(520.0))
            .h(px(480.0))
            .gap(px(8.0))
            .child(render_ui_session(
                sess,
                "src".into(),
                false,
                None,
                UiCallbacks::default(),
            ))
            .child(
                view()
                    .flex_row()
                    .gap(px(6.0))
                    .child(
                        button()
                            .test_id("btn-prepend")
                            .on_press(move || {
                                s_prepend(UiUpdate::single_op(UiOp::PrependChildren {
                                    id: "list".into(),
                                    children: vec![
                                        serde_json::from_value(serde_json::json!({
                                            "type": "text", "id": "pre_1", "text": "Prepended"
                                        }))
                                        .unwrap(),
                                    ],
                                }));
                            })
                            .child(text("Pre")),
                    )
                    .child(
                        button()
                            .test_id("btn-append")
                            .on_press(move || {
                                s_append(UiUpdate::batch(
                                    vec![UiOp::AppendChildren {
                                        id: "list".into(),
                                        children: vec![
                                            serde_json::from_value(serde_json::json!({
                                                "type": "text", "id": "app_1", "text": "Appended"
                                            }))
                                            .unwrap(),
                                        ],
                                    }],
                                    BatchMode::Atomic,
                                ));
                            })
                            .child(text("App")),
                    )
                    .child(
                        button()
                            .test_id("btn-keep")
                            .on_press(move || {
                                s_keep(UiUpdate::single_op(UiOp::PatchNode {
                                    id: "vis_target".into(),
                                    patch: Box::new(NodePropsPatch {
                                        hidden: Some(NodeVisibility::KeepSpace),
                                        ..Default::default()
                                    }),
                                }));
                            })
                            .child(text("Keep")),
                    )
                    .child(
                        button()
                            .test_id("btn-col")
                            .on_press(move || {
                                s_col(UiUpdate::single_op(UiOp::PatchNode {
                                    id: "vis_target".into(),
                                    patch: Box::new(NodePropsPatch {
                                        hidden: Some(NodeVisibility::Collapse),
                                        ..Default::default()
                                    }),
                                }));
                            })
                            .child(text("Col")),
                    )
                    .child(
                        button()
                            .test_id("btn-vis")
                            .on_press(move || {
                                s_vis(UiUpdate::single_op(UiOp::PatchNode {
                                    id: "vis_target".into(),
                                    patch: Box::new(NodePropsPatch {
                                        hidden: Some(NodeVisibility::Visible),
                                        ..Default::default()
                                    }),
                                }));
                            })
                            .child(text("Vis")),
                    ),
            )
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(520.0), Points(480.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start keyed preservation test");

    app.wait_for("id:card-input-ed")?;
    app.type_text("id:card-input-ed", "world")?;
    let before_id = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("card-input-ed"))
        .map(|n| n.id);
    let anchor_x_vis = app
        .screen()
        .layout("id:card-node-vis_anchor")?
        .unwrap()
        .bounds
        .origin
        .x
        .0;

    app.press("id:btn-prepend")?;
    app.wait_for("Prepended")?;
    app.press("id:btn-append")?;
    app.wait_for("Appended")?;
    let after_id = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("card-input-ed"))
        .map(|n| n.id);
    assert_eq!(
        before_id, after_id,
        "keyed each() must preserve mounted Input instance"
    );
    assert_eq!(
        app.screen().input_field_text("id:card-input-ed")?,
        Some("initworld")
    );

    // KeepSpace preserves anchor X; Collapse shifts anchor X left; Visible restores anchor X.
    app.press("id:btn-keep")?;
    app.wait(Duration::from_millis(25))?;
    let anchor_x_keep = app
        .screen()
        .layout("id:card-node-vis_anchor")?
        .unwrap()
        .bounds
        .origin
        .x
        .0;
    assert!((anchor_x_keep - anchor_x_vis).abs() < 1.0);

    app.press("id:btn-col")?;
    app.wait(Duration::from_millis(25))?;
    let anchor_x_col = app
        .screen()
        .layout("id:card-node-vis_anchor")?
        .unwrap()
        .bounds
        .origin
        .x
        .0;
    assert!(anchor_x_col < anchor_x_vis - 4.0);

    app.press("id:btn-vis")?;
    app.wait(Duration::from_millis(25))?;
    let anchor_x_back = app
        .screen()
        .layout("id:card-node-vis_anchor")?
        .unwrap()
        .bounds
        .origin
        .x
        .0;
    assert!((anchor_x_back - anchor_x_vis).abs() < 1.0);
    Ok(())
}

#[test]
fn ui_engine_progress_toast_confirm_and_view_stack() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_session};
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle};
    use mioclip_exec::ui::{
        ExecutionId, PatchField, UiDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let fired = Arc::new(Mutex::new(Vec::<String>::new()));
    let closed_count = Arc::new(Mutex::new(0usize));
    let f_ui = Arc::clone(&fired);
    let c_ui = Arc::clone(&closed_count);

    let doc: UiDoc = serde_json::from_value(serde_json::json!({
        "title": "Root",
        "blocks": [
            { "type": "input", "id": "parent_note", "value": "keep-me" },
            { "type": "progress", "id": "prog", "value": 0.4, "label": "40%" },
            {
                "type": "button",
                "id": "del_btn",
                "label": "Delete",
                "on": {
                    "press": {
                        "confirm": {
                            "title": "确认删除",
                            "message": "真的移除吗？",
                            "destructive": true
                        },
                        "action": "delete_now"
                    }
                }
            }
        ]
    }))
    .unwrap();

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(20), doc.clone());
        let state = ResultBubbleState {
            x: 60.0,
            y: 60.0,
            rev: 1,
            place: BarPlace::Below,
            text: "Root".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 20,
            window: doc.window.clone(),
            ui_doc: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1280.0, 720.0]),
        };
        let f_cb = Arc::clone(&f_ui);
        let c_cb = Arc::clone(&c_ui);
        let cbs = UiCallbacks {
            on_event: Rc::new(move |ev| {
                if let Some(a) = ev.action {
                    f_cb.lock().unwrap().push(a);
                }
            }),
            on_close: Rc::new(move || *c_cb.lock().unwrap() += 1),
            ..Default::default()
        };
        let s_toast = sess.clone();
        let s_push = sess.clone();
        let s_clear = sess.clone();
        view()
            .p(px(16.0))
            .w(px(520.0))
            .h(px(480.0))
            .gap(px(8.0))
            .child(result_bubble_with_session(
                state,
                Some(sess),
                Some(cbs),
                |_| {},
                |_| {},
                |_| {},
                || {},
                None,
            ))
            .child(
                view()
                    .flex_row()
                    .gap(px(6.0))
                    .child(
                        button()
                            .test_id("btn-toast")
                            .on_press(move || {
                                s_toast.apply_envelope(UiEnvelope {
                                    window_id: WindowId(20),
                                    view_id: ViewId(1),
                                    generation: 1,
                                    execution_id: ExecutionId(2),
                                    sequence: 1,
                                    update: UiUpdate::single_op(UiOp::Toast {
                                        message: "Saved OK".into(),
                                        tone: Some("success".into()),
                                        duration_ms: Some(3000),
                                    }),
                                    single_entry_ignore_missing: false,
                                });
                            })
                            .child(text("Toast")),
                    )
                    .child(
                        button()
                            .test_id("btn-push")
                            .on_press(move || {
                                let sub: UiDoc = serde_json::from_value(serde_json::json!({
                                    "title": "Subpage",
                                    "blocks": [{ "type": "text", "text": "Detail View" }]
                                }))
                                .unwrap();
                                s_push.apply_envelope(UiEnvelope {
                                    window_id: WindowId(20),
                                    view_id: ViewId(1),
                                    generation: 1,
                                    execution_id: ExecutionId(3),
                                    sequence: 1,
                                    update: UiUpdate::single_op(UiOp::PushView {
                                        doc: Box::new(sub),
                                    }),
                                    single_entry_ignore_missing: false,
                                });
                            })
                            .child(text("Push")),
                    )
                    .child(
                        button()
                            .test_id("btn-clear-prog")
                            .on_press(move || {
                                s_clear.apply_envelope(UiEnvelope {
                                    window_id: WindowId(20),
                                    view_id: ViewId(1),
                                    generation: 1,
                                    execution_id: ExecutionId(1),
                                    sequence: 1,
                                    update: UiUpdate::single_op(UiOp::PatchNode {
                                        id: "prog".into(),
                                        patch: Box::new(mioclip_exec::ui::NodePropsPatch {
                                            value: PatchField::Clear,
                                            label: PatchField::Set("Indeterminate".into()),
                                            ..Default::default()
                                        }),
                                    }),
                                    single_entry_ignore_missing: false,
                                });
                            })
                            .child(text("Clear")),
                    ),
            )
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(520.0), Points(480.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start ux overlays test");

    app.wait_for("id:card-progress-prog")?;
    app.wait_for("40%")?;
    app.press("id:btn-clear-prog")?;
    app.wait_for("Indeterminate")?;

    // Confirm modal: Cancel skips callback; Accept invokes callback.
    app.press("id:card-btn-del_btn")?;
    app.wait_for("id:card-confirm-modal")?;
    app.press("id:card-confirm-cancel")?;
    app.wait_for_gone("id:card-confirm-modal", Duration::from_secs(1))?;
    assert!(fired.lock().unwrap().is_empty());

    app.press("id:card-btn-del_btn")?;
    app.wait_for("id:card-confirm-modal")?;
    app.press("id:card-confirm-accept")?;
    app.wait_for_gone("id:card-confirm-modal", Duration::from_secs(1))?;
    assert_eq!(*fired.lock().unwrap(), vec!["delete_now"]);

    // Toast overlay.
    app.press("id:btn-toast")?;
    app.wait_for("Saved OK")?;

    // ViewStack push shows back button & preserves parent input state; back button pops.
    app.press("id:btn-push")?;
    app.wait_for("Detail View")?;
    app.wait_for("id:result-back-btn")?;
    app.press("id:result-back-btn")?;
    app.wait_for("id:card-input-parent_note")?;
    assert_eq!(
        app.screen().input_field_text("id:card-input-parent_note")?,
        Some("keep-me")
    );
    assert_eq!(*closed_count.lock().unwrap(), 0);
    Ok(())
}

#[test]
fn ui_engine_filter_by_200_items_and_keyboard_nav_zero_js() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{UiDoc, WindowId};
    use nsh_core::prelude::*;

    let mut items = Vec::with_capacity(200);
    for i in 0..200 {
        items.push(serde_json::json!({
            "type": "listItem",
            "id": format!("item_{i}"),
            "title": if i == 42 { "Rust Ownership".into() } else { format!("Word #{i}") },
            "subtitle": if i == 42 { "Borrow checker" } else { "definition" },
            "selected": i == 0,
            "disabled": i == 1,
            "action": "open_word",
            "payload": i
        }));
    }
    let doc: UiDoc = serde_json::from_value(serde_json::json!({
        "header": { "type": "input", "id": "search", "placeholder": "Filter..." },
        "blocks": [
            {
                "type": "scroll",
                "id": "list",
                "maxHeight": 260,
                "filterBy": "search",
                "keyboardNav": true,
                "children": items
            }
        ]
    }))
    .unwrap();

    let events = Arc::new(Mutex::new(Vec::<(String, Option<i64>)>::new()));
    let ev_ui = Arc::clone(&events);
    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(30), doc.clone());
        let ev_cb = Arc::clone(&ev_ui);
        let cbs = UiCallbacks {
            on_event: Rc::new(move |ev| {
                ev_cb
                    .lock()
                    .unwrap()
                    .push((ev.id, ev.payload.and_then(|v| v.as_i64())));
            }),
            ..Default::default()
        };
        view()
            .p(px(16.0))
            .w(px(460.0))
            .h(px(420.0))
            .child(render_ui_session(
                sess,
                String::new(),
                false,
                Some(380.0),
                cbs,
            ))
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(460.0), Points(420.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start filterBy 200 items test");

    app.wait_for("id:card-input-search")?;
    // Typing triggers ZERO JS callbacks (on_event stays empty!).
    app.type_text("id:card-input-search", "rust borrow")?;
    app.wait_for("Rust Ownership")?;
    app.wait_for_gone("text:/Word #0/", Duration::from_secs(1))?;
    assert!(
        events.lock().unwrap().is_empty(),
        "filterBy must invoke 0 JS callbacks"
    );
    Ok(())
}

#[test]
fn ui_engine_reactive_style_and_image_src_patch() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{
        ExecutionId, NodePropsPatch, PatchField, StyleRef, UiDoc, UiEnvelope, UiOp, UiUpdate,
        ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let doc: UiDoc = serde_json::from_value(serde_json::json!({
        "blocks": [
            {
                "type": "text",
                "id": "styled_box",
                "text": "Styled",
                "style": { "width": 120 }
            },
            {
                "type": "image",
                "id": "dyn_img",
                "src": "<svg xmlns='http://www.w3.org/2000/svg' width='32' height='32'><rect width='32' height='32' fill='#FF0000'/></svg>",
                "width": 32,
                "height": 32
            }
        ]
    }))
    .unwrap();

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(40), doc.clone());
        let seq = stored(1_u64);
        let send = {
            let s = sess.clone();
            move |upd: UiUpdate| {
                let n = seq
                    .try_with(|v| {
                        let cur = *v;
                        *v += 1;
                        cur
                    })
                    .unwrap_or(1);
                s.apply_envelope(UiEnvelope {
                    window_id: WindowId(40),
                    view_id: ViewId(1),
                    generation: 1,
                    execution_id: ExecutionId(1),
                    sequence: n,
                    update: upd,
                    single_entry_ignore_missing: false,
                });
            }
        };
        let s_grow = send.clone();
        let s_clear = send.clone();
        let s_img = send.clone();

        view()
            .p(px(16.0))
            .w(px(480.0))
            .h(px(320.0))
            .gap(px(8.0))
            .child(render_ui_session(
                sess,
                String::new(),
                false,
                None,
                UiCallbacks::default(),
            ))
            .child(
                view()
                    .flex_row()
                    .gap(px(6.0))
                    .child(
                        button()
                            .test_id("btn-style-grow")
                            .on_press(move || {
                                s_grow(UiUpdate::single_op(UiOp::PatchNode {
                                    id: "styled_box".into(),
                                    patch: Box::new(NodePropsPatch {
                                        style: PatchField::Set(StyleRef::Inline(Box::new(
                                            serde_json::from_value(serde_json::json!({
                                                "width": 240,
                                                "bg": "#007AFF"
                                            }))
                                            .unwrap(),
                                        ))),
                                        tone: PatchField::Set("danger".into()),
                                        ..Default::default()
                                    }),
                                }));
                            })
                            .child(text("Grow")),
                    )
                    .child(
                        button()
                            .test_id("btn-style-clear")
                            .on_press(move || {
                                s_clear(UiUpdate::single_op(UiOp::PatchNode {
                                    id: "styled_box".into(),
                                    patch: Box::new(NodePropsPatch {
                                        style: PatchField::Clear,
                                        ..Default::default()
                                    }),
                                }));
                            })
                            .child(text("ClearStyle")),
                    )
                    .child(
                        button()
                            .test_id("btn-img-swap")
                            .on_press(move || {
                                s_img(UiUpdate::single_op(UiOp::PatchNode {
                                    id: "dyn_img".into(),
                                    patch: Box::new(NodePropsPatch {
                                        src: Some("<svg xmlns='http://www.w3.org/2000/svg' width='32' height='32'><circle cx='16' cy='16' r='14' fill='#34C759'/></svg>".into()),
                                        ..Default::default()
                                    }),
                                }));
                            })
                            .child(text("SwapImg")),
                    ),
            )
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(480.0), Points(320.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start reactive style/image test");

    app.wait_for("id:card-node-styled_box")?;
    let init_id = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("card-node-styled_box"))
        .map(|n| n.id);
    let init_w = app
        .screen()
        .layout("id:card-node-styled_box")?
        .unwrap()
        .bounds
        .size
        .width
        .0;
    assert!(
        (init_w - 120.0).abs() < 2.0,
        "expected initial width ~120, got {init_w}"
    );

    // Patch style width 120 -> 240 without remounting.
    app.press("id:btn-style-grow")?;
    app.wait(Duration::from_millis(30))?;
    let grown_id = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("card-node-styled_box"))
        .map(|n| n.id);
    let grown_w = app
        .screen()
        .layout("id:card-node-styled_box")?
        .unwrap()
        .bounds
        .size
        .width
        .0;
    assert_eq!(init_id, grown_id, "style patch must not remount node");
    assert!(
        (grown_w - 240.0).abs() < 2.0,
        "expected patched width ~240, got {grown_w}"
    );

    // Clear style via null (PatchField::Clear) -> reverts to full width (> 240).
    app.press("id:btn-style-clear")?;
    app.wait(Duration::from_millis(30))?;
    let cleared_w = app
        .screen()
        .layout("id:card-node-styled_box")?
        .unwrap()
        .bounds
        .size
        .width
        .0;
    assert!(
        cleared_w > 300.0,
        "expected cleared style to revert to full width, got {cleared_w}"
    );

    // Swap image src reactively without remounting outer node wrapper.
    let img_id_before = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("card-node-dyn_img"))
        .map(|n| n.id);
    app.press("id:btn-img-swap")?;
    app.wait(Duration::from_millis(30))?;
    let img_id_after = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("card-node-dyn_img"))
        .map(|n| n.id);
    assert_eq!(
        img_id_before, img_id_after,
        "image src patch must keep outer node mounted"
    );
    Ok(())
}

#[test]
fn card_diff_node_switches_modes_and_streams_updates() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_session};
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle};
    use mioclip_exec::ui::{
        ExecutionId, NodePropsPatch, UiDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let doc = serde_json::from_value::<UiDoc>(serde_json::json!({
        "title": "差异对比",
        "width": 560,
        "maxHeight": 480,
        "blocks": [
            {
                "type": "diff",
                "id": "d1",
                "original": "我昨天去吃了一顿好吃的晚饭。",
                "modified": "我昨天吃了一顿美味的晚饭。",
                "mode": "inline",
                "showModeSwitch": true,
                "style": { "flex": 1 }
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .unwrap();

    let doc2 = serde_json::from_value::<UiDoc>(serde_json::json!({
        "title": "差异对比 2",
        "width": 560,
        "maxHeight": 480,
        "blocks": [
            {
                "type": "diff",
                "id": "d2",
                "original": "hello old",
                "modified": "hello new",
                "showModeSwitch": true,
                "style": { "flex": 1 }
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .unwrap();

    let fid = register_test_fixture(move || {
        let show_second = signal(false);
        let sess = UiSessionHandle::new(WindowId(991), doc.clone());
        let sess_patch = sess.clone();
        let state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "modified".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 991,
            window: doc.window.clone(),
            ui_doc: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let doc2_for_dyn = doc2.clone();
        view()
            .p(px(16.0))
            .w(px(640.0))
            .h(px(560.0))
            .gap(px(8.0))
            .child(
                view()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        button()
                            .test_id("btn-stream-diff")
                            .child(text("stream"))
                            .on_press(move || {
                                sess_patch.apply_envelope(UiEnvelope {
                                    window_id: WindowId(991),
                                    view_id: ViewId(1),
                                    generation: 1,
                                    execution_id: ExecutionId(1),
                                    sequence: 1,
                                    update: UiUpdate::single_op(UiOp::PatchNode {
                                        id: "d1".into(),
                                        patch: Box::new(NodePropsPatch {
                                            modified: Some("我昨天吃了一顿超级美味的晚饭。".into()),
                                            ..Default::default()
                                        }),
                                    }),
                                    single_entry_ignore_missing: false,
                                });
                            }),
                    )
                    .child(
                        button()
                            .test_id("btn-open-second-diff")
                            .child(text("second"))
                            .on_press(move || {
                                let _ = show_second.try_set(true);
                            }),
                    ),
            )
            .child(dynamic(move || {
                if show_second.get() {
                    let sess2 = UiSessionHandle::new(WindowId(992), doc2_for_dyn.clone());
                    let state2 = ResultBubbleState {
                        x: 80.0,
                        y: 80.0,
                        rev: 1,
                        place: BarPlace::Below,
                        text: "hello new".into(),
                        ok: true,
                        pastable: false,
                        large: false,
                        preview: true,
                        image_svg: None,
                        image_data_uri: None,
                        image_file_path: None,
                        image_size: None,
                        bubble_id: 992,
                        window: doc2_for_dyn.window.clone(),
                        ui_doc: Some(doc2_for_dyn.clone()),
                        work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
                    };
                    result_bubble_with_session(
                        state2,
                        Some(sess2),
                        Some(UiCallbacks::default()),
                        |_| {},
                        |_| {},
                        |_| {},
                        || {},
                        None,
                    )
                    .into_element()
                } else {
                    result_bubble_with_session(
                        state.clone(),
                        Some(sess.clone()),
                        Some(UiCallbacks::default()),
                        |_| {},
                        |_| {},
                        |_| {},
                        || {},
                        None,
                    )
                    .into_element()
                }
            }))
            .into_element()
    });

    let cfg = EngineConfig {
        viewport: Size::new(Points(640.0), Points(560.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    let mut app = Headless::start(cfg).expect("start diff node ui test");
    app.wait_for("id:card-diff-d1")?;
    app.wait_for("id:card-diff-d1-mode-inline")?;
    app.wait_for("id:card-diff-d1-mode-split")?;
    app.wait_for("id:card-diff-d1-mode-result")?;

    // Switch to Split view and verify both Original & Modified column headers appear.
    app.press("id:card-diff-d1-mode-split")?;
    app.wait_for("id:card-diff-d1-split-orig")?;
    app.wait_for("id:card-diff-d1-split-mod")?;

    // Switch to Result view and verify live patchNode updates cleanly.
    app.press("id:card-diff-d1-mode-result")?;
    app.wait_for("我昨天吃了一顿美味的晚饭。")?;
    app.press("id:btn-stream-diff")?;
    app.wait_for("我昨天吃了一顿超级美味的晚饭。")?;

    // Opening a new Diff node without explicit mode should inherit Split (not Result).
    app.press("id:btn-open-second-diff")?;
    app.wait_for("id:card-diff-d2")?;
    app.wait_for("id:card-diff-d2-split-orig")?;
    app.wait_for("id:card-diff-d2-split-mod")?;

    // Reset remembered mode to Inline so other tests in the process start cleanly.
    app.press("id:card-diff-d2-mode-inline")?;
    Ok(())
}
