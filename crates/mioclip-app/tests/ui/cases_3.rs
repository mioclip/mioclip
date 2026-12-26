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
fn result_card_input_types_max_length_shared_actions_and_debounce() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_card};
    use mioclip_app::ui::ui_engine::CardCallbacks;
    use mioclip_exec::card::{CardEventPayload, ResultCardDoc};
    use nsh_core::prelude::*;

    let raw_doc = serde_json::json!({
        "title": "Input Demo",
        "width": 440,
        "maxHeight": 320,
        "actions": {
            "doSearch": { "action": "search", "payload": { "from": "shared" } },
            "copyQuery": { "copy": "{{values.query}}" }
        },
        "blocks": [
            {
                "type": "row",
                "gap": "xs",
                "children": [
                    {
                        "type": "input",
                        "id": "query",
                        "value": "",
                        "placeholder": "关键词",
                        "maxLength": 8,
                        "on": {
                            "submit": "doSearch",
                            "change": { "action": "live", "debounceMs": 40 }
                        }
                    },
                    {
                        "type": "button",
                        "id": "go",
                        "label": "搜索",
                        "variant": "primary",
                        "on": { "press": "doSearch" }
                    },
                    {
                        "type": "button",
                        "id": "copy_q",
                        "label": "复制",
                        "variant": "secondary",
                        "on": { "press": "copyQuery" }
                    }
                ]
            },
            {
                "type": "input",
                "id": "amount",
                "value": "",
                "placeholder": "数量",
                "inputType": "integer",
                "maxLength": 4
            }
        ]
    });
    let doc = serde_json::from_value::<ResultCardDoc>(raw_doc)
        .unwrap()
        .sanitize()
        .expect("sanitize input card");
    let copied = Arc::new(Mutex::new(Vec::<String>::new()));
    let events = Arc::new(Mutex::new(Vec::<CardEventPayload>::new()));
    let copied_cb = Arc::clone(&copied);
    let events_cb = Arc::clone(&events);

    let fixture_id = register_test_fixture(move || {
        mioclip_app::i18n::set_language(1);
        let doc_sig = signal(doc.clone());
        let state = ResultBubbleState {
            x: 100.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "init".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 99,
            window: Default::default(),
            card: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let cp = Arc::clone(&copied_cb);
        let ev = Arc::clone(&events_cb);
        let cbs = CardCallbacks {
            on_copy: Rc::new(move |t| cp.lock().unwrap().push(t)),
            on_paste: Rc::new(|_| {}),
            on_speak: Rc::new(|_, _| {}),
            on_audio: Rc::new(|_| {}),
            on_open_url: Rc::new(|_| {}),
            on_event: Rc::new(move |payload| ev.lock().unwrap().push(payload)),
            ..Default::default()
        };
        view()
            .p(px(16.0))
            .w(px(640.0))
            .h(px(480.0))
            .child(result_bubble_with_card(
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

    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: fixture_id }
    })))
    .expect("start input card headless app");

    app.wait_for("id:card-input-query")?;

    // 1. Typing over maxLength clamps to 8 chars and fires debounced change event.
    app.type_text("id:card-input-query", "abcdefghijk")?;
    app.wait(Duration::from_millis(90))?;
    assert_eq!(
        app.screen().input_field_text("id:card-input-query")?,
        Some("abcdefgh")
    );
    {
        let evs = events.lock().unwrap();
        let chg = evs
            .iter()
            .find(|e| e.event == "change" && e.id == "query")
            .expect("debounced change event");
        assert_eq!(chg.action.as_deref(), Some("live"));
        assert_eq!(chg.value, Some(serde_json::json!("abcdefgh")));
    }

    // 2. Integer input filters non-digits and enforces maxLength 4.
    app.type_text("id:card-input-amount", "12ab")?;
    app.wait(Duration::from_millis(20))?;
    assert_eq!(
        app.screen().input_field_text("id:card-input-amount")?,
        Some("12")
    );
    app.type_text("id:card-input-amount", "3456")?;
    app.wait(Duration::from_millis(20))?;
    assert_eq!(
        app.screen().input_field_text("id:card-input-amount")?,
        Some("1234")
    );

    // 3. Shared named action with {{values.query}} interpolation copies live value without JS.
    app.press("id:card-btn-copy_q")?;
    app.wait(Duration::from_millis(20))?;
    assert_eq!(copied.lock().unwrap().as_slice(), &["abcdefgh".to_owned()]);

    // 4. Button press and input Enter submit both resolve the exact same named action "doSearch".
    app.press("id:card-btn-go")?;
    app.submit("id:card-input-query")?;
    app.wait(Duration::from_millis(30))?;
    let evs = events.lock().unwrap();
    let searches: Vec<_> = evs
        .iter()
        .filter(|e| e.action.as_deref() == Some("search"))
        .collect();
    assert_eq!(searches.len(), 2);
    assert_eq!(searches[0].event, "press");
    assert_eq!(searches[1].event, "submit");
    for s in searches {
        assert_eq!(s.payload, Some(serde_json::json!({ "from": "shared" })));
        assert_eq!(s.values.get("query"), Some(&serde_json::json!("abcdefgh")));
        assert_eq!(s.values.get("amount"), Some(&serde_json::json!("1234")));
    }
    Ok(())
}

#[test]
fn audit_result_bubble_layout_overflow_and_light_dark_contrast() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_card};
    use mioclip_app::ui::theme::apply_appearance;
    use mioclip_app::ui::ui_engine::CardCallbacks;
    use mioclip_exec::card::ResultCardDoc;
    use nsh_core::prelude::*;

    fn rgba_luminance(rgba: u32) -> f32 {
        let r = ((rgba >> 24) & 0xFF) as f32 / 255.0;
        let g = ((rgba >> 16) & 0xFF) as f32 / 255.0;
        let b = ((rgba >> 8) & 0xFF) as f32 / 255.0;
        let lin = |c: f32| {
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }

    fn contrast_ratio(c1: u32, c2: u32) -> f32 {
        let l1 = rgba_luminance(c1);
        let l2 = rgba_luminance(c2);
        let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    let long_unwrapped = "https://example.com/".to_owned() + &"a".repeat(180);
    let raw_doc = serde_json::json!({
        "title": "STranslate Audit",
        "source": "hello world",
        "width": 440,
        "maxHeight": 520,
        "frameless": true,
        "styles": {
            "badge": { "bg": "#007AFF", "color": "#FFFFFF", "radius": 6, "padding": [2, 6], "fontSize": 11 }
        },
        "header": {
            "type": "row",
            "id": "hdr_row",
            "gap": "xs",
            "wrap": true,
            "children": [
                {
                    "type": "select",
                    "id": "from",
                    "value": "auto",
                    "options": [
                        { "label": "自动检测", "value": "auto" },
                        { "label": "English", "value": "en" }
                    ]
                },
                { "type": "text", "id": "arrow", "text": "→", "tone": "muted" },
                {
                    "type": "select",
                    "id": "to",
                    "value": "zh-CN",
                    "options": [
                        { "label": "中文(简体)", "value": "zh-CN" },
                        { "label": "日本語", "value": "ja" }
                    ]
                },
                { "type": "toggle", "id": "auto_speak", "label": "朗读", "checked": true, "variant": "pill" },
                { "type": "button", "id": "hdr_speak", "icon": "volume-2", "variant": "ghost" },
                { "type": "button", "id": "hdr_copy", "icon": "copy", "variant": "ghost" }
            ]
        },
        "blocks": [
            {
                "type": "group",
                "id": "bilibili",
                "title": "Bilibili",
                "collapsible": true,
                "children": [
                    { "type": "text", "id": "bili_txt", "text": "你好世界" }
                ]
            },
            {
                "type": "group",
                "id": "deepl",
                "title": "DeepL",
                "status": "error",
                "collapsible": true,
                "children": [
                    { "type": "text", "text": "凭证无效", "tone": "danger" },
                    {
                        "type": "row",
                        "gap": "xs",
                        "children": [
                            { "type": "button", "id": "btn_primary", "label": "主要", "variant": "primary" },
                            { "type": "button", "id": "btn_secondary", "label": "次要", "variant": "secondary" },
                            { "type": "button", "id": "btn_danger", "label": "危险", "variant": "danger" }
                        ]
                    }
                ]
            },
            {
                "type": "group",
                "id": "youdao",
                "title": "Youdao",
                "collapsible": true,
                "children": [
                    { "type": "text", "id": "youdao_long", "text": long_unwrapped }
                ]
            },
            { "type": "divider" },
            {
                "type": "canvas",
                "id": "canvas_badge",
                "height": 34,
                "children": [
                    { "type": "text", "id": "badge_pro", "text": "PRO", "rect": { "x": 4, "y": 4 }, "style": "badge" }
                ]
            },
            {
                "type": "col",
                "id": "input_col",
                "gap": "xs",
                "children": [
                    { "type": "text", "text": "备注" },
                    { "type": "input", "id": "col_input", "value": "", "placeholder": "输入备注..." }
                ]
            }
        ]
    });
    let doc = serde_json::from_value::<ResultCardDoc>(raw_doc)
        .unwrap()
        .sanitize()
        .expect("sanitize audit card");

    let mut issues = Vec::<String>::new();

    for (mode_name, appearance) in [("light", 2u8), ("dark", 1u8)] {
        let doc_mode = doc.clone();
        let fixture_id = register_test_fixture(move || {
            apply_appearance(0, appearance, "window", "blue");
            let doc_sig = signal(doc_mode.clone());
            let state = ResultBubbleState {
                x: 100.0,
                y: 80.0,
                rev: 1,
                place: BarPlace::Below,
                text: "hello world".into(),
                ok: true,
                pastable: false,
                large: false,
                preview: true,
                image_svg: None,
                image_data_uri: None,
                image_file_path: None,
                image_size: None,
                bubble_id: 101,
                window: Default::default(),
                card: Some(doc_mode.clone()),
                work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
            };
            let cbs = CardCallbacks {
                on_copy: Rc::new(|_| {}),
                on_paste: Rc::new(|_| {}),
                on_speak: Rc::new(|_, _| {}),
                on_audio: Rc::new(|_| {}),
                on_open_url: Rc::new(|_| {}),
                ..Default::default()
            };
            view()
                .p(px(16.0))
                .w(px(640.0))
                .h(px(640.0))
                .child(result_bubble_with_card(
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

        let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
            TestHostProps { id: fixture_id }
        })))
        .expect("start audit card app");

        app.wait_for("id:result-bubble")?;
        app.wait_for("id:card-input-col_input")?;
        app.wait(Duration::from_millis(20))?;

        let screen = app.screen();
        let bubble = screen
            .layout("id:result-bubble")?
            .ok_or("missing result-bubble")?;
        let bx0 = bubble.bounds.origin.x.0;
        let bx1 = bx0 + bubble.bounds.size.width.0;
        let by0 = bubble.bounds.origin.y.0;
        let by1 = by0 + bubble.bounds.size.height.0;

        println!(
            "AUDIT_CARD[{mode_name}] bubble=({bx0:.1},{by0:.1})..({bx1:.1},{by1:.1}) w={:.1} h={:.1}",
            bubble.bounds.size.width.0, bubble.bounds.size.height.0
        );
        let bh = by1 - by0;
        if bh < 200.0 || bh > 521.0 {
            issues.push(format!(
                "[{mode_name}] result-bubble height out of range: {bh:.1} (expected 200..=520)"
            ));
        }

        let all_ids = [
            "card-select-from",
            "card-node-arrow",
            "card-select-to",
            "card-toggle-auto_speak",
            "card-btn-hdr_speak",
            "card-btn-hdr_copy",
            "card-section-bilibili",
            "card-section-deepl",
            "card-btn-btn_primary",
            "card-btn-btn_secondary",
            "card-btn-btn_danger",
            "card-section-youdao",
            "card-node-youdao_long",
            "card-node-canvas_badge",
            "card-node-badge_pro",
            "card-input-col_input",
        ];
        for id in all_ids {
            let sel = format!("id:{id}");
            let Some(layout) = screen.layout(&sel)? else {
                issues.push(format!("[{mode_name}] missing layout for {id}"));
                continue;
            };
            let x0 = layout.bounds.origin.x.0;
            let x1 = x0 + layout.bounds.size.width.0;
            let y0 = layout.bounds.origin.y.0;
            let y1 = y0 + layout.bounds.size.height.0;
            if layout.hidden {
                issues.push(format!("[{mode_name}] {id} is hidden"));
            }
            if x0 < bx0 - 1.0 || x1 > bx1 + 1.0 {
                issues.push(format!(
                    "[{mode_name}] {id} horizontal overflow: [{x0:.1}..{x1:.1}] outside bubble [{bx0:.1}..{bx1:.1}]"
                ));
            }
            if id == "card-input-col_input" {
                let h = y1 - y0;
                println!(
                    "AUDIT_CARD[{mode_name}] col_input h={h:.1} w={:.1}",
                    x1 - x0
                );
                if h > 42.0 {
                    issues.push(format!(
                        "[{mode_name}] card-input-col_input stretched vertically: h={h:.1}pt (> 42.0pt)"
                    ));
                }
            }
        }

        // Check same-row horizontal overlap inside header row.
        let hdr_ids = [
            "card-select-from",
            "card-node-arrow",
            "card-select-to",
            "card-toggle-auto_speak",
            "card-btn-hdr_speak",
            "card-btn-hdr_copy",
        ];
        let mut hdr_rects = Vec::new();
        for id in hdr_ids {
            if let Some(l) = screen.layout(&format!("id:{id}"))? {
                hdr_rects.push((
                    id,
                    l.bounds.origin.x.0,
                    l.bounds.origin.x.0 + l.bounds.size.width.0,
                    l.bounds.origin.y.0,
                    l.bounds.origin.y.0 + l.bounds.size.height.0,
                ));
            }
        }
        for i in 0..hdr_rects.len() {
            for j in (i + 1)..hdr_rects.len() {
                let (a, ax0, ax1, ay0, ay1) = hdr_rects[i];
                let (b, bx0_, bx1_, by0_, by1_) = hdr_rects[j];
                let same_row = (ay0 - by0_).abs() < 4.0 || (ay1 - by1_).abs() < 4.0;
                let horiz_overlap = ax0 < bx1_ - 0.5 && bx0_ < ax1 - 0.5;
                if same_row && horiz_overlap {
                    issues.push(format!(
                        "[{mode_name}] header overlap {a}[{ax0:.1}..{ax1:.1}, y={ay0:.1}] vs {b}[{bx0_:.1}..{bx1_:.1}, y={by0_:.1}]"
                    ));
                }
            }
        }

        // Hover secondary/primary/danger/pill toggle and inspect computed background styles.
        let _ = screen;
        for ctrl in [
            "id:card-btn-btn_primary",
            "id:card-btn-btn_secondary",
            "id:card-btn-btn_danger",
            "id:card-toggle-auto_speak",
        ] {
            let before = app
                .screen()
                .view_style(ctrl)?
                .and_then(|s| s.background_color);
            app.hover(ctrl)?;
            app.wait(Duration::from_millis(20))?;
            let after_screen = app.screen();
            let after = after_screen
                .view_style(ctrl)?
                .and_then(|s| s.background_color);
            let bg = after.or(before);
            println!(
                "AUDIT_CONTRAST[{mode_name}] {ctrl} before_bg={before:#x?} after_hover_bg={after:#x?}"
            );
            if let Some(bg_rgba) = bg {
                let alpha = bg_rgba & 0xFF;
                if alpha >= 0xC0 {
                    // Check pure-white text buttons against solid background.
                    if ctrl.contains("primary")
                        || ctrl.contains("danger")
                        || ctrl.contains("auto_speak")
                    {
                        let ratio = contrast_ratio(bg_rgba, 0xFFFF_FFFF);
                        println!("AUDIT_CONTRAST[{mode_name}] {ctrl} vs white ratio={ratio:.2}");
                        if ratio < 3.0 {
                            issues.push(format!(
                                "[{mode_name}] low contrast on {ctrl}: bg={bg_rgba:#010x} vs white ratio={ratio:.2}"
                            ));
                        }
                    }
                    // On secondary light button, ensure not blending into white text.
                    if mode_name == "light" && ctrl.contains("secondary") {
                        let ratio = contrast_ratio(bg_rgba, 0x1D1D_1FFF);
                        if ratio < 4.5 {
                            issues.push(format!(
                                "[{mode_name}] low contrast on {ctrl}: bg={bg_rgba:#010x} vs dark text ratio={ratio:.2}"
                            ));
                        }
                    }
                }
            } else {
                issues.push(format!("[{mode_name}] missing background_color on {ctrl}"));
            }
        }
    }

    // Markdown bubble overflow check at normal (1920x1080) and tiny (800x260) work_area.
    let md_body = format!(
        "# Audit\n\nhttps://example.com/{}\n\n```rust\nlet very_long_line = \"{}\";\n```\n\n{}",
        "x".repeat(200),
        "y".repeat(160),
        (0..40)
            .map(|i| format!("- Item {i}: some markdown text"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    for (case_name, wa, max_w, max_h) in [
        ("normal_1080p", [0.0f32, 0.0, 1920.0, 1080.0], 520.0, 440.0),
        ("tiny_260h", [0.0f32, 0.0, 800.0, 260.0], 520.0, 220.0),
    ] {
        let md_text = md_body.clone();
        let fixture_id = register_test_fixture(move || {
            mioclip_app::i18n::set_language(0);
            let state = ResultBubbleState {
                x: 100.0,
                y: 80.0,
                rev: 1,
                place: BarPlace::Below,
                text: md_text.clone(),
                ok: true,
                pastable: true,
                large: false,
                preview: true,
                image_svg: None,
                image_data_uri: None,
                image_file_path: None,
                image_size: None,
                bubble_id: 202,
                window: mioclip_exec::BubbleWindowOpts {
                    show_pin: Some(true),
                    ..Default::default()
                },
                card: None,
                work_area: Some(wa),
            };
            view()
                .p(px(16.0))
                .w(px(760.0))
                .h(px(640.0))
                .child(mioclip_app::ui::action_bar::result_bubble(
                    state,
                    |_| {},
                    |_| {},
                    |_| {},
                    || {},
                    None,
                ))
                .into_element()
        });
        let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
            TestHostProps { id: fixture_id }
        })))
        .expect("start md bubble app");

        app.wait_for("id:result-bubble")?;
        app.wait_for("id:result-markdown-view")?;
        let screen = app.screen();
        let bubble = screen
            .layout("id:result-bubble")?
            .ok_or("missing md result-bubble")?;
        let bw = bubble.bounds.size.width.0;
        let bh = bubble.bounds.size.height.0;
        let bx0 = bubble.bounds.origin.x.0;
        let bx1 = bx0 + bw;
        let md_node = screen
            .layout("id:result-markdown-view")?
            .ok_or("missing result-markdown-view")?;
        println!(
            "AUDIT_MD[{case_name}] bubble=({bw:.1}x{bh:.1}) md_w={:.1} md_y={:.1}",
            md_node.bounds.size.width.0, md_node.bounds.origin.y.0
        );
        if bw > max_w + 1.0 {
            issues.push(format!("[md:{case_name}] bubble width {bw:.1} > {max_w}"));
        }
        if bh > max_h + 1.0 {
            issues.push(format!("[md:{case_name}] bubble height {bh:.1} > {max_h}"));
        }
        let min_h = max_h - 40.0;
        if bh < min_h {
            issues.push(format!(
                "[md:{case_name}] bubble collapsed: height {bh:.1} < {min_h:.1}"
            ));
        }
        let top_ids = [
            "result-paste-btn",
            "result-copy-btn",
            "result-pin-btn",
            "result-close-btn",
        ];
        let mut prev_right = bx0;
        for id in top_ids {
            let btn = screen
                .layout(&format!("id:{id}"))?
                .ok_or_else(|| format!("missing {id}"))?;
            let x0 = btn.bounds.origin.x.0;
            let x1 = x0 + btn.bounds.size.width.0;
            let y0 = btn.bounds.origin.y.0;
            if x0 < bx0 - 0.5 || x1 > bx1 + 0.5 {
                issues.push(format!(
                    "[md:{case_name}] {id} escaped bubble x: [{x0:.1}..{x1:.1}] vs [{bx0:.1}..{bx1:.1}]"
                ));
            }
            if x0 < prev_right - 0.5 {
                issues.push(format!(
                    "[md:{case_name}] {id} overlaps previous button ({x0:.1} < {prev_right:.1})"
                ));
            }
            if y0 >= md_node.bounds.origin.y.0 {
                issues.push(format!(
                    "[md:{case_name}] {id} not above markdown view ({y0:.1} >= {:.1})",
                    md_node.bounds.origin.y.0
                ));
            }
            prev_right = x1;
        }
    }

    assert!(
        issues.is_empty(),
        "AUDIT_LAYOUT_ISSUES ({}):\n{}",
        issues.len(),
        issues.join("\n")
    );
    Ok(())
}

#[test]
fn audit_result_card_anomalies_focus_preservation_and_perf() -> Result<(), String> {
    use std::time::Instant;

    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_card};
    use mioclip_app::ui::ui_engine::CardCallbacks;
    use mioclip_exec::card::{CardNodePatch, ResultCardDoc};
    use nsh_core::prelude::*;

    // 1. Fault tolerance: empty blocks, empty select options, malicious SVG, unknown action/style.
    let bad_doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
        "title": "Fault Test",
        "blocks": []
    }))
    .unwrap()
    .sanitize()
    .expect("sanitize empty blocks");
    let anomaly_doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
        "title": "Anomaly Test",
        "blocks": [
            { "type": "select", "id": "empty_sel", "value": "", "options": [], "style": "missing_style" },
            { "type": "icon", "id": "bad_icon", "name": "<svg><script>alert(1)</script></svg>" },
            { "type": "image", "id": "bad_img", "src": "<svg><script>alert(1)</script></svg>" },
            {
                "type": "button",
                "id": "bad_btn",
                "label": "危险按钮",
                "icon": "<svg><script>alert(1)</script></svg>",
                "style": "missing_style",
                "on": { "press": "missing_action" }
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .expect("sanitize anomaly doc");
    for (name, d) in [("empty_blocks", bad_doc), ("anomalies", anomaly_doc)] {
        let fid = register_test_fixture(move || {
            let doc_sig = signal(d.clone());
            let state = ResultBubbleState {
                x: 80.0,
                y: 80.0,
                rev: 1,
                place: BarPlace::Below,
                text: "".into(),
                ok: true,
                pastable: false,
                large: false,
                preview: true,
                image_svg: None,
                image_data_uri: None,
                image_file_path: None,
                image_size: None,
                bubble_id: 300,
                window: Default::default(),
                card: Some(d.clone()),
                work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
            };
            let cbs = CardCallbacks {
                on_copy: Rc::new(|_| {}),
                on_paste: Rc::new(|_| {}),
                on_speak: Rc::new(|_, _| {}),
                on_audio: Rc::new(|_| {}),
                on_open_url: Rc::new(|_| {}),
                ..Default::default()
            };
            view()
                .p(px(16.0))
                .w(px(520.0))
                .h(px(400.0))
                .child(result_bubble_with_card(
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
        let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
            TestHostProps { id: fid }
        })))
        .expect("start anomaly app");
        app.wait_for("id:result-bubble")?;
        if name == "anomalies" {
            app.press("id:card-btn-bad_btn")?;
            app.wait(Duration::from_millis(20))?;
            // Press empty select should not panic either.
            let _ = app.press("id:card-select-empty_sel");
            app.wait(Duration::from_millis(20))?;
        }
    }
    println!("AUDIT_ANOMALIES ok");

    // 2. Live patchUI isolation: header Input text + focus + collapsed sibling Card preserved.
    let iso_doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
        "title": "Isolation",
        "width": 440,
        "maxHeight": 460,
        "header": {
            "type": "row",
            "gap": "xs",
            "children": [
                { "type": "input", "id": "q", "value": "", "placeholder": "search" },
                { "type": "button", "id": "patch_b1", "label": "更新B1", "action": "patch_b1" }
            ]
        },
        "blocks": [
            {
                "type": "group",
                "id": "b0",
                "title": "Card B0",
                "collapsible": true,
                "children": [{ "type": "text", "text": "B0 内容" }]
            },
            {
                "type": "group",
                "id": "b1",
                "title": "Card B1",
                "collapsible": true,
                "children": [{ "type": "text", "text": "B1 初始" }]
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .expect("sanitize isolation doc");

    let patch_tx: Arc<Mutex<Option<async_channel::Sender<CardNodePatch>>>> =
        Arc::new(Mutex::new(None));
    let patch_tx_setup = Arc::clone(&patch_tx);
    let iso_fid = register_test_fixture(move || {
        let doc_sig = signal(iso_doc.clone());
        let (tx, rx) = async_channel::unbounded::<CardNodePatch>();
        *patch_tx_setup.lock().unwrap() = Some(tx);
        spawn(async move {
            while let Ok(patch) = rx.recv().await {
                if let Some(mut d) = untracked(|| doc_sig.try_get()) {
                    let _ = d.apply_patch("b1", patch);
                    let _ = doc_sig.try_set(d);
                }
            }
        });
        let state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "iso".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 301,
            window: Default::default(),
            card: Some(iso_doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let cbs = CardCallbacks {
            on_copy: Rc::new(|_| {}),
            on_paste: Rc::new(|_| {}),
            on_speak: Rc::new(|_, _| {}),
            on_audio: Rc::new(|_| {}),
            on_open_url: Rc::new(|_| {}),
            ..Default::default()
        };
        view()
            .p(px(16.0))
            .w(px(560.0))
            .h(px(520.0))
            .child(result_bubble_with_card(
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
    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: iso_fid }
    })))
    .expect("start iso app");
    app.wait_for("id:card-input-q")?;
    app.type_text("id:card-input-q", "hello")?;
    app.press("id:card-section-toggle-b0")?;
    app.wait_for_gone("text:/B0 内容/", Duration::from_secs(1))?;

    let b1_patch: CardNodePatch = serde_json::from_value(serde_json::json!({
        "status": "ok",
        "children": [{ "type": "text", "text": "B1 已更新" }]
    }))
    .unwrap();
    patch_tx
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .try_send(b1_patch)
        .unwrap();
    app.wait_for("text:/B1 已更新/")?;

    assert_eq!(
        app.screen().input_field_text("id:card-input-q")?,
        Some("hello"),
        "Input text in header should survive sibling card patch"
    );
    assert!(
        !app.screen().shows("B0 内容"),
        "Collapsed sibling card B0 should stay collapsed after B1 patch"
    );
    // Record header node id identity before/after patch to verify no remount.
    let q_id_before = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("card-input-q"))
        .map(|n| n.id);
    let b1_patch_2: CardNodePatch = serde_json::from_value(serde_json::json!({
        "status": "ok",
        "children": [{ "type": "text", "text": "B1 第二次更新" }]
    }))
    .unwrap();
    patch_tx
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .try_send(b1_patch_2)
        .unwrap();
    app.wait_for("text:/B1 第二次更新/")?;
    let q_id_after = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some("card-input-q"))
        .map(|n| n.id);
    println!("AUDIT_ISOLATION header_input_node_id before={q_id_before:?} after={q_id_after:?}");
    assert_eq!(
        q_id_before, q_id_after,
        "Header input node was remounted by patching sibling card b1!"
    );

    // 3. Performance benchmark: 8 collapsible Card sections (~110 nodes + Markdown each), 30 sequential patchUI updates.
    let sections: Vec<serde_json::Value> = (0..8)
        .map(|i| {
            serde_json::json!({
                "type": "group",
                "id": format!("card_{i}"),
                "title": format!("Engine {i}"),
                "collapsible": true,
                "children": [
                    { "type": "markdown", "text": format!("### Result {i}\n- **Line 1** for `engine_{i}`\n- Line 2 translation sample\n- Line 3 example sentence") },
                    { "type": "divider" },
                    {
                        "type": "row",
                        "gap": "xs",
                        "children": [
                            { "type": "text", "text": format!("ms: {}", 100 + i * 15), "tone": "muted", "size": "xs" },
                            { "type": "spacer" },
                            { "type": "button", "id": format!("spk_{i}"), "icon": "volume-2", "variant": "ghost" },
                            { "type": "button", "id": format!("cp_{i}"), "icon": "copy", "variant": "ghost" },
                            { "type": "button", "id": format!("rt_{i}"), "label": "Retry", "variant": "secondary" },
                            { "type": "icon", "name": "sparkles", "size": 12.0 }
                        ]
                    },
                    {
                        "type": "row",
                        "gap": "xs",
                        "children": [
                            { "type": "text", "text": "Tag:", "size": "xs", "tone": "muted" },
                            { "type": "text", "text": "fast", "size": "xs" },
                            { "type": "text", "text": "cached", "size": "xs" },
                            { "type": "text", "text": "v2", "size": "xs" }
                        ]
                    }
                ]
            })
        })
        .collect();
    let heavy_doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
        "title": "Perf Bench",
        "width": 460,
        "maxHeight": 600,
        "frameless": true,
        "header": {
            "type": "row",
            "gap": "xs",
            "children": [
                { "type": "input", "id": "perf_q", "value": "benchmark", "placeholder": "filter" },
                { "type": "button", "id": "perf_go", "label": "Go", "variant": "primary" }
            ]
        },
        "blocks": sections
    }))
    .unwrap()
    .sanitize()
    .expect("sanitize heavy doc");

    let perf_tx: Arc<Mutex<Option<async_channel::Sender<CardNodePatch>>>> =
        Arc::new(Mutex::new(None));
    let perf_tx_setup = Arc::clone(&perf_tx);
    let t_mount = Instant::now();
    let perf_fid = register_test_fixture(move || {
        let doc_sig = signal(heavy_doc.clone());
        let (tx, rx) = async_channel::unbounded::<CardNodePatch>();
        *perf_tx_setup.lock().unwrap() = Some(tx);
        spawn(async move {
            while let Ok(patch) = rx.recv().await {
                if let Some(mut d) = untracked(|| doc_sig.try_get()) {
                    let _ = d.apply_patch("card_3", patch);
                    let _ = doc_sig.try_set(d);
                }
            }
        });
        let state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "bench".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 302,
            window: Default::default(),
            card: Some(heavy_doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let cbs = CardCallbacks {
            on_copy: Rc::new(|_| {}),
            on_paste: Rc::new(|_| {}),
            on_speak: Rc::new(|_, _| {}),
            on_audio: Rc::new(|_| {}),
            on_open_url: Rc::new(|_| {}),
            ..Default::default()
        };
        view()
            .p(px(16.0))
            .w(px(640.0))
            .h(px(680.0))
            .child(result_bubble_with_card(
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
    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: perf_fid }
    })))
    .expect("start perf app");
    app.wait_for("id:card-section-card_7")?;
    let mount_ms = t_mount.elapsed().as_secs_f64() * 1000.0;
    let node_count = app.screen().layout_nodes().len();

    let t_patch = Instant::now();
    let tx = perf_tx.lock().unwrap().clone().unwrap();
    for step in 1..=30u32 {
        let patch: CardNodePatch = serde_json::from_value(serde_json::json!({
            "status": if step == 30 { "ok" } else { "loading" },
            "children": [
                { "type": "markdown", "text": format!("### Result 3 (step {step})\n- Streaming token **#{step}**") }
            ]
        }))
        .unwrap();
        tx.try_send(patch).unwrap();
        app.wait_for(&format!("text:/step {step}/"))?;
    }
    let patch_total_ms = t_patch.elapsed().as_secs_f64() * 1000.0;
    let patch_avg_ms = patch_total_ms / 30.0;

    println!(
        "AUDIT_PERF nodes={node_count} mount_ms={mount_ms:.2} patch30_total_ms={patch_total_ms:.2} patch_avg_ms={patch_avg_ms:.2}"
    );
    assert!(
        patch_total_ms < 2000.0,
        "30x patchUI too slow: {patch_total_ms:.2}ms"
    );
    Ok(())
}

#[test]
fn result_bubble_window_opts_hide_copy_pin_but_always_keep_close() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{
        BarPlace, ResultBubbleState, result_bubble, result_bubble_with_card,
    };
    use mioclip_app::ui::ui_engine::CardCallbacks;
    use mioclip_exec::{BubbleWindowOpts, card::ResultCardDoc};
    use nsh_core::prelude::*;

    let hide_opts = BubbleWindowOpts {
        show_copy: Some(false),
        show_pin: Some(false),
        ..Default::default()
    };
    let closed_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let closed_txt = Arc::clone(&closed_count);
    let closed_card = Arc::clone(&closed_count);

    let fid = register_test_fixture(move || {
        mioclip_app::i18n::set_language(0);
        let txt_state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "# Note\n\nBody text".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 401,
            window: hide_opts,
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let card_doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
            "title": "Hidden Controls",
            "window": {
                "showCopy": false,
                "showPin": false
            },
            "blocks": [{ "type": "text", "text": "Hello Card" }]
        }))
        .unwrap()
        .sanitize()
        .unwrap();
        let doc_sig = signal(card_doc.clone());
        let card_state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 2,
            place: BarPlace::Below,
            text: "Hello Card".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 402,
            window: card_doc.window.clone(),
            card: Some(card_doc),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let c1 = Arc::clone(&closed_txt);
        let c2 = Arc::clone(&closed_card);
        let default_state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 3,
            place: BarPlace::Below,
            text: "# Default\n\nPin should be off".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 403,
            window: BubbleWindowOpts::default(),
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        view()
            .p(px(16.0))
            .w(px(640.0))
            .h(px(640.0))
            .gap(px(16.0))
            .child(view().test_id("default-wrap").child(result_bubble(
                default_state,
                |_| {},
                |_| {},
                |_| {},
                || {},
                None,
            )))
            .child(view().test_id("txt-wrap").child(result_bubble(
                txt_state,
                |_| {},
                |_| {},
                |_| {},
                move || {
                    c1.fetch_add(1, Ordering::AcqRel);
                },
                None,
            )))
            .child(view().test_id("card-wrap").child(result_bubble_with_card(
                card_state,
                Some(doc_sig),
                Some(CardCallbacks::default()),
                |_| {},
                |_| {},
                |_| {},
                move || {
                    c2.fetch_add(1, Ordering::AcqRel);
                },
                None,
            )))
            .into_element()
    });

    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: fid }
    })))
    .expect("start window opts app");

    app.wait_for("id:default-wrap >> id:result-copy-btn")?;
    app.wait_for("id:default-wrap >> id:result-close-btn")?;
    assert!(
        !app.screen()
            .matches("id:default-wrap >> id:result-pin-btn")?,
        "showPin should default to false on transient bubbles"
    );

    app.wait_for("id:txt-wrap >> id:result-close-btn")?;
    app.wait_for("id:card-wrap >> id:result-close-btn")?;
    assert!(!app.screen().matches("id:txt-wrap >> id:result-copy-btn")?);
    assert!(!app.screen().matches("id:txt-wrap >> id:result-pin-btn")?);
    assert!(!app.screen().matches("id:card-wrap >> id:result-copy-btn")?);
    assert!(!app.screen().matches("id:card-wrap >> id:result-pin-btn")?);

    app.press("id:txt-wrap >> id:result-close-btn")?;
    app.press("id:card-wrap >> id:result-close-btn")?;
    assert_eq!(closed_count.load(Ordering::Acquire), 2);
    Ok(())
}

#[test]
fn detached_bubble_toggles_always_on_top_and_card_window_actions() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{
        BarPlace, ResultBubbleState, pinned_card_bubble, pinned_result_bubble,
    };
    use mioclip_app::ui::ui_engine::CardCallbacks;
    use mioclip_exec::{BubbleWindowOpts, card::ResultCardDoc};
    use nsh_core::prelude::*;

    let counts = Arc::new(Mutex::new((0usize, 0usize, 0usize, 0usize))); // (detach, pin, close, win_close)
    let c_detach = Arc::clone(&counts);
    let c_pin = Arc::clone(&counts);
    let c_close = Arc::clone(&counts);
    let c_win_close = Arc::clone(&counts);

    let fid = register_test_fixture(move || {
        mioclip_app::i18n::set_language(0);
        let fb_txt = signal(None::<SharedString>);
        let top_txt = signal(false);
        let txt_state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "# Detached Note\n\nStill visible".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 501,
            window: BubbleWindowOpts {
                close_on_blur: Some(false),
                ..Default::default()
            },
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };

        let fb_card = signal(None::<SharedString>);
        let top_card = signal(false);
        let card_doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
            "title": "Actions",
            "window": { "closeOnBlur": false },
            "blocks": [{
                "type": "row",
                "gap": "xs",
                "children": [
                    { "type": "button", "id": "act_detach", "label": "脱离", "detach": true },
                    { "type": "button", "id": "act_pin", "label": "置顶", "pin": true },
                    { "type": "button", "id": "act_close", "label": "关闭", "close": true }
                ]
            }]
        }))
        .unwrap()
        .sanitize()
        .unwrap();
        let doc_sig = signal(card_doc.clone());
        let card_state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 2,
            place: BarPlace::Below,
            text: "Actions".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 502,
            window: card_doc.window.clone(),
            card: Some(card_doc),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let cd = Arc::clone(&c_detach);
        let cp = Arc::clone(&c_pin);
        let cc = Arc::clone(&c_close);
        let cwc = Arc::clone(&c_win_close);
        let card_cbs = CardCallbacks {
            on_detach: Rc::new(move || cd.lock().unwrap().0 += 1),
            on_pin: Rc::new(move || cp.lock().unwrap().1 += 1),
            on_close: Rc::new(move || cc.lock().unwrap().2 += 1),
            ..Default::default()
        };
        view()
            .p(px(16.0))
            .w(px(640.0))
            .h(px(640.0))
            .gap(px(16.0))
            .child(view().test_id("txt-det").child(pinned_result_bubble(
                txt_state,
                fb_txt,
                top_txt,
                move || {
                    let next = !top_txt.get_untracked();
                    let _ = top_txt.try_set(next);
                },
                |_| {},
                |_| {},
                move || cwc.lock().unwrap().3 += 1,
            )))
            .child(view().test_id("card-det").child(pinned_card_bubble(
                card_state,
                fb_card,
                top_card,
                move || {
                    let next = !top_card.get_untracked();
                    let _ = top_card.try_set(next);
                },
                doc_sig,
                card_cbs,
                |_| {},
                |_| {},
                || {},
            )))
            .into_element()
    });

    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: fid }
    })))
    .expect("start detached bubble app");

    app.wait_for("id:txt-det >> text:/Detached/")?;
    app.wait_for("id:card-det >> text:/Detached/")?;

    // Toggle always-on-top ON then OFF without closing the detached window.
    app.press("id:txt-det >> id:result-pin-btn")?;
    app.wait_for("id:txt-det >> text:/Pinned/")?;
    app.press("id:txt-det >> id:result-pin-btn")?;
    app.wait_for("id:txt-det >> text:/Detached/")?;
    assert_eq!(counts.lock().unwrap().3, 0);

    // Card button built-in window actions invoke host callbacks.
    app.press("id:card-btn-act_detach")?;
    app.press("id:card-btn-act_pin")?;
    app.press("id:card-btn-act_close")?;
    app.wait(Duration::from_millis(20))?;
    assert_eq!(*counts.lock().unwrap(), (1, 1, 1, 0));
    Ok(())
}
