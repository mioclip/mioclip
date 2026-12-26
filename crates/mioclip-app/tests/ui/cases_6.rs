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
fn ui_engine_reorderable_list_drag_and_event() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{CardCallbacks, CardSessionHandle, render_card_session};
    use mioclip_exec::ui::{ResultCardDoc, WindowId};
    use nsh_core::prelude::*;

    let doc: ResultCardDoc = serde_json::from_value(serde_json::json!({
        "title": "Reorder Test",
        "blocks": [
            {
                "type": "col",
                "id": "eng_list",
                "gap": "xs",
                "reorderable": true,
                "on": { "reorder": { "action": "on_reorder" } },
                "children": [
                    { "type": "row", "id": "alpha", "children": [{ "type": "text", "text": "Alpha" }] },
                    { "type": "row", "id": "beta", "children": [{ "type": "text", "text": "Beta" }] },
                    { "type": "row", "id": "gamma", "children": [{ "type": "text", "text": "Gamma" }] }
                ]
            }
        ]
    }))
    .unwrap();

    let events = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    let ev_ui = Arc::clone(&events);

    let fid = register_test_fixture(move || {
        let sess = CardSessionHandle::new(WindowId(77), doc.clone());
        let ev_cb = Arc::clone(&ev_ui);
        let cbs = CardCallbacks {
            on_event: Rc::new(move |ev| {
                if ev.event == "reorder" {
                    ev_cb.lock().unwrap().push(serde_json::json!({
                        "component": ev.component,
                        "id": ev.id,
                        "action": ev.action,
                        "value": ev.value,
                    }));
                }
            }),
            ..Default::default()
        };
        view()
            .p(px(16.0))
            .w(px(480.0))
            .h(px(400.0))
            .child(render_card_session(
                sess,
                String::new(),
                false,
                Some(400.0),
                cbs,
            ))
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(480.0), Points(400.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start headless reorder test");
    app.wait_for("id:card-reorder-item-alpha")?;
    let screen = app.screen();
    let alpha_b = screen
        .layout("id:card-reorder-item-alpha")?
        .ok_or("missing alpha")?
        .bounds;
    let beta_b = screen
        .layout("id:card-reorder-item-beta")?
        .ok_or("missing beta")?
        .bounds;
    let gamma_b = screen
        .layout("id:card-reorder-item-gamma")?
        .ok_or("missing gamma")?
        .bounds;
    assert!(
        alpha_b.origin.y < beta_b.origin.y && beta_b.origin.y < gamma_b.origin.y,
        "expected initial order alpha < beta < gamma"
    );

    // Drag alpha down past gamma to reorder [alpha, beta, gamma] -> [beta, gamma, alpha].
    let dy = (gamma_b.origin.y.0 + gamma_b.size.height.0 + 12.0)
        - (alpha_b.origin.y.0 + alpha_b.size.height.0 * 0.5);
    app.drag(
        "id:card-reorder-item-alpha",
        nsh_engine::geometry::point(
            nsh_engine::geometry::Points(0.0),
            nsh_engine::geometry::Points(dy),
        ),
        nsh_testing::DragOptions::default(),
    )?;
    app.wait(Duration::from_millis(50))?;

    let screen_after = app.screen();
    let alpha_y = screen_after
        .layout("id:card-reorder-item-alpha")?
        .ok_or("missing alpha after")?
        .bounds
        .origin
        .y;
    let beta_y = screen_after
        .layout("id:card-reorder-item-beta")?
        .ok_or("missing beta after")?
        .bounds
        .origin
        .y;
    let gamma_y = screen_after
        .layout("id:card-reorder-item-gamma")?
        .ok_or("missing gamma after")?
        .bounds
        .origin
        .y;
    assert!(
        beta_y < gamma_y && gamma_y < alpha_y,
        "expected reordered beta < gamma < alpha, got beta={beta_y:?} gamma={gamma_y:?} alpha={alpha_y:?}"
    );

    let got = events.lock().unwrap().clone();
    assert_eq!(got.len(), 1, "expected 1 reorder event, got {got:?}");
    assert_eq!(got[0]["component"], "col");
    assert_eq!(got[0]["id"], "eng_list");
    assert_eq!(got[0]["action"], "on_reorder");
    assert_eq!(got[0]["value"]["itemId"], "alpha");
    assert_eq!(got[0]["value"]["fromIndex"], 0);
    assert_eq!(got[0]["value"]["toIndex"], 2);
    assert_eq!(
        got[0]["value"]["order"],
        serde_json::json!(["beta", "gamma", "alpha"])
    );
    Ok(())
}

#[test]
fn detached_resizable_frameless_card_scrolls_blocks_with_pinned_header() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, pinned_card_session};
    use mioclip_app::ui::ui_engine::{CardCallbacks, CardSessionHandle};
    use mioclip_exec::ui::{ResultCardDoc, WindowId};
    use nsh_core::prelude::*;

    let blocks: Vec<serde_json::Value> = (0..10)
        .map(|i| {
            serde_json::json!({
                "type": "group",
                "id": format!("eng_{i}"),
                "title": format!("Engine {i}"),
                "children": [
                    { "type": "text", "text": format!("Line A for engine {i}") },
                    { "type": "text", "text": format!("Line B for engine {i}") }
                ]
            })
        })
        .collect();
    let doc: ResultCardDoc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
        "frameless": true,
        "width": 440,
        "maxHeight": 580,
        "window": {
            "movable": true,
            "resizable": true
        },
        "header": {
            "type": "text",
            "id": "pinned_hdr",
            "text": "Pinned Header Query"
        },
        "blocks": blocks
    }))
    .unwrap()
    .sanitize()
    .unwrap();

    let state = ResultBubbleState {
        x: 80.0,
        y: 80.0,
        rev: 1,
        place: BarPlace::Below,
        text: "query".into(),
        ok: true,
        pastable: false,
        large: false,
        preview: false,
        image_svg: None,
        image_data_uri: None,
        image_file_path: None,
        image_size: None,
        bubble_id: 1,
        window: doc.window.clone(),
        card: Some(doc.clone()),
        work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
    };

    let fid = register_test_fixture(move || {
        let sess = CardSessionHandle::new(WindowId(88), doc.clone());
        let feedback = signal(None::<SharedString>);
        let always_on_top = signal(false);
        view()
            .w(px(440.0))
            .h(px(420.0))
            .child(pinned_card_session(
                state.clone(),
                feedback,
                always_on_top,
                || {},
                sess,
                CardCallbacks::default(),
                |_| {},
                |_| {},
                || {},
            ))
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(440.0), Points(420.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start detached resizable card scroll test");
    app.wait_for("id:result-bubble")?;
    app.wait_for("id:card-blocks-scroll")?;
    app.wait_for("id:card-node-pinned_hdr")?;

    let screen = app.screen();
    let bubble = screen
        .layout("id:result-bubble")?
        .ok_or("missing result-bubble")?;
    let hdr_before = screen
        .layout("id:card-node-pinned_hdr")?
        .ok_or("missing pinned_hdr")?;
    let scroll_node = screen
        .layout("id:card-blocks-scroll")?
        .ok_or("missing card-blocks-scroll")?;

    let bubble_bottom = bubble.bounds.origin.y.0 + bubble.bounds.size.height.0;
    let hdr_bottom = hdr_before.bounds.origin.y.0 + hdr_before.bounds.size.height.0;
    let scroll_top = scroll_node.bounds.origin.y.0;
    let scroll_bottom = scroll_top + scroll_node.bounds.size.height.0;
    assert!(
        scroll_top >= hdr_bottom - 1.0,
        "scroll viewport should start below header: hdr={hdr_before:?} scroll={scroll_node:?}"
    );
    assert!(
        scroll_node.bounds.size.height.0 >= 120.0 && scroll_bottom <= bubble_bottom + 1.0,
        "scroll viewport should fit cleanly inside bubble: bubble={bubble:?} scroll={scroll_node:?}"
    );

    let last_before = screen.layout("text:Engine 9")?.ok_or("missing Engine 9")?;
    assert!(
        last_before.bounds.origin.y.0 > scroll_bottom,
        "Engine 9 should start below visible scroll viewport: last={last_before:?} scroll={scroll_node:?}"
    );

    app.scroll("id:card-blocks-scroll", nsh_core::geometry::Points(1200.0))?;
    app.wait(Duration::from_millis(50))?;

    let screen_after = app.screen();
    let hdr_after = screen_after
        .layout("id:card-node-pinned_hdr")?
        .ok_or("missing pinned_hdr after scroll")?;
    let last_after = screen_after
        .layout("text:Engine 9")?
        .ok_or("missing Engine 9 after scroll")?;
    assert!(
        (hdr_after.bounds.origin.y.0 - hdr_before.bounds.origin.y.0).abs() < 1.0,
        "header must remain pinned while scrolling"
    );
    assert!(
        last_after.bounds.origin.y.0 < scroll_bottom,
        "Engine 9 should be scrolled into view: last_after={last_after:?} scroll={scroll_node:?}"
    );
    Ok(())
}

#[test]
fn ui_engine_keyboard_nav_shortcuts_ime_and_escape_stack() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{CardCallbacks, CardSessionHandle, render_card_session};
    use mioclip_exec::ui::{
        ExecutionId, ResultCardDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let doc: ResultCardDoc = serde_json::from_value(serde_json::json!({
        "title": "Nav Root",
        "shortcuts": {
            "mod+enter": { "action": "quick_send" }
        },
        "header": {
            "type": "input",
            "id": "search",
            "placeholder": "Search...",
            "autoFocus": true
        },
        "blocks": [
            {
                "type": "scroll",
                "id": "list",
                "maxHeight": 220,
                "filterBy": "search",
                "keyboardNav": true,
                "children": [
                    { "type": "listItem", "id": "item_0", "title": "Alpha", "selected": true, "action": "pick", "payload": 0 },
                    { "type": "listItem", "id": "item_1", "title": "Beta (disabled)", "disabled": true, "action": "pick", "payload": 1 },
                    { "type": "listItem", "id": "item_2", "title": "Gamma", "action": "pick", "payload": 2 }
                ]
            },
            {
                "type": "button",
                "id": "confirm_btn",
                "label": "Ask",
                "on": {
                    "press": {
                        "confirm": { "title": "确认", "message": "执行？" },
                        "action": "confirmed_act"
                    }
                }
            }
        ]
    }))
    .unwrap();

    let events = Arc::new(Mutex::new(Vec::<(String, Option<i64>)>::new()));
    let closed_count = Arc::new(Mutex::new(0usize));
    let ev_ui = Arc::clone(&events);
    let cl_ui = Arc::clone(&closed_count);

    let fid = register_test_fixture(move || {
        let sess = CardSessionHandle::new(WindowId(50), doc.clone());
        let ev_cb = Arc::clone(&ev_ui);
        let cl_cb = Arc::clone(&cl_ui);
        let cbs = CardCallbacks {
            on_event: Rc::new(move |ev| {
                ev_cb.lock().unwrap().push((
                    ev.action.unwrap_or_default(),
                    ev.payload.and_then(|v| v.as_i64()),
                ));
            }),
            on_close: Rc::new(move || *cl_cb.lock().unwrap() += 1),
            ..Default::default()
        };
        let s_push = sess.clone();
        view()
            .p(px(16.0))
            .w(px(460.0))
            .h(px(420.0))
            .gap(px(8.0))
            .child(render_card_session(
                sess,
                String::new(),
                false,
                Some(340.0),
                cbs,
            ))
            .child(
                button()
                    .test_id("btn-push-sub")
                    .on_press(move || {
                        let sub: ResultCardDoc = serde_json::from_value(serde_json::json!({
                            "title": "Sub",
                            "blocks": [{ "type": "text", "text": "Sub Detail" }]
                        }))
                        .unwrap();
                        s_push.apply_envelope(UiEnvelope {
                            window_id: WindowId(50),
                            view_id: ViewId(1),
                            generation: 1,
                            execution_id: ExecutionId(1),
                            sequence: 1,
                            update: UiUpdate::single_op(UiOp::PushView { doc: Box::new(sub) }),
                            single_entry_ignore_missing: false,
                        });
                    })
                    .child(text("PushSub")),
            )
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(460.0), Points(420.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start keyboard/IME/shortcut test");

    app.wait_for("id:card-input-search")?;

    // 1. Active IME composition MUST suppress keyboardNav and shortcuts.
    app.compose("id:card-input-search", "zhong")?;
    app.press_key("down")?;
    app.press_key("mod+enter")?;
    assert!(
        events.lock().unwrap().is_empty(),
        "IME composition must block nav and shortcuts"
    );
    // Enter during composition commits the marked text to the input and ends
    // composition (matching OS IME behavior) without firing nav or submit.
    app.press_key("enter")?;
    app.wait(Duration::from_millis(20))?;
    assert!(
        events.lock().unwrap().is_empty(),
        "Enter during IME composition must only commit composition"
    );
    // Clear committed text so subsequent nav tests see all items.
    app.press_key("mod+a")?;
    app.press_key("backspace")?;
    app.wait(Duration::from_millis(20))?;

    // 2. ArrowDown highlights item_0, next ArrowDown skips disabled item_1 -> item_2; Enter activates item_2.
    app.press_key("down")?;
    app.press_key("down")?;
    app.press_key("enter")?;
    app.wait(Duration::from_millis(20))?;
    assert_eq!(*events.lock().unwrap(), vec![("pick".to_owned(), Some(2))]);

    // 3. Document shortcut mod+enter fires quick_send.
    app.press_key("mod+enter")?;
    app.wait(Duration::from_millis(20))?;
    assert_eq!(
        *events.lock().unwrap(),
        vec![
            ("pick".to_owned(), Some(2)),
            ("quick_send".to_owned(), None)
        ]
    );

    // 4. Confirm modal: Escape cancels without closing window; Enter confirms.
    app.press("id:card-btn-confirm_btn")?;
    app.wait_for("id:card-confirm-modal")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:card-confirm-modal", Duration::from_secs(1))?;
    assert_eq!(*closed_count.lock().unwrap(), 0);
    assert_eq!(events.lock().unwrap().len(), 2);

    app.press("id:card-btn-confirm_btn")?;
    app.wait_for("id:card-confirm-modal")?;
    app.press_key("enter")?;
    app.wait_for_gone("id:card-confirm-modal", Duration::from_secs(1))?;
    assert_eq!(
        events.lock().unwrap().last().map(|(a, _)| a.as_str()),
        Some("confirmed_act")
    );

    // 5. ViewStack Escape priority: Esc pops subview first, second Esc closes window.
    app.press("id:btn-push-sub")?;
    app.wait_for("Sub Detail")?;
    app.press_key("escape")?;
    app.wait_for_gone("text:/Sub Detail/", Duration::from_secs(1))?;
    assert_eq!(*closed_count.lock().unwrap(), 0);

    app.press_key("escape")?;
    app.wait(Duration::from_millis(20))?;
    assert_eq!(*closed_count.lock().unwrap(), 1);
    Ok(())
}

#[test]
fn extension_settings_modal_renders_custom_settings_ui() -> Result<(), String> {
    use mioclip_exec::ui::ResultCardDoc;

    let doc: ResultCardDoc = serde_json::from_value(serde_json::json!({
        "title": "自定义设置",
        "blocks": [
            {
                "type": "toggle",
                "id": "cfg_demo",
                "label": "启用微软翻译",
                "checked": true,
                "on": { "toggle": { "action": "toggle_ms" } }
            }
        ]
    }))
    .unwrap();

    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.extensions.push(ExtensionItem {
            version: Some("1.0.0".into()),
            online: false,
            id: "com.test.custom-settings".into(),
            name: "多引擎划词翻译".into(),
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            enabled: true,
            builtin: false,
            error: None,
            icon: Some("translate".into()),
            custom_icon: None,
            default_icon: Some("translate".into()),
            description: Some("自定义设置界面测试扩展".into()),
            fields: Vec::new(),
            has_settings_ui: true,
            app_filter: None,
        });
        st.settings_ui_doc = Some(doc);
    }

    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    app.wait_for("id:expand-com.test.custom-settings")?;
    app.press("id:expand-com.test.custom-settings")?;
    app.wait_for("id:ext-settings-modal")?;
    app.wait_for("id:ext-custom-settings-ui")?;
    app.wait_for("启用微软翻译")?;
    app.press("id:card-toggle-cfg_demo >> role:switch")?;
    app.wait_for("自定义设置已保存")?;
    assert_eq!(
        state.lock().unwrap().settings_ui_events,
        vec!["toggle_ms".to_owned()]
    );
    Ok(())
}

#[test]
fn settings_modal_more_menu_clears_extension_cache_data() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.extensions.push(ExtensionItem {
            version: Some("1.0.0".into()),
            online: false,
            id: "com.test.cached-ext".into(),
            name: "图片缓存扩展".into(),
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            enabled: true,
            builtin: false,
            error: None,
            icon: Some("image".into()),
            custom_icon: None,
            default_icon: Some("image".into()),
            description: Some("缓存清理测试扩展".into()),
            fields: Vec::new(),
            has_settings_ui: false,
            app_filter: None,
        });
        st.ext_data_bytes
            .insert("com.test.cached-ext".into(), 1_536_000);
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 1);
    app.wait_for("id:expand-com.test.cached-ext")?;
    app.press("id:expand-com.test.cached-ext")?;
    app.wait_for("id:modal-more-btn")?;
    app.press("id:modal-more-btn")?;
    app.wait_for("id:modal-clear-data")?;
    app.wait_for("1.5 MB")?;
    app.press("id:modal-clear-data")?;
    app.wait_for("text:/已清除缓存数据/")?;
    assert!(
        state
            .lock()
            .unwrap()
            .cloud_ops
            .contains(&"clear_extension_data:com.test.cached-ext".to_owned())
    );

    app.press("id:modal-more-btn")?;
    app.wait_for("id:modal-clear-data")?;
    assert!(
        app.screen().layout("1.5 MB")?.is_none(),
        "size badge should disappear after clearing cache"
    );
    Ok(())
}

#[test]
fn extension_settings_modal_compact_header_help_update_and_close() -> Result<(), String> {
    use mioclip_exec::ui::ResultCardDoc;

    let doc: ResultCardDoc = serde_json::from_value(serde_json::json!({
        "title": "自定义设置",
        "blocks": [
            { "type": "text", "text": "参数主体区域" }
        ]
    }))
    .unwrap();

    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.extensions.push(ExtensionItem {
            version: Some("1.0.0".into()),
            online: true,
            id: "com.test.custom-online".into(),
            name: "在线自定义扩展".into(),
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            enabled: true,
            builtin: false,
            error: None,
            icon: Some("translate".into()),
            custom_icon: None,
            default_icon: Some("translate".into()),
            description: Some("这是一段只出现在悬浮帮助提示中的扩展描述".into()),
            fields: Vec::new(),
            has_settings_ui: true,
            app_filter: None,
        });
        st.snapshot.extensions.push(ExtensionItem {
            version: Some("1.0.0".into()),
            online: false,
            id: "com.test.plain-info".into(),
            name: "纯说明扩展".into(),
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            enabled: true,
            builtin: false,
            error: None,
            icon: Some("info".into()),
            custom_icon: None,
            default_icon: Some("info".into()),
            description: Some("纯说明扩展的正文描述应直接显示".into()),
            fields: Vec::new(),
            has_settings_ui: false,
            app_filter: None,
        });
        st.settings_ui_doc = Some(doc);
    }

    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    // 1. Custom settingsUI online extension: help icon left of more, no inline desc,
    //    close button in top-right header, check-for-updates inside more menu.
    app.wait_for("id:expand-com.test.custom-online")?;
    app.press("id:expand-com.test.custom-online")?;
    app.wait_for("id:ext-settings-modal")?;
    app.wait_for("参数主体区域")?;

    let screen = app.screen();
    let help = screen
        .layout("id:modal-desc-help")?
        .ok_or("missing modal-desc-help")?;
    let more = screen
        .layout("id:modal-more-btn")?
        .ok_or("missing modal-more-btn")?;
    let close = screen
        .layout("id:settings-modal-close")?
        .ok_or("missing settings-modal-close")?;
    assert!(
        help.bounds.origin.x < more.bounds.origin.x,
        "help icon should sit to the left of more button"
    );
    assert!(
        (close.bounds.origin.y - more.bounds.origin.y).abs() < nsh_core::Points(8.0),
        "close button should align in header row with more button"
    );
    assert!(
        screen
            .layout("这是一段只出现在悬浮帮助提示中的扩展描述")?
            .is_none(),
        "description should not take body space for custom settingsUI extensions"
    );

    app.press("id:modal-more-btn")?;
    app.wait_for("id:modal-check-update")?;
    app.press_key("escape")?;
    app.wait_for_gone("id:modal-more-menu", Duration::from_secs(1))?;

    app.press("id:settings-modal-close")?;
    app.wait_for_gone("id:ext-settings-modal", Duration::from_secs(1))?;

    // 2. Simple no-option extension: no help icon, inline description stays visible.
    app.wait_for("id:expand-com.test.plain-info")?;
    app.press("id:expand-com.test.plain-info")?;
    app.wait_for("id:ext-settings-modal")?;
    app.wait_for("纯说明扩展的正文描述应直接显示")?;
    assert!(
        app.screen().layout("id:modal-desc-help")?.is_none(),
        "plain info-only extension should not render modal-desc-help"
    );
    Ok(())
}

#[test]
fn card_menu_renders_dropdown_dropup_and_dispatches_actions() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let doc: mioclip_exec::ui::ResultCardDoc = serde_json::from_value(serde_json::json!({
        "title": "菜单测试",
        "blocks": [
            {
                "type": "menu",
                "id": "more_actions",
                "label": "更多操作",
                "placement": "auto",
                "items": [
                    { "id": "export", "label": "导出数据", "icon": "download", "action": "menu_export" },
                    { "divider": true },
                    {
                        "id": "purge",
                        "label": "清空缓存",
                        "tone": "danger",
                        "action": "menu_purge",
                        "confirm": { "title": "确认清空？", "message": "将清除本地缓存", "confirmLabel": "清空", "cancelLabel": "取消" }
                    }
                ]
            },
            {
                "type": "menu",
                "id": "up_actions",
                "label": "上拉菜单",
                "placement": "top",
                "items": [
                    { "id": "ping", "label": "上拉动作", "action": "menu_ping" }
                ]
            }
        ]
    }))
    .expect("valid menu card doc");

    {
        let mut st = state.lock().unwrap();
        st.snapshot.extensions.push(ExtensionItem {
            version: Some("1.0.0".into()),
            online: false,
            id: "com.test.menu-ext".into(),
            name: "菜单组件测试".into(),
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            enabled: true,
            builtin: false,
            error: None,
            icon: Some("settings".into()),
            custom_icon: None,
            default_icon: Some("settings".into()),
            description: Some("测试 ui.menu 下拉/上拉菜单".into()),
            fields: Vec::new(),
            has_settings_ui: true,
            app_filter: None,
        });
        st.settings_ui_doc = Some(doc);
    }

    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    app.wait_for("id:expand-com.test.menu-ext")?;
    app.press("id:expand-com.test.menu-ext")?;
    app.wait_for("id:card-menu-more_actions")?;

    // Open menu and click a regular item.
    app.press("id:card-menu-more_actions")?;
    app.wait_for("id:card-menu-item-more_actions-export")?;
    app.press("id:card-menu-item-more_actions-export")?;
    app.wait_for_gone(
        "id:card-menu-item-more_actions-export",
        Duration::from_secs(1),
    )?;
    assert_eq!(
        state.lock().unwrap().settings_ui_events,
        vec!["menu_export".to_owned()]
    );

    // Re-open menu and click a danger item with confirm dialog.
    app.press("id:card-menu-more_actions")?;
    app.wait_for("id:card-menu-item-more_actions-purge")?;
    app.press("id:card-menu-item-more_actions-purge")?;
    app.wait_for("确认清空？")?;
    app.press("id:card-confirm-accept")?;
    app.wait_for_gone("确认清空？", Duration::from_secs(1))?;
    assert_eq!(
        state.lock().unwrap().settings_ui_events,
        vec!["menu_export".to_owned(), "menu_purge".to_owned()]
    );

    // Open top-placement menu and verify action dispatches cleanly.
    app.press("id:card-menu-up_actions")?;
    app.wait_for("id:card-menu-item-up_actions-ping")?;
    app.press("id:card-menu-item-up_actions-ping")?;
    app.wait_for_gone("id:card-menu-item-up_actions-ping", Duration::from_secs(1))?;
    assert_eq!(
        state.lock().unwrap().settings_ui_events,
        vec![
            "menu_export".to_owned(),
            "menu_purge".to_owned(),
            "menu_ping".to_owned(),
        ]
    );
    Ok(())
}

#[test]
fn card_set_values_clears_input_and_destructive_confirm_enter_does_not_delete() -> Result<(), String>
{
    let state = MockBackend::with_sample_data();
    let doc: mioclip_exec::ui::ResultCardDoc = serde_json::from_value(serde_json::json!({
        "title": "交互回归测试",
        "blocks": [
            { "type": "input", "id": "query", "value": "hello world" },
            {
                "type": "button",
                "id": "clear_btn",
                "label": "清空",
                "on": { "press": { "setValues": { "query": "" } } }
            },
            {
                "type": "button",
                "id": "danger_btn",
                "label": "危险删除",
                "variant": "destructive",
                "on": {
                    "press": {
                        "action": "do_danger",
                        "confirm": {
                            "title": "确定删除？",
                            "message": "不可撤销",
                            "destructive": true,
                            "confirmLabel": "删除",
                            "cancelLabel": "取消"
                        }
                    }
                }
            }
        ]
    }))
    .expect("valid regression doc");

    {
        let mut st = state.lock().unwrap();
        st.snapshot.extensions.push(ExtensionItem {
            version: Some("1.0.0".into()),
            online: false,
            id: "com.test.regress".into(),
            name: "回归测试扩展".into(),
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            enabled: true,
            builtin: false,
            error: None,
            icon: Some("settings".into()),
            custom_icon: None,
            default_icon: Some("settings".into()),
            description: Some("回归测试".into()),
            fields: Vec::new(),
            has_settings_ui: true,
            app_filter: None,
        });
        st.settings_ui_doc = Some(doc);
    }

    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    app.wait_for("id:expand-com.test.regress")?;
    app.press("id:expand-com.test.regress")?;
    app.wait_for("id:card-input-query")?;
    app.wait_for("hello world")?;

    // setValues must visually clear CardNode::Input.
    app.press("id:card-btn-clear_btn")?;
    app.wait_for_gone("hello world", Duration::from_secs(1))?;

    // Destructive confirm focuses Cancel by default; pressing Enter MUST cancel, not execute do_danger.
    app.press("id:card-btn-danger_btn")?;
    app.wait_for("确定删除？")?;
    app.press_key("enter")?;
    app.wait_for_gone("确定删除？", Duration::from_secs(1))?;
    assert!(
        !state
            .lock()
            .unwrap()
            .settings_ui_events
            .iter()
            .any(|e| e == "do_danger"),
        "Enter on destructive confirm modal must NOT trigger destructive action"
    );
    Ok(())
}

#[test]
fn card_reset_keeps_view_id_one_and_remounts_fresh_ui() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{CardCallbacks, CardSessionHandle, render_card_session};
    use mioclip_exec::ui::{
        ExecutionId, ResultCardDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let doc1: ResultCardDoc = serde_json::from_value(serde_json::json!({
        "blocks": [{ "type": "text", "id": "msg", "text": "FIRST_DOC" }]
    }))
    .unwrap();
    let doc2: ResultCardDoc = serde_json::from_value(serde_json::json!({
        "blocks": [{ "type": "text", "id": "msg", "text": "SECOND_DOC" }]
    }))
    .unwrap();

    let fid = register_test_fixture(move || {
        let sess = CardSessionHandle::new(WindowId(1), doc1.clone());
        let s_reset = sess.clone();
        let s_patch = sess.clone();
        let doc2_btn = doc2.clone();
        view()
            .p(px(16.0))
            .w(px(460.0))
            .h(px(320.0))
            .gap(px(8.0))
            .child(render_card_session(
                sess,
                String::new(),
                false,
                None,
                CardCallbacks::default(),
            ))
            .child(
                button()
                    .test_id("btn-reset-win")
                    .on_press(move || {
                        s_reset.reset_for_window(WindowId(2), doc2_btn.clone());
                        assert_eq!(s_reset.top_view_id(), ViewId(1));
                    })
                    .child(text("ResetWin")),
            )
            .child(
                button()
                    .test_id("btn-patch-v1")
                    .on_press(move || {
                        // Initial backend envelopes targeting ViewId(1) MUST succeed after reset_for_window.
                        s_patch.apply_envelope(UiEnvelope {
                            window_id: WindowId(2),
                            view_id: ViewId(1),
                            generation: 1,
                            execution_id: ExecutionId(99),
                            sequence: 1,
                            update: UiUpdate::single_op(UiOp::PatchNode {
                                id: "msg".into(),
                                patch: Box::new(
                                    serde_json::from_str(r#"{"text":"PATCHED_AFTER_RESET"}"#)
                                        .unwrap(),
                                ),
                            }),
                            single_entry_ignore_missing: false,
                        });
                    })
                    .child(text("PatchV1")),
            )
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(460.0), Points(320.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start reset_for_window test");

    app.wait_for("FIRST_DOC")?;
    app.press("id:btn-reset-win")?;
    app.wait_for("SECOND_DOC")?;
    app.press("id:btn-patch-v1")?;
    app.wait_for("PATCHED_AFTER_RESET")?;
    Ok(())
}
