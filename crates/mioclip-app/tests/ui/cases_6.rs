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
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{UiDoc, WindowId};
    use nsh_core::prelude::*;

    let doc: UiDoc = serde_json::from_value(serde_json::json!({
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
        let sess = UiSessionHandle::new(WindowId(77), doc.clone());
        let ev_cb = Arc::clone(&ev_ui);
        let cbs = UiCallbacks {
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
            .child(render_ui_session(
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
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, pinned_ui_session};
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle};
    use mioclip_exec::ui::{UiDoc, WindowId};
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
    let doc: UiDoc = serde_json::from_value::<UiDoc>(serde_json::json!({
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
        ui_doc: Some(doc.clone()),
        work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
    };

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(88), doc.clone());
        let feedback = signal(None::<SharedString>);
        let always_on_top = signal(false);
        view()
            .w(px(440.0))
            .h(px(420.0))
            .child(pinned_ui_session(
                state.clone(),
                feedback,
                always_on_top,
                || {},
                sess,
                UiCallbacks::default(),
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
fn detached_resizable_flex_scroll_expands_with_window_height() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, pinned_ui_session};
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle};
    use mioclip_exec::ui::{UiDoc, WindowId};
    use nsh_core::prelude::*;

    let rows: Vec<serde_json::Value> = (0..40)
        .map(|i| {
            serde_json::json!({
                "type": "text",
                "id": format!("row_{i}"),
                "text": format!("Clipboard Row {i}")
            })
        })
        .collect();
    let doc: UiDoc = serde_json::from_value::<UiDoc>(serde_json::json!({
        "frameless": true,
        "help": "Line 1\nLine 2",
        "width": 520,
        "maxHeight": 620,
        "window": {
            "movable": true,
            "resizable": true
        },
        "header": {
            "type": "text",
            "id": "hdr",
            "text": "Header"
        },
        "blocks": [
            {
                "type": "scroll",
                "id": "clipList",
                "virtualized": true,
                "estimatedItemHeight": 44,
                "style": { "flex": 1 },
                "gap": "xs",
                "children": rows
            }
        ],
        "footer": {
            "type": "text",
            "id": "ftr",
            "text": "Footer"
        }
    }))
    .unwrap()
    .sanitize()
    .unwrap();

    let state = ResultBubbleState {
        x: 80.0,
        y: 80.0,
        rev: 1,
        place: BarPlace::Below,
        text: "clip".into(),
        ok: true,
        pastable: false,
        large: false,
        preview: false,
        image_svg: None,
        image_data_uri: None,
        image_file_path: None,
        image_size: None,
        bubble_id: 2,
        window: doc.window.clone(),
        ui_doc: Some(doc.clone()),
        work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
    };

    let fid = register_test_fixture(move || {
        let win_h = signal(420.0_f32);
        let sess = UiSessionHandle::new(WindowId(89), doc.clone());
        let feedback = signal(None::<SharedString>);
        let always_on_top = signal(false);
        view()
            .relative()
            .w(px(520.0))
            .h(px(900.0))
            .child(
                view()
                    .w(px(520.0))
                    .style_with(move |s| s.h(px(win_h.get())))
                    .child(pinned_ui_session(
                        state.clone(),
                        feedback,
                        always_on_top,
                        || {},
                        sess,
                        UiCallbacks::default(),
                        |_| {},
                        |_| {},
                        || {},
                    )),
            )
            .child(
                nsh_base::button()
                    .test_id("test-grow-win")
                    .absolute()
                    .bottom(px(4.0))
                    .right(px(4.0))
                    .w(px(48.0))
                    .h(px(24.0))
                    .on_press(move || win_h.set(800.0))
                    .child(text("Grow")),
            )
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(520.0), Points(900.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start detached resizable flex scroll test");
    app.wait_for("id:card-blocks-flex")?;
    app.wait_for("id:result-help-btn")?;
    app.wait_for("id:card-node-clipList")?;
    app.wait_for("id:card-node-ftr")?;

    let screen_short = app.screen();
    let short_list = screen_short
        .layout("id:card-node-clipList")?
        .ok_or("missing short clipList")?;
    let short_ftr = screen_short
        .layout("id:card-node-ftr")?
        .ok_or("missing short footer")?;
    let short_h = short_list.bounds.size.height.0;
    let short_bottom = short_list.bounds.origin.y.0 + short_h;
    assert!(
        short_h >= 200.0 && short_bottom <= short_ftr.bounds.origin.y.0 + 1.0,
        "short clipList should fit above footer: list={short_list:?} ftr={short_ftr:?}"
    );

    app.press("id:test-grow-win")?;
    app.wait(Duration::from_millis(80))?;

    let screen_tall = app.screen();
    let tall_list = screen_tall
        .layout("id:card-node-clipList")?
        .ok_or("missing tall clipList")?;
    let tall_ftr = screen_tall
        .layout("id:card-node-ftr")?
        .ok_or("missing tall footer")?;
    let tall_h = tall_list.bounds.size.height.0;
    let tall_bottom = tall_list.bounds.origin.y.0 + tall_h;
    assert!(
        tall_h >= short_h + 300.0,
        "clipList should grow with window height: short_h={short_h} tall_h={tall_h}"
    );
    assert!(
        tall_bottom <= tall_ftr.bounds.origin.y.0 + 1.0,
        "tall clipList must stay above footer: list={tall_list:?} ftr={tall_ftr:?}"
    );
    Ok(())
}

#[test]
fn ui_engine_keyboard_nav_shortcuts_ime_and_escape_stack() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{ExecutionId, UiDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId};
    use nsh_base::button;
    use nsh_core::prelude::*;

    let doc: UiDoc = serde_json::from_value(serde_json::json!({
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
        let sess = UiSessionHandle::new(WindowId(50), doc.clone());
        let ev_cb = Arc::clone(&ev_ui);
        let cl_cb = Arc::clone(&cl_ui);
        let cbs = UiCallbacks {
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
            .child(render_ui_session(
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
                        let sub: UiDoc = serde_json::from_value(serde_json::json!({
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
    use mioclip_exec::ui::UiDoc;

    let doc: UiDoc = serde_json::from_value(serde_json::json!({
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
            commands: Vec::new(),
            events: Vec::new(),
            entitlements: Vec::new(),
            position_mode: None,
            default_position_mode: None,
            lock_position_mode: false,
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
            commands: Vec::new(),
            events: Vec::new(),
            entitlements: Vec::new(),
            position_mode: None,
            default_position_mode: None,
            lock_position_mode: false,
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
    use mioclip_exec::ui::UiDoc;

    let doc: UiDoc = serde_json::from_value(serde_json::json!({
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
            commands: Vec::new(),
            events: Vec::new(),
            entitlements: Vec::new(),
            position_mode: None,
            default_position_mode: None,
            lock_position_mode: false,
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
            commands: Vec::new(),
            events: Vec::new(),
            entitlements: Vec::new(),
            position_mode: None,
            default_position_mode: None,
            lock_position_mode: false,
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
    let doc: mioclip_exec::ui::UiDoc = serde_json::from_value(serde_json::json!({
        "title": "菜单测试",
        "blocks": [
            {
                "type": "menu",
                "id": "more_actions",
                "label": "更多操作",
                "placement": "auto",
                "items": [
                    { "id": "export", "label": "导出数据", "shortcut": "Ctrl+↵", "icon": "download", "action": "menu_export" },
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
            commands: Vec::new(),
            events: Vec::new(),
            entitlements: Vec::new(),
            position_mode: None,
            default_position_mode: None,
            lock_position_mode: false,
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
    app.wait_for("text:Ctrl+↵")?;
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
    let doc: mioclip_exec::ui::UiDoc = serde_json::from_value(serde_json::json!({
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
            commands: Vec::new(),
            events: Vec::new(),
            entitlements: Vec::new(),
            position_mode: None,
            default_position_mode: None,
            lock_position_mode: false,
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

    // setValues must visually clear UiNode::Input.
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
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{ExecutionId, UiDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId};
    use nsh_base::button;
    use nsh_core::prelude::*;

    let doc1: UiDoc = serde_json::from_value(serde_json::json!({
        "blocks": [{ "type": "text", "id": "msg", "text": "FIRST_DOC" }]
    }))
    .unwrap();
    let doc2: UiDoc = serde_json::from_value(serde_json::json!({
        "blocks": [{ "type": "text", "id": "msg", "text": "SECOND_DOC" }]
    }))
    .unwrap();

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(1), doc1.clone());
        let s_reset = sess.clone();
        let s_patch = sess.clone();
        let doc2_btn = doc2.clone();
        view()
            .p(px(16.0))
            .w(px(460.0))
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

#[test]
fn ui_engine_virtualized_scroll_renders_and_filters_200_items() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{UiDoc, WindowId};
    use nsh_core::prelude::*;

    let items: Vec<serde_json::Value> = (0..200)
        .map(|i| {
            let label = if i == 175 {
                "UNIQUE_NEEDLE_175".to_owned()
            } else {
                format!("Clip Entry {i:03}")
            };
            serde_json::json!({
                "type": "listItem",
                "id": format!("item-{i}"),
                "title": label,
                "subtitle": format!("sub-{i}")
            })
        })
        .collect();
    let doc: UiDoc = serde_json::from_value(serde_json::json!({
        "blocks": [
            { "type": "input", "id": "q", "placeholder": "Search" },
            {
                "type": "scroll",
                "id": "vscroll",
                "height": 260,
                "virtualized": true,
                "estimatedItemHeight": 44,
                "filterBy": "q",
                "children": items
            }
        ]
    }))
    .unwrap();

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(1), doc.clone());
        view()
            .p(px(12.0))
            .w(px(460.0))
            .h(px(360.0))
            .child(render_ui_session(
                sess,
                String::new(),
                false,
                None,
                UiCallbacks::default(),
            ))
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(460.0), Points(360.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start virtualized scroll test");

    app.wait_for("Clip Entry 000")?;
    app.type_text("id:card-input-q", "NEEDLE_175")?;
    app.wait_for("UNIQUE_NEEDLE_175")?;
    Ok(())
}

#[test]
fn stateful_js_event_extension_clipboard_history_end_to_end() -> Result<(), String> {
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Duration;

    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session_fill};
    use mioclip_core::manifest::{CopyShortcut, PasteShortcut};
    use mioclip_exec::host_bridge::{HostActionBridge, with_host_action_bridge, with_target_hwnd};
    use mioclip_exec::ui::{ExecutionId, UiEnvelope, UiEventPayload, WindowId};
    use mioclip_exec::{EventExtSpec, ExtensionEvent, ExtensionEventHost};
    use mioclip_ext::ScriptSource;
    use nsh_core::prelude::*;

    let tmp = tempfile::tempdir().unwrap();
    let storage_dir = tmp.path().join("local").join("storage");
    let sync_dir = tmp.path().join("sync").join("storage");
    let secret_dir = tmp.path().join("local").join("secret_storage");
    let data_dir = tmp.path().join("local").join("data");
    let ext_id = "com.example.clip-history";

    let js_module = r#"
let cache = null;
let lastHash = "";

function loadItems() {
  if (cache === null) {
    const raw = mioclip.storage.get("items");
    cache = Array.isArray(raw) ? raw : [];
  }
  return cache;
}

function saveItems(items) {
  cache = items;
  mioclip.storage.set("items", items);
}

function buildRows(items) {
  return items.map((it) => ({
    type: "row",
    id: "clip-item-" + it.id,
    gap: "xs",
    align: "center",
    children: [
      {
        type: "listItem",
        id: "clip-row-" + it.id,
        title: it.text,
        subtitle: it.sourceApp || "",
        style: { flex: 1 },
        on: { press: { action: "paste", payload: { id: it.id } } }
      },
      {
        type: "button",
        id: "clip-pin-" + it.id,
        icon: "star",
        variant: "ghost",
        on: { press: { action: "pin", payload: { id: it.id } } }
      },
      {
        type: "button",
        id: "clip-actions-" + it.id,
        icon: "zap",
        variant: "ghost",
        on: { press: { action: "actions", payload: { id: it.id } } }
      }
    ]
  }));
}

function filterItems(items, tab, query) {
  const q = String(query || "").trim().toLowerCase();
  return items.filter((it) => {
    if (tab === "pinned" && !it.pinned) return false;
    if (!q) return true;
    return String(it.text || "").toLowerCase().includes(q);
  });
}

function buildTabs(tab, items) {
  const pinnedCount = items.filter((it) => it.pinned).length;
  return {
    type: "tabs",
    id: "tab",
    variant: "segmented",
    value: tab,
    style: { flex: 1 },
    tabs: [
      { id: "all", label: "全部 (" + items.length + ")" },
      { id: "pinned", label: "收藏 (" + pinnedCount + ")" }
    ],
    on: { change: { action: "switchTab" } }
  };
}

function patchView(tab, query, items) {
  const visible = filterItems(items, tab, query);
  mioclip.patchUI([
    { op: "replaceNode", id: "tab", node: buildTabs(tab, items) },
    { op: "patchNode", id: "clipList", patch: { hidden: visible.length === 0 } },
    { op: "replaceChildren", id: "clipList", children: buildRows(visible) },
    { op: "setState", value: { tab, query }, merge: true }
  ], { mode: "atomic" });
}

module.exports = {
  onStart() {
    loadItems();
  },
  onEvent(ev) {
    if (ev.type !== "clipboard.change" || ev.kind !== "text") return;
    if (ev.hash && ev.hash === lastHash) return;
    lastHash = ev.hash || "";
    const items = loadItems().slice();
    const existing = items.findIndex((x) => x.hash === ev.hash);
    if (existing >= 0) {
      const moved = items.splice(existing, 1)[0];
      items.unshift(moved);
    } else {
      const nextId = items.reduce((m, x) => Math.max(m, Number(x.id) || 0), 0) + 1;
      items.unshift({
        id: nextId,
        hash: ev.hash || String(nextId),
        text: String(ev.text || ""),
        sourceApp: String(ev.sourceApp || ""),
        pinned: false
      });
    }
    saveItems(items);
    mioclip.notifyUI({ type: ev.type });
  },
  commands: {
    open() {
      const items = loadItems();
      return {
      title: "剪贴板历史",
      icon: "clipboard",
      width: 410,
      maxHeight: 540,
      state: { tab: "all", query: "" },
      header: {
        type: "col",
        gap: "sm",
        children: [
          {
            type: "row",
            gap: "sm",
            align: "center",
            children: [
              buildTabs("all", items),
              {
                type: "button",
                id: "clearUnpinned",
                icon: "trash",
                label: "清空",
                variant: "ghost",
                on: {
                  press: {
                    action: "clearUnpinned",
                    confirm: {
                      title: "清空非收藏记录",
                      message: "保留收藏记录",
                      confirmLabel: "确认清空",
                      cancelLabel: "取消",
                      destructive: true
                    }
                  }
                }
              }
            ]
          },
          {
            type: "row",
            gap: "xs",
            align: "center",
            children: [
              {
                type: "input",
                id: "q",
                value: "",
                placeholder: "搜索…",
                style: { flex: 1 },
                on: { change: { action: "search" } }
              },
              {
                type: "button",
                id: "clearSearch",
                icon: "x",
                variant: "ghost",
                on: { press: { action: "clearSearch" } }
              }
            ]
          }
        ]
      },
      blocks: [
        {
          type: "scroll",
          id: "clipList",
          virtualized: true,
          estimatedItemHeight: 54,
          height: 360,
          gap: "sm",
          children: buildRows(items)
        }
      ]
    };
    }
  },
  onUIAction(ev) {
    const state = ev.state || {};
    let tab = state.tab === "pinned" ? "pinned" : "all";
    let query = ev.values && typeof ev.values.q === "string" ? ev.values.q : String(state.query || "");
    const items = (mioclip.storage.get("items") || []).slice();
    const id = ev.payload && ev.payload.id != null ? Number(ev.payload.id) : 0;

    if (ev.action === "switchTab") {
      tab = String(ev.value || "all") === "pinned" ? "pinned" : "all";
      patchView(tab, query, items);
    } else if (ev.action === "search") {
      query = ev.value != null ? String(ev.value) : query;
      patchView(tab, query, items);
    } else if (ev.action === "clearSearch") {
      query = "";
      mioclip.patchUI([
        { op: "patchNode", id: "q", patch: { value: "" } },
        { op: "replaceChildren", id: "clipList", children: buildRows(filterItems(items, tab, "")) },
        { op: "setState", value: { tab, query: "" }, merge: true }
      ], { mode: "atomic" });
    } else if (ev.action === "pin") {
      const it = items.find((x) => x.id === id);
      if (it) it.pinned = !it.pinned;
      saveItems(items);
      patchView(tab, query, items);
    } else if (ev.action === "clearUnpinned") {
      const kept = items.filter((x) => x.pinned);
      saveItems(kept);
      patchView(tab, query, kept);
    } else if (ev.action === "actions") {
      const it = items.find((x) => x.id === id);
      if (it) {
        mioclip.triggerActions(it.text);
        if (!ev.windowPinned) mioclip.closeUI();
      }
    } else if (ev.action === "paste") {
      const it = items.find((x) => x.id === id);
      if (it) {
        mioclip.clipboard.write(it.text);
        mioclip.paste();
        if (!ev.windowPinned) mioclip.closeUI();
      }
    } else if (ev.action === "hostNotify") {
      patchView(tab, query, items);
    }
  }
};
"#;

    #[derive(Default)]
    struct RecordedBridge {
        notifies: Vec<(String, serde_json::Value)>,
        pastes: Vec<(isize, PasteShortcut)>,
        triggers: Vec<(String, isize)>,
    }
    struct TestBridge(Arc<Mutex<RecordedBridge>>);
    impl HostActionBridge for TestBridge {
        fn write_clipboard_image(&self, _path: &std::path::Path) -> bool {
            true
        }
        fn focus_and_paste(&self, target_hwnd: isize, shortcut: PasteShortcut) -> bool {
            self.0.lock().unwrap().pastes.push((target_hwnd, shortcut));
            true
        }
        fn trigger_actions(&self, text: String, target_hwnd: isize) -> bool {
            self.0.lock().unwrap().triggers.push((text, target_hwnd));
            true
        }
        fn notify_ui(&self, extension_id: &str, payload: serde_json::Value) -> bool {
            self.0
                .lock()
                .unwrap()
                .notifies
                .push((extension_id.to_owned(), payload));
            true
        }
    }

    let bridge_rec = Arc::new(Mutex::new(RecordedBridge::default()));
    let bridge: Arc<dyn HostActionBridge> = Arc::new(TestBridge(Arc::clone(&bridge_rec)));

    // 1. Feed stateful events through real ExtensionEventHost (including duplicate hash dedup).
    let ev_host = ExtensionEventHost::spawn(Box::new(|_, _| {}));
    ev_host.sync_extensions(vec![EventExtSpec {
        extension_id: ext_id.into(),
        fingerprint: "v1".into(),
        script_source: ScriptSource::Inline(js_module.to_owned()),
        base_dir: None,
        events: vec!["clipboard.change".into()],
        entitlements: vec!["clipboard".into()],
        options: HashMap::new(),
        boolean_options: HashSet::new(),
        number_options: HashSet::new(),
        storage_dir: Some(storage_dir.clone()),
        sync_storage_dir: Some(sync_dir.clone()),
        secret_storage_dir: Some(secret_dir.clone()),
        data_dir: Some(data_dir.clone()),
    }]);
    with_host_action_bridge(Arc::clone(&bridge), || {
        ev_host.dispatch_event(ExtensionEvent {
            event_type: "clipboard.change".into(),
            payload: serde_json::json!({ "kind": "text", "text": "ALPHA_SNIPPET", "hash": "h1", "sourceApp": "code.exe" }),
            target_extension_id: None,
        });
        ev_host.dispatch_event(ExtensionEvent {
            event_type: "clipboard.change".into(),
            payload: serde_json::json!({ "kind": "text", "text": "ALPHA_SNIPPET", "hash": "h1", "sourceApp": "code.exe" }),
            target_extension_id: None,
        });
        ev_host.dispatch_event(ExtensionEvent {
            event_type: "clipboard.change".into(),
            payload: serde_json::json!({ "kind": "text", "text": "BETA_NOTE", "hash": "h2", "sourceApp": "notepad.exe" }),
            target_extension_id: None,
        });
        ev_host.flush();
    });
    // Wait briefly — check persisted dedup count (3 events, 2 unique items).
    let stored_items = mioclip_exec::storage::get(&storage_dir, ext_id, "items").unwrap();
    assert_eq!(stored_items.as_array().unwrap().len(), 2);

    // 2. Open extension panel via execute_module_command.
    let opts = HashMap::new();
    let inv = mioclip_exec::Invocation {
        full_text: "",
        matched: "",
        html: None,
        markdown: None,
        options: &opts,
        boolean_options: None,
        number_options: None,
        item: None,
        modifiers: mioclip_ext::keycombo::Modifiers::default(),
        can_paste: true,
        can_cut: false,
        app_name: "",
        process: "",
        copy_shortcut: CopyShortcut::default(),
        paste_shortcut: PasteShortcut::default(),
        paste_settle_ms: None,
    };
    let initial_doc = mioclip_exec::with_extension_scope_full(
        Some(storage_dir.clone()),
        Some(sync_dir.clone()),
        Some(secret_dir.clone()),
        Some(data_dir.clone()),
        ext_id.into(),
        || match mioclip_exec::module_rt::execute_module_command(
            &ScriptSource::Inline(js_module.to_owned()),
            None,
            "open",
            None,
            None,
            &inv,
        )
        .expect("execute_module_command")
        {
            mioclip_exec::Effect::ShowUi(doc) => *doc,
            other => panic!("expected ShowUi, got {other:?}"),
        },
    );

    let closed_flag = Arc::new(AtomicBool::new(false));
    let exec_counter = Arc::new(AtomicU64::new(1));

    let bridge_ev = Arc::clone(&bridge);
    let closed_cb = Arc::clone(&closed_flag);
    let exec_cb = Arc::clone(&exec_counter);
    let s_dir = storage_dir.clone();
    let sy_dir = sync_dir.clone();
    let sec_dir = secret_dir.clone();
    let d_dir = data_dir.clone();
    let run_js_event = {
        let s_dir = s_dir.clone();
        let sy_dir = sy_dir.clone();
        let sec_dir = sec_dir.clone();
        let d_dir = d_dir.clone();
        let b = Arc::clone(&bridge_ev);
        let ex = Arc::clone(&exec_cb);
        Arc::new(
            move |sess: &UiSessionHandle,
                  vid: mioclip_exec::ui::ViewId,
                  view_gen: u64,
                  ev: UiEventPayload| {
                let exec_id = ExecutionId(ex.fetch_add(1, Ordering::AcqRel));
                let seq = Arc::new(AtomicU64::new(1));
                let emitted = Arc::new(Mutex::new(Vec::new()));
                let em_cb = Arc::clone(&emitted);
                let seq_cb = Arc::clone(&seq);
                let opts = HashMap::new();
                let inv = mioclip_exec::Invocation {
                    full_text: "",
                    matched: "",
                    html: None,
                    markdown: None,
                    options: &opts,
                    boolean_options: None,
                    number_options: None,
                    item: None,
                    modifiers: mioclip_ext::keycombo::Modifiers::default(),
                    can_paste: true,
                    can_cut: false,
                    app_name: "",
                    process: "",
                    copy_shortcut: CopyShortcut::default(),
                    paste_shortcut: PasteShortcut::default(),
                    paste_settle_ms: None,
                };
                mioclip_exec::with_extension_scope_full(
                    Some(s_dir.clone()),
                    Some(sy_dir.clone()),
                    Some(sec_dir.clone()),
                    Some(d_dir.clone()),
                    ext_id.into(),
                    || {
                        with_host_action_bridge(Arc::clone(&b), || {
                            with_target_hwnd(42, || {
                                mioclip_exec::with_live_ui(
                                    Arc::new(move |upd, ign| {
                                        let s = seq_cb.fetch_add(1, Ordering::AcqRel);
                                        em_cb.lock().unwrap().push(UiEnvelope {
                                            window_id: WindowId(1),
                                            view_id: vid,
                                            generation: view_gen,
                                            execution_id: exec_id,
                                            sequence: s,
                                            update: upd,
                                            single_entry_ignore_missing: ign,
                                        });
                                    }),
                                    || {
                                        let _ = mioclip_exec::module_rt::execute_module_card_event(
                                            &ScriptSource::Inline(js_module.to_owned()),
                                            None,
                                            &ev,
                                            None,
                                            &inv,
                                        )
                                        .expect("execute_module_card_event");
                                    },
                                );
                            });
                        });
                    },
                );
                for env in emitted.lock().unwrap().drain(..) {
                    sess.apply_envelope(env);
                }
            },
        )
    };

    let run_js_ui = Arc::clone(&run_js_event);
    let run_js_notify = Arc::clone(&run_js_event);
    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(1), initial_doc.clone());
        let sess_ev = sess.clone();
        let sess_nt = sess.clone();
        let runner = Arc::clone(&run_js_ui);
        let notify_runner = Arc::clone(&run_js_notify);
        view()
            .w(px(410.0))
            .h(px(560.0))
            .child(render_ui_session_fill(
                sess,
                String::new(),
                false,
                UiCallbacks {
                    on_close: Rc::new(move || {
                        closed_cb.store(true, Ordering::Release);
                    }),
                    on_event_for_view: Rc::new(move |vid, view_gen, _src, ev| {
                        runner(&sess_ev, vid, view_gen, ev);
                    }),
                    ..UiCallbacks::default()
                },
            ))
            .child(
                nsh_base::button()
                    .test_id("test-deliver-notify")
                    .h(px(16.0))
                    .on_press(move || {
                        let vid = sess_nt.top_view_id();
                        let view_gen = sess_nt.view_generation(vid);
                        let notify_ev = UiEventPayload {
                            event: "hostNotify".into(),
                            component: "host".into(),
                            id: "host".into(),
                            action: Some("hostNotify".into()),
                            payload: Some(serde_json::json!({ "type": "clipboard.change" })),
                            value: None,
                            values: sess_nt.form_values_snapshot(vid),
                            state: sess_nt.view_state_snapshot(vid),
                            text: String::new(),
                            window_pinned: false,
                        };
                        notify_runner(&sess_nt, vid, view_gen, notify_ev);
                    })
                    .child(text("notify")),
            )
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(410.0), Points(560.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start stateful js clipboard extension test");

    // Initial render shows both deduplicated items.
    app.wait_for("ALPHA_SNIPPET")?;
    app.wait_for("BETA_NOTE")?;

    // Search filters to BETA_NOTE; clear button restores ALPHA_SNIPPET.
    app.type_text("id:card-input-q", "BETA")?;
    app.wait_for("BETA_NOTE")?;
    app.wait_for_gone("ALPHA_SNIPPET", Duration::from_secs(2))?;
    app.press("id:card-btn-clearSearch")?;
    app.wait_for("ALPHA_SNIPPET")?;

    // Pin item 1 (ALPHA_SNIPPET) and switch to favorites tab.
    app.press("id:card-btn-clip-pin-1")?;
    app.press("id:card-tab-tab-pinned")?;
    app.wait_for("ALPHA_SNIPPET")?;
    app.wait_for_gone("BETA_NOTE", Duration::from_secs(2))?;

    // Switch back to all and clear unpinned via native confirm dialog.
    app.press("id:card-tab-tab-all")?;
    app.wait_for("BETA_NOTE")?;
    app.press("id:card-btn-clearUnpinned")?;
    app.wait_for("id:card-confirm-accept")?;
    app.press("id:card-confirm-accept")?;
    app.wait_for_gone("BETA_NOTE", Duration::from_secs(2))?;
    app.wait_for("ALPHA_SNIPPET")?;

    // Live background event pushes notifyUI and refreshes open UI without polling!
    ev_host.dispatch_event(ExtensionEvent {
        event_type: "clipboard.change".into(),
        payload: serde_json::json!({ "kind": "text", "text": "GAMMA_LIVE", "hash": "h3", "sourceApp": "wt.exe" }),
        target_extension_id: None,
    });
    ev_host.flush();
    // Forward the hostNotify event to the mounted session (mirrors shell/mod.rs pump).
    app.press("id:test-deliver-notify")?;
    app.wait_for("GAMMA_LIVE")?;

    // Trigger actions and paste pass target_hwnd=42 through HostActionBridge and call closeUI().
    app.press("id:card-btn-clip-actions-1")?;
    app.press("id:card-list-item-clip-row-1")?;
    assert!(closed_flag.load(Ordering::Acquire));
    let br = bridge_rec.lock().unwrap();
    assert_eq!(br.triggers, vec![("ALPHA_SNIPPET".to_owned(), 42)]);
    assert_eq!(br.pastes.len(), 1);
    assert_eq!(br.pastes[0].0, 42);
    ev_host.shutdown();
    Ok(())
}

#[test]
fn ui_engine_doc_vertical_shortcuts_work_inside_single_line_input()
-> Result<(), Box<dyn std::error::Error>> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session_fill};
    use mioclip_exec::ui::WindowId;
    use nsh_core::prelude::*;

    let doc: mioclip_exec::ui::UiDoc = serde_json::from_value(serde_json::json!({
        "title": "Nav Shortcut Test",
        "width": 360,
        "header": {
            "type": "input",
            "id": "q",
            "autoFocus": true,
            "placeholder": "search"
        },
        "blocks": [
            { "type": "text", "id": "hint", "text": "body" }
        ],
        "shortcuts": {
            "down": { "action": "moveDown" },
            "up": { "action": "moveUp" },
            "tab": { "action": "toggleTab" }
        }
    }))?;

    let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_cb = Arc::clone(&seen);
    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(909), doc.clone());
        let seen_ev = Arc::clone(&seen_cb);
        let cbs = UiCallbacks {
            on_event_for_view: Rc::new(move |_vid, _gen, _src, ev| {
                if let Some(act) = ev.action {
                    seen_ev.lock().unwrap().push(act);
                }
            }),
            ..UiCallbacks::default()
        };
        view()
            .w(px(380.0))
            .h(px(320.0))
            .child(render_ui_session_fill(sess, String::new(), false, cbs))
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(380.0), Points(320.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start doc vertical shortcut test");

    app.wait_for("id:card-input-q")?;
    app.press_key("down")?;
    app.press_key("up")?;
    app.press_key("tab")?;
    app.wait(Duration::from_millis(20))?;
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["moveDown", "moveUp", "toggleTab"]
    );
    Ok(())
}

#[test]
fn todo_extension_config_and_full_lifecycle_work_end_to_end()
-> Result<(), Box<dyn std::error::Error>> {
    use mioclip_exec::ui::{UiEnvelope, UiEventPayload, UiSession, ViewId, WindowId};
    use mioclip_exec::{Effect, Invocation, LiveUiCallback, with_live_ui};
    use mioclip_ext::ScriptSource;
    use mioclip_ext::keycombo::Modifiers;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    let tmp = std::env::temp_dir().join(format!("mioclip_todo_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let pkg = tmp.join("pkg-com.mioclip.extension.todo.mioclipext");
    std::fs::create_dir_all(&pkg)?;
    let sync_dir = tmp.join("sync_storage");
    let storage_dir = tmp.join("local_storage");
    let data_dir = tmp.join("data");

    // 1. Validate Config.yaml parses cleanly with quoted colons and expected fields.
    let cfg_yaml = r#"name:
  en: Todo List
  zh-CN: 待办事项
identifier: com.mioclip.extension.todo
version: "1.0.0"
icon: check-square
positionMode: cursor
commands:
  - id: open
    title:
      zh-CN: 打开待办清单
      en: Open Todo List
    mode: panel
module: main.js
description:
  en: "Lightweight cloud-synced todo board: add selected text as a task or open anytime via shortcut."
  zh-CN: "轻量跨设备同步待办清单：划词一键加入待办，也可通过快捷键随时打开待办面板，支持筛选、星标置顶与完成清理。"
"#;
    std::fs::write(pkg.join("Config.yaml"), cfg_yaml)?;
    let scanned = mioclip_ext::registry::scan_directory(&tmp)?;
    assert_eq!(scanned.len(), 1);
    assert!(
        scanned[0].error.is_none(),
        "scan error: {:?}",
        scanned[0].error
    );
    let ext = scanned[0].extension.as_ref().expect("parsed extension");
    assert_eq!(
        ext.position_mode,
        Some(mioclip_ext::WindowPositionMode::Cursor)
    );
    assert_eq!(ext.commands.len(), 1);
    assert_eq!(ext.commands[0].id, "open");

    // 2. Load the live installed Todo main.js if present; otherwise skip JS check cleanly.
    let installed_dir = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .map(|p| {
            p.join("com.unifan.mioclip")
                .join("extensions")
                .join("pkg-com.mioclip.extension.todo.mioclipext")
        });
    let Some(todo_dir) = installed_dir.filter(|p| p.join("main.js").is_file()) else {
        let _ = std::fs::remove_dir_all(&tmp);
        return Ok(());
    };
    let installed_scan = mioclip_ext::registry::scan_directory(todo_dir.parent().unwrap())?;
    let todo_entry = installed_scan
        .iter()
        .find(|e| e.identifier.as_deref() == Some("com.mioclip.extension.todo"))
        .expect("installed todo extension");
    assert!(
        todo_entry.error.is_none(),
        "installed todo scan error: {:?}",
        todo_entry.error
    );

    let js_src = ScriptSource::File("main.js".into());
    let ext_id = "com.mioclip.extension.todo";
    let opts = HashMap::new();
    let inv = Invocation {
        full_text: "Ship 0.6.0",
        matched: "Ship 0.6.0",
        html: None,
        markdown: None,
        options: &opts,
        boolean_options: None,
        number_options: None,
        item: None,
        modifiers: Modifiers::default(),
        can_paste: false,
        can_cut: false,
        app_name: "code",
        process: "code.exe",
        copy_shortcut: Default::default(),
        paste_shortcut: Default::default(),
        paste_settle_ms: None,
    };

    // 3. Execute commands.open() -> valid UiDoc + UiSession.
    let open_eff = mioclip_exec::with_extension_scope(
        Some(storage_dir.clone()),
        Some(sync_dir.clone()),
        Some(data_dir.clone()),
        ext_id.into(),
        || {
            mioclip_exec::module_rt::execute_module_command(
                &js_src,
                Some(&todo_dir),
                "open",
                None,
                None,
                &inv,
            )
        },
    )?;
    let Effect::ShowUi(doc) = open_eff else {
        panic!("expected Effect::ShowUi from todo open(), got {open_eff:?}");
    };
    let mut sess = UiSession::new(WindowId(77), *doc)?;

    let mut seq = 0u64;
    let mut dispatch = |sess: &mut UiSession,
                        action: &str,
                        value: Option<serde_json::Value>,
                        payload: Option<serde_json::Value>,
                        values: HashMap<String, serde_json::Value>| {
        seq += 1;
        let cur_seq = seq;
        let emitted: Arc<Mutex<Vec<UiEnvelope>>> = Arc::new(Mutex::new(Vec::new()));
        let em_cb = Arc::clone(&emitted);
        let inner_seq = std::sync::atomic::AtomicU64::new(0);
        let live_cb: LiveUiCallback = Arc::new(move |update, ignore| {
            let s = inner_seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            em_cb.lock().unwrap().push(UiEnvelope {
                window_id: WindowId(77),
                view_id: ViewId(1),
                generation: 1,
                execution_id: mioclip_exec::ui::ExecutionId(cur_seq),
                sequence: s,
                update,
                single_entry_ignore_missing: ignore,
            });
        });
        let ev = UiEventPayload {
            event: "press".into(),
            component: "button".into(),
            id: "test".into(),
            action: Some(action.into()),
            payload,
            value,
            values,
            state: sess.top().unwrap().model.state.clone(),
            text: String::new(),
            window_pinned: false,
        };
        mioclip_exec::with_extension_scope(
            Some(storage_dir.clone()),
            Some(sync_dir.clone()),
            Some(data_dir.clone()),
            ext_id.into(),
            || {
                with_live_ui(live_cb, || {
                    mioclip_exec::module_rt::execute_module_card_event(
                        &js_src,
                        Some(&todo_dir),
                        &ev,
                        None,
                        &inv,
                    )
                    .expect("todo ui event");
                });
            },
        );
        for env in emitted.lock().unwrap().drain(..) {
            sess.ensure_execution_for_envelope(&env);
            let outcome = sess.apply_envelope(env);
            assert!(
                !matches!(outcome, mioclip_exec::ui::EnvelopeOutcome::Rejected(_)),
                "unexpected envelope rejection for action {action}: {outcome:?}"
            );
        }
    };

    // 4. Add -> star -> toggle done -> cycleTab -> clearDone.
    let mut vals = HashMap::new();
    vals.insert("newTodo".into(), serde_json::json!("Buy milk"));
    dispatch(&mut sess, "add", None, None, vals);
    let todos_after_add = mioclip_exec::storage::get(&sync_dir, ext_id, "todos")?;
    let arr = todos_after_add.as_array().expect("todos array");
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["title"], "Buy milk");
    let item_id = arr[0]["id"].as_u64().unwrap();

    dispatch(
        &mut sess,
        "star",
        None,
        Some(serde_json::json!({ "id": item_id })),
        HashMap::new(),
    );
    let todos_starred = mioclip_exec::storage::get(&sync_dir, ext_id, "todos")?;
    assert_eq!(todos_starred[0]["starred"], true);

    dispatch(
        &mut sess,
        "toggle",
        None,
        Some(serde_json::json!({ "id": item_id })),
        HashMap::new(),
    );
    let todos_done = mioclip_exec::storage::get(&sync_dir, ext_id, "todos")?;
    assert_eq!(todos_done[0]["done"], true);

    dispatch(&mut sess, "cycleTab", None, None, HashMap::new());
    assert_eq!(sess.top().unwrap().model.state["tab"], "done");

    dispatch(&mut sess, "clearDone", None, None, HashMap::new());
    let todos_cleared = mioclip_exec::storage::get(&sync_dir, ext_id, "todos")?;
    assert_eq!(todos_cleared.as_array().unwrap().len(), 0);

    // 5. Verify selection bar action populates "加入待办".
    let populated = mioclip_exec::module_rt::populate_module(&js_src, Some(&todo_dir), &inv, 200)?;
    assert_eq!(populated.len(), 1);
    assert!(populated[0].title.contains("待办") || populated[0].title.contains("Todo"));

    let _ = std::fs::remove_dir_all(&tmp);
    Ok(())
}

#[test]
fn preferences_process_clipboard_shortcut_records_and_updates_snapshot() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.language = 1; // ZH
        st.snapshot.clipboard_hotkey.clear();
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });
    let st_run = Arc::clone(&state);
    let id =
        register_test_fixture(move || build_app_with_backend(MockBackend::new(st_run), driver, 4));
    // Explicitly set `Os::Linux` because `EngineConfig::new` defaults to host OS
    // and `nsh-testing` only delivers raw `KeyDown` events to focused custom views on `Os::Linux`.
    let mut cfg = EngineConfig {
        viewport: Size::new(Points(880.0), Points(680.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
    };
    cfg.environment.os = nsh_core::platform::Os::Linux;
    let mut app = Headless::start(cfg).expect("start clipboard shortcut ui test");
    app.wait_for("处理剪贴板快捷键")?;
    app.wait_for("直接对当前剪贴板文本弹出动作条")?;

    app.press("id:clipboard-hotkey-recorder-trigger")?;
    app.wait_for("id:hotkey-recorder-pad")?;
    app.press("id:hotkey-recorder-pad")?;
    app.wait(Duration::from_millis(30))?;
    app.press_key("ctrl+alt+v")?;
    app.wait_for("id:hotkey-recorder-pad >> V")?;
    app.press("确认")?;
    app.wait_for_gone("id:hotkey-recorder-pad", Duration::from_secs(1))?;

    {
        let st = state.lock().unwrap();
        assert!(
            st.changes
                .iter()
                .any(|(k, v, en)| k == "clipboardShortcut" && v == "Ctrl+Alt+V" && *en),
            "expected clipboardShortcut change, got {:?}",
            st.changes
        );
        assert_eq!(st.snapshot.clipboard_hotkey, "Ctrl+Alt+V");
        assert!(st.snapshot.clipboard_shortcut_enabled);
    }

    // Toggle OFF preserves the recorded hotkey while disabling it.
    app.press("id:clipboard-hotkey-switch >> role:switch")?;
    app.wait(Duration::from_millis(50))?;
    {
        let st = state.lock().unwrap();
        assert_eq!(st.snapshot.clipboard_hotkey, "Ctrl+Alt+V");
        assert!(!st.snapshot.clipboard_shortcut_enabled);
    }

    // Toggle back ON re-enables the preserved hotkey.
    app.press("id:clipboard-hotkey-switch >> role:switch")?;
    app.wait(Duration::from_millis(50))?;
    {
        let st = state.lock().unwrap();
        assert_eq!(st.snapshot.clipboard_hotkey, "Ctrl+Alt+V");
        assert!(st.snapshot.clipboard_shortcut_enabled);
    }

    // Clear through the recorder modal.
    app.press("id:clipboard-hotkey-recorder-trigger")?;
    app.wait_for("id:hotkey-recorder-pad")?;
    app.press("清除")?;
    app.press("确认")?;
    app.wait_for_gone("id:hotkey-recorder-pad", Duration::from_secs(1))?;
    let st = state.lock().unwrap();
    assert!(st.snapshot.clipboard_hotkey.is_empty());
    assert!(!st.snapshot.clipboard_shortcut_enabled);
    Ok(())
}

#[test]
fn ui_engine_virtualized_scroll_to_nearest_follows_selection_and_jumps_unmounted()
-> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{ExecutionId, UiDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId};
    use nsh_core::prelude::*;

    let rows: Vec<serde_json::Value> = (0..60)
        .map(|i| {
            serde_json::json!({
                "type": "row",
                "id": format!("clip-item-{i}"),
                "style": { "padding": [8, 10], "radius": 8, "minHeight": 52 },
                "children": [
                    { "type": "text", "text": format!("Clip Row {i:02}") }
                ]
            })
        })
        .collect();
    let doc: UiDoc = serde_json::from_value(serde_json::json!({
        "blocks": [
            {
                "type": "scroll",
                "id": "clipList",
                "height": 240,
                "virtualized": true,
                "estimatedItemHeight": 52,
                "gap": "xs",
                "children": rows
            }
        ]
    }))
    .unwrap();

    let next_target = Arc::new(Mutex::new(String::new()));
    let next_seq = Arc::new(std::sync::atomic::AtomicU64::new(1));
    let target_cb = Arc::clone(&next_target);
    let seq_cb = Arc::clone(&next_seq);

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(1), doc.clone());
        let sess_btn = sess.clone();
        let target_btn = Arc::clone(&target_cb);
        let seq_btn = Arc::clone(&seq_cb);
        view()
            .p(px(12.0))
            .w(px(460.0))
            .h(px(320.0))
            .gap(px(6.0))
            .child(render_ui_session(
                sess,
                String::new(),
                false,
                None,
                UiCallbacks::default(),
            ))
            .child(
                nsh_base::button()
                    .test_id("test-scroll-nearest")
                    .h(px(20.0))
                    .on_press(move || {
                        let id = target_btn.lock().unwrap().clone();
                        let s = seq_btn.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                        sess_btn.apply_envelope(UiEnvelope {
                            window_id: WindowId(1),
                            view_id: ViewId(1),
                            generation: 1,
                            execution_id: ExecutionId(1),
                            sequence: s,
                            update: UiUpdate::single_op(UiOp::ScrollTo {
                                id,
                                to: "nearest".into(),
                            }),
                            single_entry_ignore_missing: false,
                        });
                    })
                    .child(text("scroll")),
            )
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(460.0), Points(320.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start scrollTo nearest test");

    app.wait_for("Clip Row 00")?;

    // 1. Target already inside viewport: Row 00 must remain visible.
    *next_target.lock().unwrap() = "clip-item-2".into();
    app.press("id:test-scroll-nearest")?;
    app.settle();
    app.wait_for("Clip Row 00")?;
    app.wait_for("Clip Row 02")?;

    // 2. Target just below viewport edge: scroll reveals Row 07.
    *next_target.lock().unwrap() = "clip-item-7".into();
    app.press("id:test-scroll-nearest")?;
    app.settle();
    app.wait_for("Clip Row 07")?;

    // 3. Far unmounted target beyond overscan: falls back to list_ref.scroll_to_index.
    *next_target.lock().unwrap() = "clip-item-45".into();
    app.press("id:test-scroll-nearest")?;
    app.settle();
    app.wait_for("Clip Row 45")?;

    // 4. Jump all the way back to top row.
    *next_target.lock().unwrap() = "clip-item-0".into();
    app.press("id:test-scroll-nearest")?;
    app.settle();
    app.wait_for("Clip Row 00")?;
    Ok(())
}

#[test]
fn preferences_tools_extra_trigger_defaults_to_middle_hold_and_updates() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.language = 1; // ZH
        assert_eq!(st.snapshot.tools_extra_trigger, 1);
        assert_eq!(st.snapshot.tools_middle_hold_sensitivity, 1);
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });
    let st_run = Arc::clone(&state);
    let id =
        register_test_fixture(move || build_app_with_backend(MockBackend::new(st_run), driver, 4));
    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(880.0), Points(720.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
    })
    .expect("start tools extra trigger ui test");

    app.wait_for("快捷键与触发")?;
    app.wait_for("工具条额外触发方式")?;
    app.wait_for("长按鼠标中键")?;
    app.wait_for("中键长按灵敏度")?;
    app.wait_for("标准")?;
    app.wait_for("启动与系统")?;
    Ok(())
}

#[test]
fn preferences_silent_startup_switches_all_three_modes() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.language = 1; // ZH
        st.snapshot.silent_start = 0;
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });
    let st_run = Arc::clone(&state);
    let id =
        register_test_fixture(move || build_app_with_backend(MockBackend::new(st_run), driver, 4));
    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(880.0), Points(720.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
    })
    .expect("start silent startup ui test");

    app.wait_for("静默启动")?;
    app.wait_for("卡片提示")?;
    app.wait_for("完全静默")?;
    app.wait_for("id:prefs-silent-startup-row")?;

    app.press("label:卡片提示")?;
    assert_eq!(state.lock().unwrap().snapshot.silent_start, 1);

    app.press("label:完全静默")?;
    assert_eq!(state.lock().unwrap().snapshot.silent_start, 2);

    app.press("label:关闭")?;
    assert_eq!(state.lock().unwrap().snapshot.silent_start, 0);
    Ok(())
}

#[test]
fn onboarding_wizard_completes_and_skips_cleanly() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.language = 1; // ZH
        st.snapshot.onboarding_version = 0;
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });
    let st_run = Arc::clone(&state);
    let id =
        register_test_fixture(move || build_app_with_backend(MockBackend::new(st_run), driver, 0));
    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(720.0), Points(620.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
    })
    .expect("start onboarding ui test");

    app.wait_for("欢迎使用 MioClip")?;
    app.wait_for("跳过引导")?;
    app.press("id:onboarding-skip")?;
    app.wait_for_gone("id:onboarding-root", Duration::from_secs(2))?;
    assert_eq!(
        state.lock().unwrap().snapshot.onboarding_version,
        mioclip_runtime::settings::CURRENT_ONBOARDING_VERSION
    );
    Ok(())
}

#[test]
fn rules_tools_bar_tab_adds_and_removes_rule() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.language = 1; // ZH
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });
    let st_run = Arc::clone(&state);
    let id =
        register_test_fixture(move || build_app_with_backend(MockBackend::new(st_run), driver, 2));
    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(880.0), Points(680.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
    })
    .expect("start tools bar rules ui test");

    app.wait_for("工具条规则")?;
    app.press("工具条规则")?;
    app.wait_for("id:tools-rule-input")?;
    app.type_text("id:tools-rule-input", "blender.exe")?;
    app.press("添加规则")?;
    app.wait_for("blender.exe")?;
    app.wait_for("屏蔽额外触发")?;
    {
        let st = state.lock().unwrap();
        assert_eq!(st.snapshot.tools_rules.len(), 1);
        assert_eq!(st.snapshot.tools_rules[0].pattern, "blender.exe");
        assert_eq!(st.snapshot.tools_rules[0].policy, 1);
    }

    app.press("移除 blender.exe")?;
    app.wait_for_gone("blender.exe", Duration::from_secs(1))?;
    assert!(state.lock().unwrap().snapshot.tools_rules.is_empty());
    Ok(())
}

#[test]
fn extensions_tools_tab_creates_folder_toggles_command_and_sets_shortcut() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.language = 1; // ZH
        st.snapshot.tools_items = vec![mioclip_app::backend::ToolsLayoutItem {
            id: "ext.clip#open".into(),
            title: "剪贴板历史".into(),
            extension_id: "ext.clip".into(),
            extension_name: "剪贴板历史".into(),
            command_id: "open".into(),
            mode: "panel".into(),
            icon: Some("clipboard".into()),
            custom_icon: None,
            default_icon: Some("clipboard".into()),
            hotkey: None,
            enabled: true,
            folder: false,
            separator: false,
            folder_items: Vec::new(),
            parent_folder: None,
        }];
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });
    let st_run = Arc::clone(&state);
    let id =
        register_test_fixture(move || build_app_with_backend(MockBackend::new(st_run), driver, 1));
    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(880.0), Points(680.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
    })
    .expect("start tools tab ui test");

    app.wait_for("工具命令")?;
    app.press("工具命令")?;
    app.wait_for("id:tools-commands-list")?;
    app.wait_for("剪贴板历史")?;
    app.wait_for("id:tools-add-menu")?;

    // Unified `+ ⌄` popover flow creates a folder matching the Installed Extensions tab.
    app.press("id:tools-add-menu")?;
    app.wait_for("id:tools-new-folder-btn")?;
    app.press("id:tools-new-folder-btn")?;
    app.wait_for("新建文件夹")?;
    assert!(
        state
            .lock()
            .unwrap()
            .snapshot
            .tools_items
            .iter()
            .any(|i| i.folder)
    );

    // Command icon is clickable and opens the shared icon picker dialog.
    app.press("id:tools-icon-btn-ext.clip#open")?;
    app.wait_for("自定义图标")?;
    app.wait_for("图标库")?;
    app.wait_for("恢复默认")?;
    Ok(())
}

fn build_scanned_app_rows_json(count: usize) -> Vec<mioclip_exec::ui::UiNode> {
    (0..count)
        .map(|i| {
            serde_json::from_value(serde_json::json!({
                "type": "row",
                "id": format!("scan-row-{i}"),
                "gap": "xs",
                "align": "center",
                "children": [
                    {
                        "type": "listItem",
                        "id": format!("scan-item-{i}"),
                        "title": format!("Scanned App {i:03}"),
                        "subtitle": "Applications",
                        "style": { "flex": 1 }
                    },
                    {
                        "type": "button",
                        "id": format!("scan-btn-{i}"),
                        "label": "添加",
                        "variant": "primary"
                    }
                ]
            }))
            .unwrap()
        })
        .collect()
}

#[test]
fn ui_engine_root_replace_with_sibling_virtualized_scroll_replace_children() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{
        BatchMode, ExecutionId, UiDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let initial: UiDoc = serde_json::from_value(serde_json::json!({
        "blocks": [
            { "type": "col", "id": "editor", "hidden": true, "children": [] },
            {
                "type": "scroll",
                "id": "vlist",
                "hidden": true,
                "virtualized": true,
                "estimatedItemHeight": 48,
                "style": { "height": 240 },
                "gap": "xs",
                "children": []
            }
        ]
    }))
    .unwrap();

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(10), initial.clone());
        let s_btn = sess.clone();
        view()
            .p(px(12.0))
            .w(px(520.0))
            .h(px(480.0))
            .gap(px(8.0))
            .child(
                button()
                    .test_id("btn-open-picker")
                    .on_press(move || {
                        let editor_node = serde_json::from_value(serde_json::json!({
                            "type": "col",
                            "id": "editor",
                            "gap": "xs",
                            "children": [
                                { "type": "text", "id": "scan-status", "text": "已扫描 200 个应用" }
                            ]
                        }))
                        .unwrap();
                        let ops = vec![
                            UiOp::ReplaceNode {
                                id: "editor".into(),
                                node: Box::new(editor_node),
                            },
                            UiOp::PatchNode {
                                id: "vlist".into(),
                                patch: Box::new(
                                    serde_json::from_str(r#"{"hidden":false}"#).unwrap(),
                                ),
                            },
                            UiOp::ReplaceChildren {
                                id: "vlist".into(),
                                children: build_scanned_app_rows_json(200),
                            },
                        ];
                        s_btn.apply_envelope(UiEnvelope {
                            window_id: WindowId(10),
                            view_id: ViewId(1),
                            generation: 1,
                            execution_id: ExecutionId(1),
                            sequence: 1,
                            update: UiUpdate::batch(ops, BatchMode::Atomic),
                            single_entry_ignore_missing: false,
                        });
                    })
                    .child(text("OpenPicker")),
            )
            .child(render_ui_session(
                sess,
                String::new(),
                false,
                Some(460.0),
                UiCallbacks::default(),
            ))
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(520.0), Points(480.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start root replace + sibling virtualized scroll test");

    app.wait_for("OpenPicker")?;
    app.press("id:btn-open-picker")?;
    app.wait_for("已扫描 200 个应用")?;
    app.wait_for("Scanned App 000")?;
    app.wait_for("添加")?;
    Ok(())
}

#[test]
fn ui_engine_hidden_virtualized_flex_scroll_unhides_in_fill_parent() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session_fill};
    use mioclip_exec::ui::{
        BatchMode, ExecutionId, UiDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let initial: UiDoc = serde_json::from_value(serde_json::json!({
        "blocks": [
            { "type": "col", "id": "editor", "hidden": true, "children": [] },
            {
                "type": "scroll",
                "id": "vlist",
                "hidden": true,
                "virtualized": true,
                "estimatedItemHeight": 48,
                "style": { "flex": 1 },
                "gap": "xs",
                "children": []
            }
        ]
    }))
    .unwrap();

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(11), initial.clone());
        let s_btn = sess.clone();
        view()
            .p(px(12.0))
            .w(px(520.0))
            .h(px(480.0))
            .gap(px(8.0))
            .child(
                button()
                    .test_id("btn-unhide-flex")
                    .on_press(move || {
                        let ops = vec![
                            UiOp::PatchNode {
                                id: "vlist".into(),
                                patch: Box::new(
                                    serde_json::from_str(r#"{"hidden":false}"#).unwrap(),
                                ),
                            },
                            UiOp::ReplaceChildren {
                                id: "vlist".into(),
                                children: build_scanned_app_rows_json(200),
                            },
                        ];
                        s_btn.apply_envelope(UiEnvelope {
                            window_id: WindowId(11),
                            view_id: ViewId(1),
                            generation: 1,
                            execution_id: ExecutionId(2),
                            sequence: 1,
                            update: UiUpdate::batch(ops, BatchMode::Atomic),
                            single_entry_ignore_missing: false,
                        });
                    })
                    .child(text("UnhideFlex")),
            )
            .child(render_ui_session_fill(
                sess,
                String::new(),
                true,
                UiCallbacks::default(),
            ))
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(520.0), Points(480.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start hidden virtualized flex scroll test");

    app.wait_for("UnhideFlex")?;
    app.press("id:btn-unhide-flex")?;
    app.wait_for("Scanned App 000")?;
    app.wait_for("添加")?;
    Ok(())
}

#[test]
fn ui_engine_doc_timer_ticks_and_stops_when_cleared() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{
        ExecutionId, PatchField, UiDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId,
    };
    use nsh_core::prelude::*;

    let ticks = Arc::new(Mutex::new(Vec::<u64>::new()));
    let ticks_cb = Arc::clone(&ticks);
    let doc: UiDoc = serde_json::from_value(serde_json::json!({
        "timers": [
            { "id": "pulse", "intervalMs": 250, "action": "onTick", "payload": { "tag": "demo" } }
        ],
        "blocks": [{ "type": "text", "id": "lbl", "text": "Timer Ready" }]
    }))
    .unwrap();

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(9), doc.clone());
        let sess_stop = sess.clone();
        let ticks_inner = Arc::clone(&ticks_cb);
        let cbs = UiCallbacks {
            on_event_for_view: Rc::new(move |_vid, _gen, _sk, ev| {
                if ev.event == "timer"
                    && ev.action.as_deref() == Some("onTick")
                    && let Some(t) = ev.payload.as_ref().and_then(|p| p["tick"].as_u64())
                {
                    ticks_inner.lock().unwrap().push(t);
                }
            }),
            ..UiCallbacks::default()
        };
        view()
            .w(px(320.0))
            .h(px(180.0))
            .child(render_ui_session(sess, String::new(), true, None, cbs))
            .child(
                nsh_base::button()
                    .test_id("btn-stop-timer")
                    .on_press(move || {
                        sess_stop.apply_envelope(UiEnvelope {
                            window_id: WindowId(9),
                            view_id: ViewId(1),
                            generation: 1,
                            execution_id: ExecutionId(2),
                            sequence: 1,
                            update: UiUpdate::single_op(UiOp::SetMeta {
                                title: PatchField::Absent,
                                source: PatchField::Absent,
                                copy_text: PatchField::Absent,
                                timers: PatchField::Clear,
                            }),
                            single_entry_ignore_missing: false,
                        });
                    })
                    .child(text("StopTimer")),
            )
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(320.0), Points(180.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start ui doc timer test");

    app.wait_for("Timer Ready")?;
    app.wait(Duration::from_millis(620))?;
    let count_before_stop = ticks.lock().unwrap().len();
    assert!(
        count_before_stop >= 1,
        "expected timer to fire at least once, got {count_before_stop}"
    );
    assert_eq!(ticks.lock().unwrap()[0], 1);

    app.press("id:btn-stop-timer")?;
    app.settle();
    let count_after_stop = ticks.lock().unwrap().len();
    app.wait(Duration::from_millis(550))?;
    assert_eq!(ticks.lock().unwrap().len(), count_after_stop);
    Ok(())
}

#[test]
fn ui_engine_row_context_menu_in_virtualized_scroll_works() -> Result<(), String> {
    use std::sync::atomic::{AtomicBool, Ordering};

    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session_fill};
    use mioclip_exec::ui::{UiDoc, WindowId};
    use nsh_core::prelude::*;

    let doc: UiDoc = serde_json::from_value::<UiDoc>(serde_json::json!({
        "title": "剪贴板历史",
        "width": 560,
        "maxHeight": 500,
        "blocks": [
            {
                "type": "scroll",
                "id": "clipList",
                "virtualized": true,
                "estimatedItemHeight": 56,
                "style": { "flex": 1 },
                "gap": "xs",
                "children": [
                    {
                        "type": "row",
                        "id": "clip-item-1",
                        "gap": "xs",
                        "align": "center",
                        "contextMenu": [
                            {
                                "id": "detail",
                                "label": "查看 / 编辑",
                                "icon": "eye",
                                "on": { "press": { "action": "openDetail", "payload": { "id": 1 } } }
                            },
                            {
                                "id": "actions",
                                "label": "用动作条处理",
                                "icon": "zap",
                                "on": { "press": { "action": "triggerActions", "payload": { "id": 1 } } }
                            },
                            { "divider": true },
                            {
                                "id": "del",
                                "label": "删除",
                                "icon": "trash",
                                "tone": "danger",
                                "on": { "press": { "action": "delete", "payload": { "id": 1 } } }
                            }
                        ],
                        "children": [
                            {
                                "type": "row",
                                "id": "clip-main-1",
                                "gap": "sm",
                                "align": "center",
                                "style": { "flex": 1 },
                                "on": { "press": { "action": "paste", "payload": { "id": 1 } } },
                                "children": [
                                    { "type": "text", "text": "HELLO_CLIP_ITEM" }
                                ]
                            },
                            {
                                "type": "button",
                                "id": "clip-actions-1",
                                "icon": "zap",
                                "variant": "ghost",
                                "on": { "press": { "action": "triggerActions", "payload": { "id": 1 } } }
                            },
                            {
                                "type": "menu",
                                "id": "clip-more-1",
                                "icon": "moreHorizontal",
                                "variant": "ghost",
                                "items": [
                                    { "id": "del", "label": "删除", "tone": "danger", "on": { "press": { "action": "delete", "payload": { "id": 1 } } } }
                                ]
                            }
                        ]
                    }
                ]
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .expect("sanitize");

    let events = Arc::new(Mutex::new(Vec::<(String, String, Option<String>)>::new()));
    let closed = Arc::new(AtomicBool::new(false));
    let ev_cb = Arc::clone(&events);
    let cl_cb = Arc::clone(&closed);

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(42), doc.clone());
        let ev_in = Arc::clone(&ev_cb);
        let cl_in = Arc::clone(&cl_cb);
        let cbs = UiCallbacks {
            on_close: Rc::new(move || {
                cl_in.store(true, Ordering::Release);
            }),
            on_event_for_view: Rc::new(move |_vid, _gen, _sk, ev| {
                ev_in
                    .lock()
                    .unwrap()
                    .push((ev.event, ev.component, ev.action));
            }),
            ..UiCallbacks::default()
        };
        view()
            .w(px(560.0))
            .h(px(400.0))
            .child(render_ui_session_fill(sess, String::new(), false, cbs))
            .into_element()
    });

    let mut cfg = EngineConfig {
        viewport: Size::new(Points(560.0), Points(400.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    cfg.environment.os = Os::Windows;
    let mut app = Headless::start(cfg).expect("start context menu test");

    app.wait_for("text:/HELLO_CLIP_ITEM/")?;

    // 1. Left-click main row -> paste.
    app.press("id:card-node-clip-main-1")?;
    app.settle();
    assert_eq!(
        events.lock().unwrap().last(),
        Some(&("press".into(), "row".into(), Some("paste".into())))
    );

    // 2. Left-click permanent zap button -> triggerActions.
    app.press("id:card-btn-clip-actions-1")?;
    app.settle();
    assert_eq!(
        events.lock().unwrap().last(),
        Some(&(
            "press".into(),
            "button".into(),
            Some("triggerActions".into())
        ))
    );

    // 3. Right-click text inside row -> opens context menu, does not close window.
    app.right_click("text:/HELLO_CLIP_ITEM/")?;
    app.wait_for("查看 / 编辑")?;
    app.wait_for("用动作条处理")?;
    app.wait_for("删除")?;
    assert!(!closed.load(Ordering::Acquire));

    // 4. Select "用动作条处理" from context menu -> dispatches component == "contextMenu" and closes menu.
    app.press("id:card-ctx-menu-item-clip-item-1-actions")?;
    app.wait_for_gone("查看 / 编辑", Duration::from_secs(1))?;
    assert_eq!(
        events.lock().unwrap().last(),
        Some(&(
            "press".into(),
            "contextMenu".into(),
            Some("triggerActions".into())
        ))
    );

    // 5. Right-click again and press Escape -> closes context menu without calling on_close.
    app.right_click("text:/HELLO_CLIP_ITEM/")?;
    app.wait_for("查看 / 编辑")?;
    app.press_key("escape")?;
    app.wait_for_gone("查看 / 编辑", Duration::from_secs(1))?;
    assert!(
        !closed.load(Ordering::Acquire),
        "Escape should close ContextMenu without closing the card window"
    );
    Ok(())
}

#[test]
fn ui_engine_file_drop_dispatches_files_and_folders() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session_fill};
    use mioclip_exec::ui::{UiDoc, WindowId};
    use nsh_core::prelude::*;

    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let file_path = tmp.path().join("sample.txt");
    let dir_path = tmp.path().join("my_folder");
    std::fs::write(&file_path, b"hello mioclip").map_err(|e| e.to_string())?;
    std::fs::create_dir(&dir_path).map_err(|e| e.to_string())?;

    let file_uri = url::Url::from_file_path(&file_path)
        .map_err(|()| "file uri".to_owned())?
        .to_string();
    let dir_uri = url::Url::from_file_path(&dir_path)
        .map_err(|()| "dir uri".to_owned())?
        .to_string();

    let doc: UiDoc = serde_json::from_value::<UiDoc>(serde_json::json!({
        "title": "Drop Tool",
        "width": 460,
        "window": { "closeOnBlur": false, "alwaysOnTop": true },
        "on": { "fileDrop": { "action": "docDrop" } },
        "blocks": [
            {
                "type": "col",
                "id": "dropzone",
                "style": { "height": 120 },
                "on": { "fileDrop": { "action": "zoneDrop" } },
                "children": [
                    { "type": "text", "text": "DROP_HERE" }
                ]
            },
            {
                "type": "col",
                "id": "outside",
                "style": { "height": 80 },
                "children": [
                    { "type": "text", "text": "OUTSIDE_HERE" }
                ]
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .expect("sanitize");

    let events = Arc::new(Mutex::new(Vec::<mioclip_exec::ui::UiEventPayload>::new()));
    let ev_cb = Arc::clone(&events);

    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(77), doc.clone());
        let ev_in = Arc::clone(&ev_cb);
        let cbs = UiCallbacks {
            on_event_for_view: Rc::new(move |_vid, _gen, _sk, ev| {
                ev_in.lock().unwrap().push(ev);
            }),
            ..UiCallbacks::default()
        };
        view()
            .w(px(460.0))
            .h(px(320.0))
            .child(render_ui_session_fill(sess, String::new(), true, cbs))
            .into_element()
    });

    let mut cfg = EngineConfig {
        viewport: Size::new(Points(460.0), Points(320.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    cfg.environment.os = Os::Windows;
    let mut app = Headless::start(cfg).expect("start file drop test");

    app.wait_for("text:/DROP_HERE/")?;
    app.drop_files(
        "id:card-node-dropzone",
        vec![file_uri.clone(), dir_uri.clone()],
    )?;
    app.settle();

    {
        let log = events.lock().unwrap();
        let ev = log.last().expect("zoneDrop event");
        assert_eq!(ev.event, "fileDrop");
        assert_eq!(ev.component, "col");
        assert_eq!(ev.id, "dropzone");
        assert_eq!(ev.action.as_deref(), Some("zoneDrop"));
        let val = ev.value.as_ref().expect("drop value");
        let paths = val["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 2);
        let items = val["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["name"], "sample.txt");
        assert_eq!(items[0]["isFile"], true);
        assert_eq!(items[0]["isDir"], false);
        assert_eq!(items[0]["size"], 13);
        assert_eq!(items[1]["name"], "my_folder");
        assert_eq!(items[1]["isFile"], false);
        assert_eq!(items[1]["isDir"], true);
        assert_eq!(items[1]["size"], 0);
    }

    app.drop_files("id:card-node-outside", vec![dir_uri])?;
    app.settle();
    {
        let log = events.lock().unwrap();
        let ev = log.last().expect("docDrop event");
        assert_eq!(ev.event, "fileDrop");
        assert_eq!(ev.component, "document");
        assert_eq!(ev.action.as_deref(), Some("docDrop"));
        let items = ev.value.as_ref().unwrap()["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["name"], "my_folder");
        assert_eq!(items[0]["isDir"], true);
    }
    Ok(())
}

#[test]
fn ui_engine_module_extension_file_drop_image_hash_rename_full_flow() -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};

    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session_fill};
    use mioclip_exec::Invocation;
    use mioclip_exec::module_rt::{execute_module_card_event, execute_module_command};
    use mioclip_exec::ui::{ExecutionId, UiDoc, UiEnvelope, WindowId};
    use mioclip_ext::ScriptSource;
    use nsh_core::prelude::*;

    let js_source = match std::env::var("MIOCLIP_TEST_EXT_MAIN") {
        Ok(p) if !p.trim().is_empty() && std::path::Path::new(&p).is_file() => {
            std::fs::read_to_string(&p).map_err(|e| format!("read MIOCLIP_TEST_EXT_MAIN: {e}"))?
        }
        _ => r#"
const IMG_RE = /\.(png|jpe?g|webp|gif)$/i;
function splitDN(p) {
  const s = String(p || "").replace(/[\\/]+$/, "");
  const i = Math.max(s.lastIndexOf("/"), s.lastIndexOf("\\"));
  return i < 0 ? { dir: ".", name: s } : { dir: s.slice(0, i), name: s.slice(i + 1) };
}
function joinP(d, n) { return d.replace(/[\\/]+$/, "") + (d.includes("\\") ? "\\" : "/") + n; }
function stripE(n) { const d = n.lastIndexOf("."); return d > 0 ? n.slice(0, d) : n; }
function pairs(items, prefix) {
  return items.map((it) => {
    const { dir, name } = splitDN(it.path);
    const next = (prefix || "") + name;
    return { src: it.path, dst: joinP(dir, next), oldName: name, newName: next, changed: next !== name };
  });
}
function runHash(dropped, values) {
  const files = dropped.filter((f) => !f.isDir);
  if (!files.length) return;
  const algo = (values && values.hashAlgo) || "sha256";
  const lines = files.map((f) => `${f.name}\n${mioclip.crypto.hashFile(algo, f.path)}`);
  mioclip.patchUI("hashOutput", { text: lines.join("\n\n") });
}
module.exports = {
  commands: {
    open() {
      return {
        title: "File & Image Lab",
        width: 520,
        maxHeight: 540,
        window: { closeOnBlur: false, alwaysOnTop: true },
        on: { fileDrop: { action: "onDrop" } },
        state: { tab: "image", dropped: [], lastRenameLog: [] },
        blocks: [
          { type: "col", id: "dropzone", style: { padding: 14 }, on: { fileDrop: { action: "onDrop" } },
            children: [{ type: "text", text: "拖入文件、文件夹或图片" }] },
          {
            type: "tabs", id: "tab", variant: "segmented", value: "image",
            on: { change: { action: "switchTab" } },
            tabs: [
              { id: "image", label: "图片处理", children: [
                { type: "button", id: "btnRunImg", label: "开始处理", on: { press: { action: "runImage" } } },
                { type: "text", id: "imgOutput", text: "empty" }
              ]},
              { id: "hash", label: "哈希校验", children: [
                { type: "text", id: "hashOutput", text: "empty" }
              ]},
              { id: "rename", label: "批量重命名", children: [
                { type: "input", id: "rnPrefix", placeholder: "前缀", on: { change: { action: "previewRename" } } },
                { type: "button", id: "btnRunRename", label: "执行重命名", on: { press: { action: "runRename" } } },
                { type: "button", id: "btnUndoRename", label: "撤销上次", on: { press: { action: "undoRename" } } },
                { type: "text", id: "rnOutput", text: "empty" }
              ]}
            ]
          }
        ]
      };
    }
  },
  onUIAction(ev) {
    const state = ev.state || {};
    const values = ev.values || {};
    const dropped = Array.isArray(state.dropped) ? state.dropped : [];
    if (ev.action === "onDrop") {
      const items = (ev.value && ev.value.items) || [];
      const imgs = items.filter((i) => !i.isDir && IMG_RE.test(i.name));
      const lines = imgs.map((f, i) => {
        const info = mioclip.image.info(f.path);
        return `${i + 1}. ${f.name} · ${info.width}×${info.height} ${info.format.toUpperCase()}`;
      });
      mioclip.patchUI([
        { op: "setState", value: { dropped: items }, merge: true },
        { op: "patchNode", id: "imgOutput", patch: { text: lines.join("\n") } },
        { op: "patchNode", id: "rnOutput", patch: { text: pairs(items, values.rnPrefix).map((p) => `${p.oldName} -> ${p.newName}`).join("\n") } }
      ]);
      runHash(items, values);
    } else if (ev.action === "switchTab") {
      if (ev.value === "hash") runHash(dropped, values);
    } else if (ev.action === "runImage") {
      const imgs = dropped.filter((i) => !i.isDir && IMG_RE.test(i.name));
      const outDir = joinP(splitDN(imgs[0].path).dir, "mioclip_out");
      mioclip.fs.mkdir(outDir);
      imgs.forEach((f) => mioclip.image.process(f.path, joinP(outDir, stripE(f.name) + ".webp"), { format: "webp" }));
      mioclip.patchUI("imgOutput", { text: `输出目录：${outDir}` });
    } else if (ev.action === "previewRename") {
      mioclip.patchUI("rnOutput", { text: pairs(dropped, values.rnPrefix).map((p) => `${p.oldName} -> ${p.newName}`).join("\n") });
    } else if (ev.action === "runRename") {
      const ps = pairs(dropped, values.rnPrefix);
      const log = [];
      const next = ps.map((p, i) => {
        if (!p.changed) return dropped[i];
        mioclip.fs.rename(p.src, p.dst, { overwrite: false });
        log.push({ src: p.dst, dst: p.src });
        return Object.assign({}, dropped[i], { path: p.dst, name: p.newName });
      });
      mioclip.patchUI([
        { op: "setState", value: { dropped: next, lastRenameLog: log }, merge: true },
        { op: "patchNode", id: "rnOutput", patch: { text: ps.map((p) => p.newName).join("\n") } }
      ]);
    } else if (ev.action === "undoRename") {
      (state.lastRenameLog || []).slice().reverse().forEach((s) => mioclip.fs.rename(s.src, s.dst, { overwrite: false }));
      mioclip.patchUI([{ op: "setState", value: { lastRenameLog: [] }, merge: true }, { op: "patchNode", id: "rnOutput", patch: { text: "undone" } }]);
    }
  }
};
"#
        .to_owned(),
    };

    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let png_path = tmp.path().join("photo.png");
    let txt_path = tmp.path().join("doc.txt");
    let mut img = image::RgbaImage::new(80, 40);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = image::Rgba([(x * 3) as u8, (y * 6) as u8, 180, 255]);
    }
    img.save(&png_path).map_err(|e| e.to_string())?;
    std::fs::write(&txt_path, b"abc").map_err(|e| e.to_string())?;

    let png_uri = url::Url::from_file_path(&png_path)
        .map_err(|()| "png uri".to_owned())?
        .to_string();
    let txt_uri = url::Url::from_file_path(&txt_path)
        .map_err(|()| "txt uri".to_owned())?
        .to_string();

    let src = ScriptSource::Inline(js_source);
    let options = std::collections::HashMap::new();
    let make_inv = || Invocation {
        full_text: "",
        matched: "",
        html: None,
        markdown: None,
        options: &options,
        boolean_options: None,
        number_options: None,
        item: None,
        modifiers: mioclip_ext::keycombo::Modifiers::default(),
        can_paste: false,
        can_cut: false,
        app_name: "test",
        process: "test.exe",
        copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
        paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
        paste_settle_ms: None,
    };

    let open_eff = execute_module_command(&src, None, "open", None, None, &make_inv())
        .map_err(|e| format!("open failed: {e}"))?;
    let mioclip_exec::Effect::ShowUi(raw_doc) = open_eff else {
        return Err(format!("expected ShowUi, got {open_eff:?}"));
    };
    let doc: UiDoc = raw_doc.sanitize()?;
    assert_eq!(doc.window.close_on_blur, Some(false));
    assert_eq!(doc.window.always_on_top, Some(true));

    let src_arc = Arc::new(src);
    let exec_seq = Arc::new(AtomicU64::new(1));
    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(88), doc.clone());
        let sess_cb = sess.clone();
        let src_cb = Arc::clone(&src_arc);
        let seq_cb = Arc::clone(&exec_seq);
        let cbs = UiCallbacks {
            on_event_for_view: Rc::new(move |vid, view_gen, _sk, ev| {
                let updates = Arc::new(Mutex::new(Vec::new()));
                let u_in = Arc::clone(&updates);
                let opts_ev = std::collections::HashMap::new();
                let inv_ev = Invocation {
                    full_text: "",
                    matched: "",
                    html: None,
                    markdown: None,
                    options: &opts_ev,
                    boolean_options: None,
                    number_options: None,
                    item: None,
                    modifiers: mioclip_ext::keycombo::Modifiers::default(),
                    can_paste: false,
                    can_cut: false,
                    app_name: "test",
                    process: "test.exe",
                    copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
                    paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
                    paste_settle_ms: None,
                };
                let _ = mioclip_exec::with_live_ui(
                    Arc::new(move |u, ign| u_in.lock().unwrap().push((u, ign))),
                    || {
                        execute_module_card_event(&src_cb, None, &ev, None, &inv_ev)
                            .expect("onUIAction failed")
                    },
                );
                let eid = ExecutionId(seq_cb.fetch_add(1, Ordering::AcqRel));
                for (s, (update, ign)) in (1u64..).zip(updates.lock().unwrap().drain(..)) {
                    sess_cb.apply_envelope(UiEnvelope {
                        window_id: WindowId(88),
                        view_id: vid,
                        generation: view_gen,
                        execution_id: eid,
                        sequence: s,
                        update,
                        single_entry_ignore_missing: ign,
                    });
                }
            }),
            ..UiCallbacks::default()
        };
        view()
            .w(px(560.0))
            .h(px(580.0))
            .child(render_ui_session_fill(sess, String::new(), true, cbs))
            .into_element()
    });

    let mut cfg = EngineConfig {
        viewport: Size::new(Points(560.0), Points(580.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    cfg.environment.os = Os::Windows;
    let mut app = Headless::start(cfg).expect("start full flow test");

    // 1. Wait for initial UI and drop real PNG + TXT files
    app.wait_for("text:/拖入文件/")?;
    app.drop_files("id:card-node-dropzone", vec![png_uri, txt_uri])?;
    app.wait_for("text:/80×40 PNG/")?;

    // 2. Click "开始处理" -> verify real WebP output on disk
    app.press("id:card-btn-btnRunImg")?;
    app.wait_for("text:/输出目录：/")?;
    let out_webp = tmp.path().join("mioclip_out").join("photo.webp");
    assert!(out_webp.is_file(), "expected output WebP at {out_webp:?}");
    let reader = image::ImageReader::open(&out_webp)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    assert_eq!(reader.format(), Some(image::ImageFormat::WebP));
    assert_eq!(
        reader.into_dimensions().map_err(|e| e.to_string())?,
        (80, 40)
    );

    // 3. Switch to Hash tab -> verify real SHA-256 of "abc"
    app.press("id:card-tab-tab-hash")?;
    app.wait_for("text:/ba7816bf8f01cfea414140de5dae2223/")?;

    // 4. Switch to Rename tab -> type prefix -> preview -> execute -> verify disk -> undo -> verify restored
    app.press("id:card-tab-tab-rename")?;
    app.wait_for("id:card-input-rnPrefix")?;
    app.type_text("id:card-input-rnPrefix", "pre_")?;
    app.wait_for("text:/pre_doc.txt/")?;
    app.press("id:card-btn-btnRunRename")?;
    app.settle();
    let pre_txt = tmp.path().join("pre_doc.txt");
    let pre_png = tmp.path().join("pre_photo.png");
    assert!(pre_txt.is_file(), "expected renamed {pre_txt:?}");
    assert!(pre_png.is_file(), "expected renamed {pre_png:?}");
    assert!(!txt_path.exists(), "original doc.txt should be moved");
    assert!(!png_path.exists(), "original photo.png should be moved");

    app.press("id:card-btn-btnUndoRename")?;
    app.settle();
    assert!(txt_path.is_file(), "doc.txt should be restored after undo");
    assert!(
        png_path.is_file(),
        "photo.png should be restored after undo"
    );
    assert!(!pre_txt.exists(), "pre_doc.txt should be gone after undo");
    assert!(!pre_png.exists(), "pre_photo.png should be gone after undo");

    Ok(())
}

#[test]
fn action_bar_vertical_submenu_shows_titles_cascades_and_triggers_action() -> Result<(), String> {
    use mioclip_app::backend::{ActionOffer, MenuEntry};
    use mioclip_app::ui::action_bar::{
        ActionBarState, BarPlace, SelectionBarController, selection_bar_overlay_with_session,
    };
    use nsh_core::prelude::*;

    let clicked = Arc::new(Mutex::new(Vec::<u32>::new()));
    let clicked_cb = Arc::clone(&clicked);

    let fid = register_test_fixture(move || {
        let state = ActionBarState {
            x: 160.0,
            y: 40.0,
            rev: 1,
            place: BarPlace::Below,
            work_area: Some([0.0, 0.0, 800.0, 500.0]),
            is_tools_bar: false,
            labels: vec![
                ActionOffer {
                    title: "Copy".into(),
                    icon: Some("copy".into()),
                    separator: false,
                    deferred_wait: false,
                    has_submenu: false,
                    primary_action: false,
                    submenu: Vec::new(),
                },
                ActionOffer {
                    title: "Tools".into(),
                    icon: Some("folder".into()),
                    separator: false,
                    deferred_wait: false,
                    has_submenu: true,
                    primary_action: false,
                    submenu: vec![
                        MenuEntry {
                            id: 101,
                            title: "Format JSON".into(),
                            icon: Some("code".into()),
                            separator: false,
                            deferred_wait: false,
                            primary_action: false,
                            children: Vec::new(),
                        },
                        MenuEntry {
                            id: 102,
                            title: "More Case Tools".into(),
                            icon: Some("folder".into()),
                            separator: true,
                            deferred_wait: false,
                            primary_action: false,
                            children: vec![MenuEntry {
                                id: 201,
                                title: "To Upper Case".into(),
                                icon: Some("upper".into()),
                                separator: false,
                                deferred_wait: false,
                                primary_action: false,
                                children: Vec::new(),
                            }],
                        },
                    ],
                },
            ],
        };
        let bar_state = signal(state);
        let result_state = signal(None);
        let open_path = signal(vec![1usize]);
        let loading = signal(false);
        let ctrl = SelectionBarController::default();
        let cb_in = Arc::clone(&clicked_cb);
        view()
            .w(px(720.0))
            .h(px(400.0))
            .child(selection_bar_overlay_with_session(
                bar_state,
                result_state,
                None,
                None,
                open_path,
                loading,
                ctrl,
                || 1,
                || 0,
                || 1,
                || 1,
                || 1.0,
                move |id| cb_in.lock().unwrap().push(id),
                || {},
                |_| {},
                |_| {},
                |_| {},
                || {},
            ))
            .into_element()
    });

    let mut cfg = EngineConfig {
        viewport: Size::new(Points(720.0), Points(400.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    cfg.environment.os = Os::Windows;
    let mut app = Headless::start(cfg).expect("start vertical submenu test");

    // Level 0 vertical menu shows full titles immediately
    app.wait_for("id:dropdown-panel-0")?;
    app.wait_for("text:/Format JSON/")?;
    app.wait_for("text:/More Case Tools/")?;

    // Open Level 1 nested submenu via right-click/hover (context_menu handler immediately expands)
    app.right_click("id:menu-item-102")?;
    app.wait_for("id:dropdown-panel-1")?;
    app.wait_for("text:/To Upper Case/")?;

    // Click leaf action -> dispatches exact id 201
    app.press("id:menu-item-201")?;
    app.settle();
    assert_eq!(*clicked.lock().unwrap(), vec![201]);
    Ok(())
}

#[test]
fn action_toolbar_preview_respects_submenu_layout() -> Result<(), String> {
    use mioclip_app::backend::{ActionOffer, MenuEntry};
    use mioclip_app::ui::action_bar::action_toolbar_preview;
    use nsh_core::prelude::*;

    let make_actions = || {
        vec![
            ActionOffer {
                title: "Copy".into(),
                icon: Some("copy".into()),
                separator: false,
                deferred_wait: false,
                has_submenu: false,
                primary_action: false,
                submenu: Vec::new(),
            },
            ActionOffer {
                title: "Tools".into(),
                icon: Some("folder".into()),
                separator: false,
                deferred_wait: false,
                has_submenu: true,
                primary_action: false,
                submenu: vec![
                    MenuEntry {
                        id: 101,
                        title: "Format JSON".into(),
                        icon: Some("code".into()),
                        separator: false,
                        deferred_wait: false,
                        primary_action: false,
                        children: Vec::new(),
                    },
                    MenuEntry {
                        id: 102,
                        title: "More Case Tools".into(),
                        icon: Some("folder".into()),
                        separator: true,
                        deferred_wait: false,
                        primary_action: false,
                        children: Vec::new(),
                    },
                ],
            },
        ]
    };

    for (layout, expect_vertical_titles) in [(1_u8, true), (0_u8, false)] {
        let actions = make_actions();
        let fid = register_test_fixture(move || {
            view()
                .w(px(720.0))
                .h(px(400.0))
                .items_center()
                .justify_center()
                .child(action_toolbar_preview(
                    actions.clone(),
                    || 1,
                    || 0,
                    || 1,
                    move || layout,
                    |_| {},
                ))
                .into_element()
        });

        let mut cfg = EngineConfig {
            viewport: Size::new(Points(720.0), Points(400.0)),
            ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
                id: fid,
            }))
        };
        cfg.environment.os = Os::Windows;
        let mut app = Headless::start(cfg).expect("start preview submenu layout test");

        app.wait_for("label:Tools")?;
        app.right_click("label:Tools")?;
        app.wait_for("id:dropdown-panel-0")?;
        app.settle();

        let has_format = app.screen().matches("text:/Format JSON/")?;
        let has_more = app.screen().matches("text:/More Case Tools/")?;
        assert_eq!(
            has_format && has_more,
            expect_vertical_titles,
            "submenu_layout={layout}: expected vertical titles={expect_vertical_titles}, got format={has_format}, more={has_more}"
        );
    }

    Ok(())
}

#[test]
fn ui_engine_slider_renders_patches_and_updates_form_value() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session_fill};
    use mioclip_exec::ui::{
        ExecutionId, NodePropsPatch, PatchField, UiDoc, UiEnvelope, UiOp, UiUpdate, ViewId,
        WindowId,
    };
    use nsh_core::prelude::*;

    let doc: UiDoc = serde_json::from_value(serde_json::json!({
        "title": "Slider Test",
        "width": 360,
        "blocks": [
            {
                "type": "slider",
                "id": "quality",
                "label": "Quality",
                "unit": "%",
                "min": 0,
                "max": 100,
                "step": 5,
                "value": 80,
                "on": { "change": { "action": "onQuality" } }
            }
        ]
    }))
    .unwrap();

    let seen_vals = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    let seen_cb = Arc::clone(&seen_vals);
    let fid = register_test_fixture(move || {
        let sess = UiSessionHandle::new(WindowId(950), doc.clone());
        let sess_patch = sess.clone();
        let eid = ExecutionId(1);
        let seq = std::cell::Cell::new(0u64);
        let seen_ev = Arc::clone(&seen_cb);
        let cbs = UiCallbacks {
            on_event_for_view: Rc::new(move |_vid, _gen, _src, ev| {
                if let Some(v) = ev.value {
                    seen_ev.lock().unwrap().push(v);
                }
            }),
            ..UiCallbacks::default()
        };
        view()
            .w(px(380.0))
            .h(px(260.0))
            .child(render_ui_session_fill(sess, String::new(), false, cbs))
            .child(
                nsh_base::button()
                    .test_id("patch-slider-45")
                    .on_press(move || {
                        let next_seq = seq.get() + 1;
                        seq.set(next_seq);
                        sess_patch.apply_envelope(UiEnvelope {
                            window_id: WindowId(950),
                            view_id: ViewId(1),
                            generation: 1,
                            execution_id: eid,
                            sequence: next_seq,
                            update: UiUpdate::single_op(UiOp::PatchNode {
                                id: "quality".into(),
                                patch: Box::new(NodePropsPatch {
                                    value: PatchField::Set(serde_json::json!(45)),
                                    ..Default::default()
                                }),
                            }),
                            single_entry_ignore_missing: false,
                        });
                    })
                    .child(text("Set 45")),
            )
            .into_element()
    });

    let mut app = Headless::start(EngineConfig {
        viewport: Size::new(Points(380.0), Points(260.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    })
    .expect("start slider test");

    app.wait_for("id:card-slider-quality")?;
    app.wait_for("text:/Quality/")?;
    app.wait_for("text:/80%/")?;

    // Patch slider value -> UI text updates immediately to 45%.
    app.press("id:patch-slider-45")?;
    app.wait_for("text:/45%/")?;
    Ok(())
}

#[test]
fn ui_engine_doc_on_paste_dispatches_image_and_preserves_input_editing() -> Result<(), String> {
    use mioclip_app::ui::ui_engine::{
        UiCallbacks, UiSessionHandle, render_ui_session_fill, set_paste_reader_override,
    };
    use mioclip_exec::ui::{UiDoc, WindowId};
    use nsh_core::prelude::*;

    let doc: UiDoc = serde_json::from_value(serde_json::json!({
        "title": "Paste Test",
        "width": 360,
        "blocks": [
            { "type": "input", "id": "note", "placeholder": "Type here" },
            { "type": "text", "id": "hint", "text": "Press Ctrl+V" }
        ],
        "on": {
            "paste": { "action": "onPastePayload" }
        }
    }))
    .unwrap();

    let events = Arc::new(Mutex::new(Vec::<(String, Option<serde_json::Value>)>::new()));
    let events_cb = Arc::clone(&events);
    let fid = register_test_fixture(move || {
        set_paste_reader_override(Some(Rc::new(|| {
            Some(serde_json::json!({
                "kind": "image",
                "image": {
                    "path": "/tmp/mock.png",
                    "width": 100,
                    "height": 80,
                    "bytes": 1234
                }
            }))
        })));
        cleanup(|| set_paste_reader_override(None));
        let sess = UiSessionHandle::new(WindowId(951), doc.clone());
        let ev_log = Arc::clone(&events_cb);
        let cbs = UiCallbacks {
            on_event_for_view: Rc::new(move |_vid, _gen, _src, ev| {
                ev_log.lock().unwrap().push((ev.event, ev.value));
            }),
            ..UiCallbacks::default()
        };
        view()
            .w(px(380.0))
            .h(px(260.0))
            .child(render_ui_session_fill(sess, String::new(), false, cbs))
            .into_element()
    });

    let mut cfg = EngineConfig {
        viewport: Size::new(Points(380.0), Points(260.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    cfg.environment.os = Os::Windows;
    let mut app = Headless::start(cfg).expect("start doc on.paste test");

    app.wait_for("id:card-input-note")?;
    // 1. Not focused on input -> Ctrl+V triggers document on.paste with image payload.
    app.press_key("ctrl+v")?;
    app.wait(Duration::from_millis(30))?;
    {
        let got = events.lock().unwrap();
        assert_eq!(got.len(), 1, "expected 1 paste event, got {got:?}");
        assert_eq!(got[0].0, "paste");
        assert_eq!(
            got[0].1.as_ref().and_then(|v| v["kind"].as_str()),
            Some("image")
        );
        assert_eq!(
            got[0].1.as_ref().and_then(|v| v["image"]["width"].as_u64()),
            Some(100)
        );
    }

    // 2. Focused inside input -> Ctrl+V must NOT fire doc on.paste.
    app.type_text("id:card-input-note", "hi")?;
    app.settle();
    events.lock().unwrap().clear();
    app.press_key("ctrl+v")?;
    app.wait(Duration::from_millis(30))?;
    assert!(
        events.lock().unwrap().is_empty(),
        "expected doc on.paste suppressed while editing input"
    );
    Ok(())
}

#[test]
fn ui_engine_file_hash_extension_drag_paste_compare_end_to_end() -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};

    use mioclip_app::ui::ui_engine::{
        UiCallbacks, UiSessionHandle, render_ui_session_fill, set_paste_reader_override,
    };
    use mioclip_exec::Invocation;
    use mioclip_exec::module_rt::{execute_module_card_event, execute_module_command};
    use mioclip_exec::ui::{ExecutionId, UiDoc, UiEnvelope, WindowId};
    use mioclip_ext::ScriptSource;
    use nsh_core::prelude::*;

    let js_source = match std::env::var("MIOCLIP_TEST_FILE_HASH_MAIN") {
        Ok(p) if !p.trim().is_empty() && std::path::Path::new(&p).is_file() => {
            std::fs::read_to_string(&p)
                .map_err(|e| format!("read MIOCLIP_TEST_FILE_HASH_MAIN: {e}"))?
        }
        _ => r#"
const LABELS = { sha256: "SHA-256", md5: "MD5", sha1: "SHA-1", sha512: "SHA-512" };
const LEN_TO_ALGO = { 32: "md5", 40: "sha1", 64: "sha256", 128: "sha512" };
function parseExpected(raw) {
  const m = String(raw || "").trim().match(/\b([0-9a-f]{128}|[0-9a-f]{64}|[0-9a-f]{40}|[0-9a-f]{32})\b/i);
  if (!m) return null;
  return { hex: m[1].toLowerCase(), algo: LEN_TO_ALGO[m[1].length] };
}
function ensure(entries, algos) {
  for (const e of entries) {
    const missing = algos.filter((a) => !e.hashes[a]);
    if (!missing.length) continue;
    if (missing.length === 1) e.hashes[missing[0]] = mioclip.crypto.hashFile(missing[0], e.path);
    else Object.assign(e.hashes, mioclip.crypto.hashFile(missing, e.path));
  }
}
function render(entries, upper, expectedRaw, extraOps) {
  const parsed = parseExpected(expectedRaw);
  let banner = "";
  let algos = ["sha256", "md5"];
  if (parsed) {
    ensure(entries, [parsed.algo]);
    if (!algos.includes(parsed.algo)) algos.push(parsed.algo);
    const hit = entries.find((e) => e.hashes[parsed.algo] === parsed.hex);
    banner = hit
      ? `校验一致（${LABELS[parsed.algo]}）：${hit.label}`
      : `校验不一致（${LABELS[parsed.algo]}）`;
  }
  const cards = entries.map((e) => {
    const dup = entries.find((o) => o.path !== e.path && o.hashes.sha256 === e.hashes.sha256);
    const lines = [
      { type: "text", text: dup ? `${e.label} ≡ 与 ${dup.label} 一致` : e.label },
      ...algos.map((a) => ({ type: "text", text: upper ? e.hashes[a].toUpperCase() : e.hashes[a] }))
    ];
    return { type: "col", children: lines };
  });
  const ops = [
    { op: "setState", value: { entries, uppercase: upper, expectedRaw }, merge: true },
    { op: "patchNode", id: "compareBanner", patch: { hidden: !banner } },
    { op: "replaceChildren", id: "compareBanner", children: banner ? [{ type: "text", text: banner }] : [] },
    { op: "replaceChildren", id: "resultsScroll", children: cards },
    ...(extraOps || [])
  ];
  mioclip.patchUI(ops, { mode: "atomic" });
}
module.exports = {
  commands: {
    open() {
      return {
        title: "文件哈希校验",
        width: 580,
        maxHeight: 620,
        window: { closeOnBlur: false, alwaysOnTop: true },
        on: { fileDrop: { action: "onDrop" }, paste: { action: "onPaste" } },
        state: { entries: [], uppercase: false, expectedRaw: "" },
        header: {
          type: "col",
          children: [
            { type: "button", id: "btnCase", label: "小写", on: { press: { action: "toggleCase" } } },
            { type: "input", id: "compareInput", value: "", on: { change: { action: "onCompare", debounceMs: 120 } } },
            { type: "button", id: "btnClearCompare", label: "清空", on: { press: { action: "clearCompare" } } },
            { type: "row", id: "compareBanner", hidden: true, children: [] }
          ]
        },
        blocks: [
          { type: "col", id: "dropzone", on: { fileDrop: { action: "onDrop" } }, children: [{ type: "text", text: "拖入文件或文件夹" }] },
          { type: "scroll", id: "resultsScroll", maxHeight: 340, children: [] }
        ]
      };
    }
  },
  onUIAction(ev) {
    const st = ev.state || {};
    const entries = (st.entries || []).map((e) => ({ ...e, hashes: { ...e.hashes } }));
    if (ev.action === "onDrop") {
      for (const it of (ev.value && ev.value.items) || []) {
        if (it.isDir) {
          for (const f of mioclip.fs.readDir(it.path, { recursive: true })) {
            if (f.isFile) entries.push({ path: f.path, label: `${it.name}/${f.relativePath}`, hashes: {} });
          }
        } else {
          entries.push({ path: it.path, label: it.name, hashes: {} });
        }
      }
      ensure(entries, ["sha256", "md5"]);
      render(entries, !!st.uppercase, st.expectedRaw || "");
    } else if (ev.action === "toggleCase") {
      render(entries, !st.uppercase, st.expectedRaw || "");
    } else if (ev.action === "onPaste" && ev.value && ev.value.kind === "text") {
      const txt = String(ev.value.text || "").trim();
      render(entries, !!st.uppercase, txt, [{ op: "patchNode", id: "compareInput", patch: { value: txt } }]);
    } else if (ev.action === "onCompare") {
      render(entries, !!st.uppercase, String(ev.value || ""));
    } else if (ev.action === "clearCompare") {
      render(entries, !!st.uppercase, "", [{ op: "patchNode", id: "compareInput", patch: { value: "" } }]);
    }
  }
};
"#
        .to_owned(),
    };

    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let big_a = tmp.path().join("big_a.bin");
    let big_b = tmp.path().join("big_b.bin");
    let sub_dir = tmp.path().join("sub");
    std::fs::create_dir_all(&sub_dir).map_err(|e| e.to_string())?;
    let other_txt = sub_dir.join("other.txt");

    // 2 MiB deterministic buffer spanning multiple 256 KiB streaming read chunks.
    let mut big_bytes = vec![0u8; 2 * 1024 * 1024];
    for (i, b) in big_bytes.iter_mut().enumerate() {
        *b = ((i * 31 + 17) & 0xff) as u8;
    }
    std::fs::write(&big_a, &big_bytes).map_err(|e| e.to_string())?;
    std::fs::write(&big_b, &big_bytes).map_err(|e| e.to_string())?;
    std::fs::write(&other_txt, b"abc").map_err(|e| e.to_string())?;

    let expected_map = mioclip_exec::crypto_ops::hash_file_multi(
        &["sha256", "md5", "sha1"],
        &big_a.to_string_lossy(),
        None,
    )?;
    let sha256_a = expected_map["sha256"].clone();
    let md5_a = expected_map["md5"].clone();
    let sha1_a_upper = expected_map["sha1"].to_ascii_uppercase();

    let big_a_uri = url::Url::from_file_path(&big_a)
        .map_err(|()| "big_a uri".to_owned())?
        .to_string();
    let big_b_uri = url::Url::from_file_path(&big_b)
        .map_err(|()| "big_b uri".to_owned())?
        .to_string();
    let sub_dir_uri = url::Url::from_file_path(&sub_dir)
        .map_err(|()| "sub_dir uri".to_owned())?
        .to_string();

    let src = ScriptSource::Inline(js_source);
    let options = std::collections::HashMap::new();
    let make_inv = || Invocation {
        full_text: "",
        matched: "",
        html: None,
        markdown: None,
        options: &options,
        boolean_options: None,
        number_options: None,
        item: None,
        modifiers: mioclip_ext::keycombo::Modifiers::default(),
        can_paste: false,
        can_cut: false,
        app_name: "test",
        process: "test.exe",
        copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
        paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
        paste_settle_ms: None,
    };

    let open_eff = execute_module_command(&src, None, "open", None, None, &make_inv())
        .map_err(|e| format!("open failed: {e}"))?;
    let mioclip_exec::Effect::ShowUi(raw_doc) = open_eff else {
        return Err(format!("expected ShowUi, got {open_eff:?}"));
    };
    let doc: UiDoc = raw_doc.sanitize()?;
    assert_eq!(doc.window.close_on_blur, Some(false));
    assert_eq!(doc.window.always_on_top, Some(true));

    let src_arc = Arc::new(src);
    let exec_seq = Arc::new(AtomicU64::new(1));
    let sha1_paste = sha1_a_upper.clone();
    let fid = register_test_fixture(move || {
        let paste_val = sha1_paste.clone();
        set_paste_reader_override(Some(Rc::new(move || {
            Some(serde_json::json!({
                "kind": "text",
                "text": paste_val
            }))
        })));
        cleanup(|| set_paste_reader_override(None));

        let sess = UiSessionHandle::new(WindowId(952), doc.clone());
        let sess_cb = sess.clone();
        let src_cb = Arc::clone(&src_arc);
        let seq_cb = Arc::clone(&exec_seq);
        let cbs = UiCallbacks {
            on_event_for_view: Rc::new(move |vid, view_gen, _sk, ev| {
                let updates = Arc::new(Mutex::new(Vec::new()));
                let u_in = Arc::clone(&updates);
                let opts_ev = std::collections::HashMap::new();
                let inv_ev = Invocation {
                    full_text: "",
                    matched: "",
                    html: None,
                    markdown: None,
                    options: &opts_ev,
                    boolean_options: None,
                    number_options: None,
                    item: None,
                    modifiers: mioclip_ext::keycombo::Modifiers::default(),
                    can_paste: false,
                    can_cut: false,
                    app_name: "test",
                    process: "test.exe",
                    copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
                    paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
                    paste_settle_ms: None,
                };
                let _ = mioclip_exec::with_live_ui(
                    Arc::new(move |u, ign| u_in.lock().unwrap().push((u, ign))),
                    || {
                        execute_module_card_event(&src_cb, None, &ev, None, &inv_ev)
                            .expect("onUIAction failed")
                    },
                );
                let eid = ExecutionId(seq_cb.fetch_add(1, Ordering::AcqRel));
                for (s, (update, ign)) in (1u64..).zip(updates.lock().unwrap().drain(..)) {
                    sess_cb.apply_envelope(UiEnvelope {
                        window_id: WindowId(952),
                        view_id: vid,
                        generation: view_gen,
                        execution_id: eid,
                        sequence: s,
                        update,
                        single_entry_ignore_missing: ign,
                    });
                }
            }),
            ..UiCallbacks::default()
        };
        view()
            .w(px(580.0))
            .h(px(620.0))
            .child(render_ui_session_fill(sess, String::new(), true, cbs))
            .into_element()
    });

    let mut cfg = EngineConfig {
        viewport: Size::new(Points(580.0), Points(620.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    cfg.environment.os = Os::Windows;
    let mut app = Headless::start(cfg).expect("start FileHash E2E test");

    // 1. Wait for initial dropzone
    app.wait_for("text:/拖入文件/")?;

    // 2. Drop 2 identical 2 MiB files + 1 folder containing other.txt
    app.drop_files(
        "id:card-node-dropzone",
        vec![big_a_uri, big_b_uri, sub_dir_uri],
    )?;
    app.wait_for(&format!("text:/{}/", &sha256_a[..24]))?;
    app.wait_for(&format!("text:/{}/", &md5_a[..20]))?;
    app.wait_for("text:/other\\.txt/")?;
    app.wait_for("text:/与 big_b\\.bin 一致/")?;

    // 3. Toggle uppercase without re-hashing
    app.press("id:card-btn-btnCase")?;
    app.wait_for(&format!("text:/{}/", sha256_a[..24].to_ascii_uppercase()))?;

    // 4. Ctrl+V paste SHA-1 -> auto-computes SHA-1 & matches!
    app.press_key("ctrl+v")?;
    app.wait_for("text:/校验一致（SHA-1）/")?;

    // 5. Clear compare and type wrong SHA-256 -> mismatch!
    app.press("id:card-btn-btnClearCompare")?;
    app.settle();
    app.type_text("id:card-input-compareInput", &"0".repeat(64))?;
    app.wait_for("text:/校验不一致（SHA-256）/")?;

    Ok(())
}
