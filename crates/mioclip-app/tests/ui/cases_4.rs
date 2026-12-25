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

use crate::cases_2::sample_store_catalog;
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
fn detached_short_text_bubble_header_never_overlaps_buttons() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, pinned_result_bubble};
    use mioclip_exec::BubbleWindowOpts;
    use nsh_core::prelude::*;

    let fid = register_test_fixture(move || {
        mioclip_app::i18n::set_language(1); // Chinese: "已置顶"
        let fb = signal(None::<SharedString>);
        let top = signal(true);
        let state = ResultBubbleState {
            x: 80.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "Up".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: false,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 601,
            window: BubbleWindowOpts {
                always_on_top: Some(true),
                ..Default::default()
            },
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        view()
            .p(px(16.0))
            .w(px(520.0))
            .h(px(300.0))
            .child(pinned_result_bubble(
                state,
                fb,
                top,
                || {},
                |_| {},
                |_| {},
                || {},
            ))
            .into_element()
    });

    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: fid }
    })))
    .expect("start short detached bubble app");

    app.wait_for("id:result-bubble")?;
    app.wait_for("id:result-header-title")?;
    app.wait_for("id:result-copy-btn")?;
    app.wait_for("id:result-pin-btn")?;
    app.wait_for("id:result-close-btn")?;

    let screen = app.screen();
    let bubble = screen.layout("id:result-bubble")?.ok_or("missing bubble")?;
    let title = screen
        .layout("id:result-header-title")?
        .ok_or("missing header title")?;
    let copy = screen.layout("id:result-copy-btn")?.ok_or("missing copy")?;
    let pin = screen.layout("id:result-pin-btn")?.ok_or("missing pin")?;
    let close = screen
        .layout("id:result-close-btn")?
        .ok_or("missing close")?;

    let bw = bubble.bounds.size.width.0;
    assert!(bw >= 230.0, "expected detached min width >= 230, got {bw}");
    let bx1 = bubble.bounds.origin.x.0 + bw;
    let title_right = title.bounds.origin.x.0 + title.bounds.size.width.0;
    let copy_left = copy.bounds.origin.x.0;
    let copy_right = copy_left + copy.bounds.size.width.0;
    let pin_left = pin.bounds.origin.x.0;
    let pin_right = pin_left + pin.bounds.size.width.0;
    let close_left = close.bounds.origin.x.0;
    let close_right = close_left + close.bounds.size.width.0;

    assert!(
        title_right <= copy_left + 0.5,
        "header title overlaps copy btn: title_right={title_right:.1} copy_left={copy_left:.1}"
    );
    assert!(
        copy_right <= pin_left + 0.5 && pin_right <= close_left + 0.5 && close_right <= bx1 + 0.5,
        "header buttons overlap or overflow: copy=[{copy_left:.1}..{copy_right:.1}] pin=[{pin_left:.1}..{pin_right:.1}] close=[{close_left:.1}..{close_right:.1}] bx1={bx1:.1}"
    );
    Ok(())
}

#[test]
fn loading_pill_replaces_bar_blocks_submenu_and_cancels_cleanly() -> Result<(), String> {
    use mioclip_app::backend::{ActionOffer, MenuEntry};
    use mioclip_app::ui::action_bar::{
        ActionBarState, BarPlace, ResultBubbleState, SelectionBarController, loading_label_for,
        selection_bar_overlay,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let cancelled = Arc::new(AtomicBool::new(false));
    let cancelled_ui = Arc::clone(&cancelled);
    let loading_active_seen = Arc::new(AtomicBool::new(false));
    let loading_active_ui = Arc::clone(&loading_active_seen);

    let fixture_id = register_test_fixture(move || {
        mioclip_app::i18n::set_language(1); // Chinese
        let translate_offer = ActionOffer {
            title: "即时翻译".into(),
            icon: Some("translate".into()),
            separator: false,
            deferred_wait: true,
            has_submenu: false,
            primary_action: false,
            submenu: Vec::new(),
        };
        let folder_offer = ActionOffer {
            title: "更多".into(),
            icon: Some("folder".into()),
            separator: false,
            deferred_wait: false,
            has_submenu: true,
            primary_action: false,
            submenu: vec![MenuEntry {
                id: 99,
                title: "子动作".into(),
                icon: None,
                separator: false,
                deferred_wait: false,
                primary_action: false,
                children: Vec::new(),
            }],
        };
        let actions = signal(ActionBarState {
            rev: 1,
            x: 320.0,
            y: 80.0,
            place: BarPlace::Below,
            work_area: Some([0.0, 0.0, 1280.0, 720.0]),
            labels: vec![translate_offer.clone(), folder_offer],
        });
        let result = signal(None::<ResultBubbleState>);
        let open_path = signal(Vec::<usize>::new());
        let loading_pill_active = signal(false);
        let ctrl = SelectionBarController::new();
        let ctrl_btn = ctrl.clone();
        let ctrl_res = ctrl.clone();
        let cancelled_cb = Arc::clone(&cancelled_ui);
        let loading_flag = Arc::clone(&loading_active_ui);
        let lbl = loading_label_for(Some(&translate_offer));

        effect(move || {
            if loading_pill_active.get() {
                loading_flag.store(true, Ordering::Release);
            }
        });

        view()
            .w(px(640.0))
            .h(px(320.0))
            .child(
                view()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        button()
                            .test_id("trigger-pending")
                            .on_press(move || {
                                ctrl_btn.begin_pending(0, lbl.clone());
                            })
                            .child(text("StartPending")),
                    )
                    .child(
                        button()
                            .test_id("trigger-result")
                            .on_press(move || {
                                ctrl_res.clear_pending();
                                result.set(Some(ResultBubbleState {
                                    rev: 1,
                                    x: 320.0,
                                    y: 80.0,
                                    place: BarPlace::Below,
                                    text: "你好".into(),
                                    ok: true,
                                    pastable: false,
                                    large: false,
                                    preview: false,
                                    image_svg: None,
                                    image_data_uri: None,
                                    image_file_path: None,
                                    image_size: None,
                                    card: None,
                                    bubble_id: 1,
                                    window: Default::default(),
                                    work_area: Some([0.0, 0.0, 1280.0, 720.0]),
                                }));
                            })
                            .child(text("ShowResult")),
                    )
                    .child(text(move || {
                        format!(
                            "open_len:{} loading:{}",
                            open_path.get().len(),
                            loading_pill_active.get()
                        )
                    })),
            )
            .child(selection_bar_overlay(
                actions,
                result,
                open_path,
                loading_pill_active,
                ctrl,
                || 0,
                || 2,
                || 1,
                || 1.0,
                |_| {},
                move || {
                    cancelled_cb.store(true, Ordering::Release);
                },
                |_| {},
                |_| {},
                |_| {},
                || {},
            ))
            .into_element()
    });

    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: fixture_id }
    })))
    .expect("start loading pill fixture");

    app.wait_for("id:trigger-pending")?;
    app.wait_for("label:更多")?;
    // First click starts pending immediately (0..150ms window).
    app.press("id:trigger-pending")?;
    // Hovering over the submenu button while pending is active must NOT open it.
    let _ = app.hover("label:更多");

    // After 150ms delay, bar collapses into compact loading pill with cancel button.
    app.wait_for("id:loading-pill")?;
    app.wait_for("id:loading-pill-cancel")?;
    app.wait_for("text:翻译中…")?;
    app.wait_for("text:open_len:0 loading:true")?;
    assert!(loading_active_seen.load(Ordering::Acquire));

    // Clicking the cancel button fires on_cancel.
    app.press("id:loading-pill-cancel")?;
    assert!(
        cancelled.load(Ordering::Acquire),
        "expected on_cancel to fire"
    );

    // Transitioning straight from loading pill to result bubble cleans up loading state.
    app.press("id:trigger-result")?;
    app.wait_for("id:result-bubble")?;
    app.wait_for("text:open_len:0 loading:false")?;
    Ok(())
}

#[test]
fn diagnostic_log_modal_filters_copies_clears_and_scopes_to_extension() -> Result<(), String> {
    use mioclip_core::diag_log::{DiagLogWriter, MAX_DIAGNOSTIC_LOG_BYTES};

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("mioclip_ui_diag_{nanos}"));
    let log_path = dir.join("diagnostic.log");
    let seed_logs = |path: &std::path::PathBuf| {
        let mut w = DiagLogWriter::new(path.clone(), MAX_DIAGNOSTIC_LOG_BYTES);
        w.open_fresh().unwrap();
        w.write_entry("INFO", "ext:cloud.translate", "translate started");
        w.write_entry("WARN", "ext:cloud.translate", "slow upstream timeout");
        w.write_entry(
            "ERROR",
            "ext:cloud.translate",
            "translate failed\n  at run (main.js:10:2)",
        );
        w.write_entry("ERROR", "ext:demo.other", "other ext boom");
        w
    };
    let mut live_writer = seed_logs(&log_path);

    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.diag_log_path = Some(log_path.clone());
        st.snapshot.appearance = 2; // verify Light mode contrast/rendering as well
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    // 1. Open global diagnostic log from Preferences.
    let mut app = start_app_with(state.clone(), driver.clone(), 4);
    app.wait_for("id:prefs-view-diag-log")?;
    app.press("id:prefs-view-diag-log")?;
    app.wait_for("id:diag-log-modal")?;
    app.wait_for("id:diag-log-verbose-switch")?;
    app.wait_for("text:/translate started/")?;
    app.wait_for("text:/other ext boom/")?;

    // Toggle verbose logging switch in header and verify backend received `verboseDiagLog`.
    app.wait_for("label:详细日志")?;
    app.press("label:详细日志")?;
    app.settle();
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .any(|(k, _, en)| k == "verboseDiagLog" && *en),
        "expected verboseDiagLog=true change"
    );

    // Live auto-refresh detects LOG_REVISION changes while modal stays open.
    live_writer.write_entry("INFO", "ext:cloud.translate", "live-auto-refresh-marker");
    app.wait_for("text:/live-auto-refresh-marker/")?;

    // 2. Filter to Errors only: INFO/WARN disappear, ERROR + stack continuation remain.
    app.press("id:diag-log-level-error")?;
    app.wait_for("text:/translate failed/")?;
    app.wait_for("text:/main.js:10:2/")?;
    app.wait_for("text:/other ext boom/")?;

    // 3. Copy visible filtered lines.
    app.press("id:diag-log-copy-btn")?;
    app.settle();
    let copied = state
        .lock()
        .unwrap()
        .copied_texts
        .last()
        .cloned()
        .unwrap_or_default();
    assert!(
        copied.contains("translate failed")
            && copied.contains("other ext boom")
            && !copied.contains("translate started"),
        "unexpected copied text: {copied}"
    );

    // 4. Switch back to All, search inside the source picker popover, pick `Translate`, then widen back.
    app.press("id:diag-log-level-all")?;
    app.wait_for("text:/translate started/")?;
    app.press("id:diag-log-source-trigger")?;
    app.wait_for("id:diag-log-source-popover")?;
    app.wait_for("id:diag-log-source-search")?;
    app.type_text("id:diag-log-source-search", "trans")?;
    app.wait_for("text:Translate")?;
    app.press("text:Translate")?;
    app.settle();
    app.press("id:diag-log-copy-btn")?;
    app.settle();
    let scoped_copy = state
        .lock()
        .unwrap()
        .copied_texts
        .last()
        .cloned()
        .unwrap_or_default();
    assert!(
        scoped_copy.contains("translate started") && !scoped_copy.contains("other ext boom"),
        "scoped log leaked another extension: {scoped_copy}"
    );

    // Widen back to all sources.
    app.press("id:diag-log-source-trigger")?;
    app.wait_for("id:diag-log-source-popover")?;
    app.wait_for("text:全部来源")?;
    app.press("text:全部来源")?;
    app.wait_for("text:/other ext boom/")?;

    // 5. Clear log file cleanly.
    app.press("id:diag-log-clear-btn")?;
    app.wait_for("id:diag-log-empty")?;
    app.press("id:diag-log-close-btn")?;

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn extension_store_custom_sources_add_edit_filter_and_delete() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    state.lock().unwrap().store_catalog = sample_store_catalog();
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 1);
    app.wait_for("text:发现扩展")?;
    app.press("text:发现扩展")?;
    app.wait_for("id:store-manage-sources")?;
    app.press("id:store-manage-sources")?;
    app.wait_for("id:store-sources-modal")?;

    // Test with empty name auto-fills suggested name, then save a custom HTTPS source
    app.type_text(
        "id:store-source-url-input",
        "https://team.example.com/index.json",
    )?;
    app.press("id:store-source-test-btn")?;
    app.wait_for("text:/连接成功，共 3 个扩展/")?;
    app.wait_for("text:自动识别源")?;
    app.press("id:store-source-save-btn")?;
    app.wait_for("id:store-source-row-custom-1")?;

    // Add a local loopback source and verify it appears and deletes cleanly
    app.type_text("id:store-source-name-input", "本地调试")?;
    app.type_text(
        "id:store-source-url-input",
        "http://127.0.0.1:18765/index.json",
    )?;
    app.press("id:store-source-save-btn")?;
    app.wait_for("id:store-source-row-custom-2")?;
    app.press("id:store-source-delete-custom-2")?;
    app.settle();
    app.press("id:store-sources-close")?;

    // Third-party badge renders and source filter narrows catalog to custom source
    app.wait_for("text:团队助手")?;
    app.wait_for("id:store-item-source-badge")?;
    app.press("label:商店源")?;
    app.wait_for("text:自动识别源")?;
    app.press("text:自动识别源")?;
    app.wait_for("text:团队助手")?;

    // Edit a disabled source preserves disabled state, then delete
    state.lock().unwrap().snapshot.store_sources[0].enabled = false;
    app.press("id:store-manage-sources")?;
    app.wait_for("id:store-source-edit-custom-1")?;
    app.press("id:store-source-edit-custom-1")?;
    app.type_text("id:store-source-name-input", " v2")?;
    app.press("id:store-source-save-btn")?;
    app.wait_for("text:自动识别源 v2")?;
    assert!(
        !state.lock().unwrap().snapshot.store_sources[0].enabled,
        "editing a disabled source must preserve disabled state"
    );
    app.press("id:store-source-delete-custom-1")?;
    app.settle();
    assert!(
        state.lock().unwrap().snapshot.store_sources.is_empty(),
        "expected custom source to be deleted"
    );
    Ok(())
}

#[test]
fn diagnostic_log_modal_debounces_search_and_resets_on_close() -> Result<(), String> {
    use mioclip_core::diag_log::{DiagLogWriter, MAX_DIAGNOSTIC_LOG_BYTES};

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("mioclip_ui_diag_debounce_{nanos}"));
    let log_path = dir.join("diagnostic.log");
    let mut writer = DiagLogWriter::new(log_path.clone(), MAX_DIAGNOSTIC_LOG_BYTES);
    writer.open_fresh().unwrap();
    writer.write_entry("INFO", "ext:cloud.translate", "normal baseline entry");
    writer.write_entry("WARN", "ext:cloud.translate", "needle hit target entry");
    writer.flush();

    let state = MockBackend::with_sample_data();
    state.lock().unwrap().diag_log_path = Some(log_path);
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 4);
    app.wait_for("id:prefs-view-diag-log")?;
    app.press("id:prefs-view-diag-log")?;
    app.wait_for("id:diag-log-modal")?;
    app.wait_for("text:/normal baseline entry/")?;

    // Reset counter right before typing a 6-character query.
    state.lock().unwrap().diag_read_count = 0;
    app.type_text("id:diag-log-search-input", "needle")?;
    app.wait_for_gone("text:/normal baseline entry/", Duration::from_secs(2))?;
    app.wait_for("text:/needle hit target entry/")?;
    let reads = state.lock().unwrap().diag_read_count;
    assert!(
        (1..=2).contains(&reads),
        "expected debounced search to trigger 1..=2 reads for 6 chars, got {reads}"
    );

    // Close modal (triggers cleanup of cached page) and reopen cleanly.
    app.press("id:diag-log-close-btn")?;
    app.wait_for_gone("id:diag-log-modal", Duration::from_secs(1))?;
    app.press("id:prefs-view-diag-log")?;
    app.wait_for("id:diag-log-modal")?;
    app.wait_for("text:/needle hit target entry/")?;

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

fn start_app_with_size(
    state: Arc<Mutex<MockState>>,
    driver: Arc<dyn UpdateDriver>,
    initial_tab: usize,
    width: f32,
    height: f32,
) -> Headless {
    let id = register_test_fixture(move || {
        build_app_with_backend(MockBackend::new(state), driver, initial_tab)
    });
    let mut cfg = EngineConfig {
        viewport: Size::new(Points(width), Points(height)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
    };
    cfg.environment.os = Os::Windows;
    Headless::start(cfg).expect("start headless app")
}

fn audit_screen_layout(app: &Headless, vp_w: f32, vp_h: f32, label: &str) -> Vec<String> {
    use nsh_core::NodeId;
    use nsh_testing::LayoutNode;

    let nodes = app.screen().layout_nodes();
    let by_id: HashMap<NodeId, &LayoutNode> = nodes.iter().map(|n| (n.id, n)).collect();
    let mut issues = Vec::new();

    let is_descendant = |mut id: NodeId, ancestor: NodeId| -> bool {
        let mut depth = 0;
        while depth < 128 {
            if id == ancestor {
                return true;
            }
            let Some(n) = by_id.get(&id) else {
                return false;
            };
            if n.parent == id {
                return false;
            }
            id = n.parent;
            depth += 1;
        }
        false
    };

    let has_clipping_ancestor = |mut id: NodeId, horiz_scroll_ok: bool| -> bool {
        let mut depth = 0;
        while let Some(n) = by_id.get(&id) {
            if n.parent == id || depth > 128 {
                break;
            }
            let pid = n.parent;
            if let Some(p) = by_id.get(&pid)
                && (p.clips || (horiz_scroll_ok && p.scroll.as_ref().is_some_and(|s| s.horizontal)))
            {
                return true;
            }
            id = pid;
            depth += 1;
        }
        false
    };

    let is_clipped_out_vertically = |node: &LayoutNode| -> bool {
        let mut id = node.id;
        let top = node.bounds.origin.y.0;
        let bot = top + node.bounds.size.height.0;
        let mut depth = 0;
        while let Some(n) = by_id.get(&id) {
            if n.parent == id || depth > 128 {
                break;
            }
            let pid = n.parent;
            if let Some(p) = by_id.get(&pid)
                && (p.clips || p.scroll.is_some())
            {
                let ptop = p.bounds.origin.y.0;
                let pbot = ptop + p.bounds.size.height.0;
                if bot <= ptop + 1.0 || top >= pbot - 1.0 {
                    return true;
                }
            }
            id = pid;
            depth += 1;
        }
        false
    };

    // Determine active modal/popover scope (innermost wins).
    let scope_ids = [
        "diag-log-source-popover",
        "modal-more-menu",
        "diag-log-modal",
        "icon-picker-modal",
        "ext-source-viewer",
        "ext-app-filter-view",
        "store-sources-modal",
        "ext-settings-modal",
    ];
    let scope_root: Option<&LayoutNode> = scope_ids.iter().find_map(|tid| {
        nodes
            .iter()
            .find(|n| !n.hidden && n.test_id.as_deref() == Some(*tid))
    });

    let visible: Vec<&LayoutNode> = nodes
        .iter()
        .filter(|n| {
            !n.hidden
                && n.bounds.size.width.0 > 0.5
                && n.bounds.size.height.0 > 0.5
                && !is_clipped_out_vertically(n)
                && scope_root.is_none_or(|root| is_descendant(n.id, root.id))
        })
        .collect();

    if let Some(root) = scope_root {
        let r_left = root.bounds.origin.x.0;
        let r_right = r_left + root.bounds.size.width.0;
        let r_top = root.bounds.origin.y.0;
        let r_bot = r_top + root.bounds.size.height.0;
        if r_left < -1.5 || r_right > vp_w + 1.5 || r_top < -1.5 || r_bot > vp_h + 1.5 {
            issues.push(format!(
                "[{label}] MODAL_ESCAPE id={:?} bounds=({r_left:.1},{r_top:.1})..({r_right:.1},{r_bot:.1}) vp=({vp_w:.0}x{vp_h:.0})",
                root.test_id
            ));
        }
    }

    for n in &visible {
        let left = n.bounds.origin.x.0;
        let right = left + n.bounds.size.width.0;
        let top = n.bounds.origin.y.0;
        let bot = top + n.bounds.size.height.0;
        let snip = n
            .text
            .as_ref()
            .map(|t| t.text.text.chars().take(28).collect::<String>())
            .unwrap_or_default();

        // 1. Viewport horizontal escape (skip nodes intentionally inside clip/horizontal-scroll containers).
        if (left < -1.5 || right > vp_w + 1.5) && !has_clipping_ancestor(n.id, true) {
            issues.push(format!(
                "[{label}] VP_OVERFLOW id={:?} text={snip:?} x={left:.1}..{right:.1} vp_w={vp_w:.0}",
                n.test_id
            ));
        }

        // 2. Unclipped parent horizontal overflow (catches text bleeding out of segmented tabs / buttons).
        if n.parent != n.id
            && let Some(p) = by_id.get(&n.parent)
            && !p.hidden
            && p.bounds.size.width.0 > 0.5
            && !p.clips
            && p.scroll.is_none()
            && !n
                .test_id
                .as_deref()
                .is_some_and(|id| id.contains("popover"))
        {
            let p_left = p.bounds.origin.x.0;
            let p_right = p_left + p.bounds.size.width.0;
            if (left < p_left - 2.0 || right > p_right + 2.0)
                && (n.text.is_some() || n.test_id.is_some())
            {
                issues.push(format!(
                    "[{label}] PARENT_OVERFLOW id={:?} text={snip:?} x={left:.1}..{right:.1} parent_id={:?} px={p_left:.1}..{p_right:.1}",
                    n.test_id, p.test_id
                ));
            }
        }

        // 3. Conservative ASCII single-line text truncation check (prevents masking overflow with `...`).
        // Headless CJK fallback metrics differ from DirectWrite, so only check pure-ASCII strings here,
        // and only when the text box is actually constrained by its parent container (not natural width).
        if let Some(lt) = &n.text {
            let txt = lt.text.text.trim();
            let constrained_by_parent = n.parent != n.id
                && by_id
                    .get(&n.parent)
                    .is_some_and(|p| lt.content.size.width.0 + 18.0 >= p.bounds.size.width.0);
            if constrained_by_parent && !txt.is_empty() && txt.is_ascii() && lt.text.max_lines == 1
            {
                let fs = lt
                    .text
                    .spans
                    .first()
                    .map(|s| s.style.font_size.0)
                    .filter(|v| *v > 0.0)
                    .unwrap_or(13.0);
                let est_w: f32 = txt
                    .chars()
                    .map(|c| {
                        if c.is_ascii() {
                            if matches!(
                                c,
                                'i' | 'l' | 'I' | '.' | ',' | ':' | ';' | '!' | '|' | ' '
                            ) {
                                0.30 * fs
                            } else if matches!(c, 'm' | 'w' | 'M' | 'W' | '&') {
                                0.80 * fs
                            } else if c.is_ascii_uppercase() {
                                0.64 * fs
                            } else {
                                0.52 * fs
                            }
                        } else {
                            1.02 * fs
                        }
                    })
                    .sum();
                let avail_w = lt.content.size.width.0;
                if avail_w > 4.0 && est_w > avail_w + 5.0 {
                    issues.push(format!(
                        "[{label}] TEXT_TIGHT id={:?} text={snip:?} est_w={est_w:.1} avail_w={avail_w:.1} fs={fs:.1}",
                        n.test_id
                    ));
                }
            }
        }

        // Keep top/bot used to avoid lint warnings.
        let _ = (top, bot);
    }

    // 4. Visible text-to-text overlap check.
    let text_nodes: Vec<&&LayoutNode> = visible
        .iter()
        .filter(|n| {
            n.text
                .as_ref()
                .is_some_and(|t| !t.text.text.trim().is_empty())
                && n.bounds.origin.y.0 + n.bounds.size.height.0 > 0.5
                && n.bounds.origin.y.0 < vp_h - 0.5
        })
        .collect();

    for i in 0..text_nodes.len() {
        let a = *text_nodes[i];
        let ax1 = a.bounds.origin.x.0;
        let ay1 = a.bounds.origin.y.0;
        let ax2 = ax1 + a.bounds.size.width.0;
        let ay2 = ay1 + a.bounds.size.height.0;
        for b_ref in &text_nodes[i + 1..] {
            let b = **b_ref;
            if is_descendant(a.id, b.id) || is_descendant(b.id, a.id) {
                continue;
            }
            let bx1 = b.bounds.origin.x.0;
            let by1 = b.bounds.origin.y.0;
            let bx2 = bx1 + b.bounds.size.width.0;
            let by2 = by1 + b.bounds.size.height.0;
            let ox = ax2.min(bx2) - ax1.max(bx1);
            let oy = ay2.min(by2) - ay1.max(by1);
            if ox > 1.5 && oy > 1.5 {
                let sa = a
                    .text
                    .as_ref()
                    .unwrap()
                    .text
                    .text
                    .chars()
                    .take(24)
                    .collect::<String>();
                let sb = b
                    .text
                    .as_ref()
                    .unwrap()
                    .text
                    .text
                    .chars()
                    .take(24)
                    .collect::<String>();
                issues.push(format!(
                    "[{label}] TEXT_OVERLAP ox={ox:.1} oy={oy:.1} a={sa:?}({ax1:.1},{ay1:.1}..{ax2:.1},{ay2:.1}) b={sb:?}({bx1:.1},{by1:.1}..{bx2:.1},{by2:.1})"
                ));
            }
        }
    }

    issues
}

#[test]
fn bilingual_ui_layout_has_no_overflow_or_overlap() -> Result<(), String> {
    let mut all_issues = Vec::new();

    for (lang, lang_name) in [(2_u8, "EN"), (1_u8, "ZH")] {
        for (w, h) in [(910.0_f32, 620.0_f32), (760.0_f32, 500.0_f32)] {
            let tag = |page: &str| format!("{lang_name} {w:.0}x{h:.0} {page}");
            let state = MockBackend::with_sample_data();
            {
                let mut st = state.lock().unwrap();
                st.snapshot.language = lang;
                st.snapshot.appearance = 2; // Light mode
                st.snapshot.store_sources = vec![mioclip_runtime::settings::StoreSourceConfig {
                    id: "team".into(),
                    name: "Team Store".into(),
                    url: "https://team.example.com/index.json".into(),
                    enabled: true,
                }];
                st.store_catalog = sample_store_catalog();
                st.source_views.insert(
                    "cloud.translate".into(),
                    ExtensionSourceView {
                        id: "cloud.translate".into(),
                        name: "Translate".into(),
                        snippet: Some("# mioclip\nname: Translate\n".into()),
                        files: vec![
                            ExtensionSourceFile {
                                name: "Config.yaml".into(),
                                content: "name: Translate\nidentifier: cloud.translate\n".into(),
                            },
                            ExtensionSourceFile {
                                name: "main.js".into(),
                                content: "exports.run = function(input) { return input.text; };\n"
                                    .into(),
                            },
                        ],
                    },
                );
            }
            let driver = MockUpdateDriver::with_update("0.5.0");

            // 1. Overview
            let mut app = start_app_with_size(state.clone(), driver.clone(), 0, w, h);
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("overview")));

            // 2. Extensions - Installed
            let mut app = start_app_with_size(state.clone(), driver.clone(), 1, w, h);
            app.wait_for("id:expand-cloud.translate")?;
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("ext-installed")));

            // 2b. Extension Settings Modal + App Filter subview + Source Viewer
            app.press("id:expand-cloud.translate")?;
            app.wait_for("id:ext-settings-modal")?;
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("ext-settings-modal")));

            if app.screen().layout("id:modal-more-btn")?.is_some() {
                app.press("id:modal-more-btn")?;
                app.wait_for("id:modal-more-menu")?;
                app.settle();
                all_issues.extend(audit_screen_layout(&app, w, h, &tag("modal-more-menu")));

                app.press("id:modal-app-filter")?;
                app.wait_for("id:ext-app-filter-view")?;
                app.settle();
                all_issues.extend(audit_screen_layout(&app, w, h, &tag("ext-app-filter-view")));
                app.press("id:app-filter-back-btn")?;
                app.wait_for("id:ext-settings-modal")?;

                app.press("id:modal-more-btn")?;
                app.wait_for("id:modal-more-menu")?;
                if app.screen().layout("id:modal-view-source")?.is_some() {
                    app.press("id:modal-view-source")?;
                    app.wait_for("id:ext-source-viewer")?;
                    app.settle();
                    all_issues.extend(audit_screen_layout(&app, w, h, &tag("ext-source-viewer")));
                    app.press("id:source-back-btn")?;
                    app.wait_for("id:ext-settings-modal")?;
                }
            }

            // 2d. Icon Picker Modal
            if app.screen().layout("id:modal-icon-btn")?.is_some() {
                app.press("id:modal-icon-btn")?;
                let ip_lbl = if lang == 2 {
                    "Custom icon"
                } else {
                    "自定义图标"
                };
                app.wait_for(&format!("text:{ip_lbl}"))?;
                app.settle();
                all_issues.extend(audit_screen_layout(&app, w, h, &tag("icon-picker-modal")));
            }

            // 2e. Extensions - Discover Store + Sources Modal
            let mut app = start_app_with_size(state.clone(), driver.clone(), 1, w, h);
            app.wait_for("id:expand-cloud.translate")?;
            let discover_lbl = if lang == 2 {
                "Discover"
            } else {
                "发现扩展"
            };
            app.press(&format!("text:{discover_lbl}"))?;
            app.wait_for("id:store-manage-sources")?;
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("ext-store")));
            app.press("id:store-manage-sources")?;
            app.wait_for("id:store-sources-modal")?;
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("store-sources-modal")));

            // 3. Rules (Subs, Apps, Sites)
            let mut app = start_app_with_size(state.clone(), driver.clone(), 2, w, h);
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("rules-subs")));
            let apps_lbl = if lang == 2 { "Apps" } else { "应用规则" };
            app.press(&format!("label:{apps_lbl}"))?;
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("rules-apps")));
            let sites_lbl = if lang == 2 {
                "Websites"
            } else {
                "网址规则"
            };
            app.press(&format!("label:{sites_lbl}"))?;
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("rules-sites")));

            // 4. Statistics
            let mut app = start_app_with_size(state.clone(), driver.clone(), 3, w, h);
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("statistics")));

            // 5. Settings (General, Trigger, Backup, About, Diag Log + Source Picker)
            let mut app = start_app_with_size(state.clone(), driver.clone(), 4, w, h);
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("prefs-general")));
            let trig_lbl = if lang == 2 {
                "Trigger & Bar"
            } else {
                "触发与位置"
            };
            if app.screen().layout(&format!("label:{trig_lbl}"))?.is_some() {
                app.press(&format!("label:{trig_lbl}"))?;
            } else {
                let _ = app.press("label:Trigger and placement");
            }
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("prefs-trigger")));
            let backup_lbl = if lang == 2 {
                "Backup & Sync"
            } else {
                "备份与同步"
            };
            app.press(&format!("label:{backup_lbl}"))?;
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("prefs-backup")));
            let about_lbl = if lang == 2 { "About" } else { "关于" };
            app.press(&format!("label:{about_lbl}"))?;
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("prefs-about")));

            // Diagnostic Log Modal + Source Popover
            let gen_lbl = if lang == 2 { "General" } else { "常规" };
            app.press(&format!("label:{gen_lbl}"))?;
            app.wait_for("id:prefs-view-diag-log")?;
            app.press("id:prefs-view-diag-log")?;
            app.wait_for("id:diag-log-modal")?;
            app.settle();
            all_issues.extend(audit_screen_layout(&app, w, h, &tag("diag-log-modal")));
            app.press("id:diag-log-source-trigger")?;
            app.wait_for("id:diag-log-source-popover")?;
            app.settle();
            all_issues.extend(audit_screen_layout(
                &app,
                w,
                h,
                &tag("diag-log-source-popover"),
            ));
        }
    }

    if !all_issues.is_empty() {
        println!("=== LAYOUT AUDIT ISSUES ({}) ===", all_issues.len());
        for issue in &all_issues {
            println!("{issue}");
        }
    }
    assert!(
        all_issues.is_empty(),
        "Found {} layout overflow/overlap/tight-text issues:\n{}",
        all_issues.len(),
        all_issues.join("\n")
    );
    Ok(())
}

#[test]
fn startup_extension_update_check_shows_btn_dot_and_selectable_modal() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.language = 2; // English at min window width to verify zero overflow
        st.store_catalog = vec![StoreExtensionItem {
            id: "cloud.translate".into(),
            folder_name: "Translate".into(),
            name: "Translate".into(),
            name_zh: "翻译".into(),
            name_en: "Translate".into(),
            description: "Translate selected text".into(),
            description_zh: "翻译所选文本".into(),
            category: "language".into(),
            icon: "globe".into(),
            version: Some("1.5.0".into()),
            min_app_version: Some("0.4.0".into()),
            author: None,
            author_url: None,
            featured: false,
            featured_order: None,
            r#type: "js".into(),
            has_options: false,
            download_url: "https://example.com/Translate.mioclipextz".into(),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        }];
        st.batch_preview_override = Some(BatchUpdatePreview {
            ticket: "batch-sel".into(),
            checked: 2,
            up_to_date: 0,
            updates: vec![
                BatchUpdateItem {
                    id: "cloud.translate".into(),
                    name: "Translate".into(),
                    previous: Some("1.2.0".into()),
                    version: Some("1.5.0".into()),
                    source: "https://example.com/Translate.mioclipextz".into(),
                },
                BatchUpdateItem {
                    id: "cloud.qr".into(),
                    name: "QR Code".into(),
                    previous: Some("1.0.0".into()),
                    version: Some("2.0.0".into()),
                    source: "https://example.com/QRCode.mioclipextz".into(),
                },
            ],
            failed: vec![],
        });
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let id = register_test_fixture({
        let s = state.clone();
        move || mioclip_app::build_app_with_startup_ext_check(MockBackend::new(s), driver, 1)
    });
    let mut cfg = EngineConfig {
        viewport: Size::new(Points(760.0), Points(500.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
    };
    cfg.environment.os = Os::Windows;
    let mut app = Headless::start(cfg).expect("start headless app");

    app.wait_for("id:ext-update-dot")?;
    app.wait_for("id:ext-update-btn-dot")?;
    assert!(!app.shows("id:ext-update-banner"));
    app.settle();

    let issues = audit_screen_layout(&app, 760.0, 500.0, "EN 760x500 ext-update-btn-dot");
    assert!(
        issues.is_empty(),
        "Unexpected layout issues with update button dot:\n{}",
        issues.join("\n")
    );

    assert_eq!(
        state.lock().unwrap().store_fetch_calls.len(),
        1,
        "expected exactly one startup store catalog fetch"
    );

    // Open selectable batch update modal via the renamed toolbar button
    app.press("id:ext-update-btn")?;
    app.wait_for("2 of 2 selected")?;
    app.wait_for("Update (2)")?;
    app.settle();

    // Uncheck Translate -> 1 of 2
    app.press("id:batch-item-cloud.translate")?;
    app.wait_for("1 of 2 selected")?;
    app.wait_for("Update (1)")?;

    // Invert selection -> selects only Translate (1 of 2)
    app.press("id:batch-invert-selection")?;
    app.wait_for("1 of 2 selected")?;

    // Select all -> 2 of 2
    app.press("id:batch-select-all")?;
    app.wait_for("2 of 2 selected")?;

    // Uncheck QR Code and confirm -> only Translate should be sent to backend
    app.press("id:batch-item-cloud.qr")?;
    app.wait_for("1 of 2 selected")?;
    app.press("id:batch-confirm-update")?;
    app.wait_for("text:/Updated 1 extension/")?;

    assert_eq!(
        state.lock().unwrap().batch_selected_ids,
        vec![vec!["cloud.translate".to_owned()]]
    );
    Ok(())
}

#[test]
fn startup_extension_update_check_respects_preference_toggle() -> Result<(), String> {
    let catalog = vec![StoreExtensionItem {
        id: "cloud.translate".into(),
        folder_name: "Translate".into(),
        name: "Translate".into(),
        name_zh: "翻译".into(),
        name_en: "Translate".into(),
        description: "Translate selected text".into(),
        description_zh: "翻译所选文本".into(),
        category: "language".into(),
        icon: "globe".into(),
        version: Some("1.5.0".into()),
        min_app_version: Some("0.4.0".into()),
        author: None,
        author_url: None,
        featured: false,
        featured_order: None,
        r#type: "js".into(),
        has_options: false,
        download_url: "https://example.com/Translate.mioclipextz".into(),
        source_id: "official".into(),
        source_name: "MioClip 官方源".into(),
    }];

    // Part A: Disabled preference skips startup store fetch completely.
    {
        let state = MockBackend::with_sample_data();
        {
            let mut st = state.lock().unwrap();
            st.snapshot.check_ext_updates_on_startup = false;
            st.store_catalog = catalog.clone();
        }
        let driver = Arc::new(MockUpdateDriver {
            available: Mutex::new(None),
            installed: AtomicBool::new(false),
        });
        let id = register_test_fixture({
            let s = state.clone();
            move || mioclip_app::build_app_with_startup_ext_check(MockBackend::new(s), driver, 1)
        });
        let mut cfg = EngineConfig {
            viewport: Size::new(Points(760.0), Points(500.0)),
            ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
        };
        cfg.environment.os = Os::Windows;
        let mut app = Headless::start(cfg).expect("start headless app");
        app.wait(Duration::from_millis(100))?;
        app.settle();

        assert!(
            state.lock().unwrap().store_fetch_calls.is_empty(),
            "expected no startup store fetch when preference is false"
        );
        assert!(!app.shows("id:ext-update-dot"));
        assert!(!app.shows("id:ext-update-btn-dot"));
    }

    // Part B: Enabled preference fetches once, renders cleanly in EN 760x500 Settings,
    // and toggling it off immediately hides the sidebar red dot.
    {
        let state = MockBackend::with_sample_data();
        {
            let mut st = state.lock().unwrap();
            st.snapshot.language = 2;
            st.snapshot.check_ext_updates_on_startup = true;
            st.store_catalog = catalog;
        }
        let driver = Arc::new(MockUpdateDriver {
            available: Mutex::new(None),
            installed: AtomicBool::new(false),
        });
        let id = register_test_fixture({
            let s = state.clone();
            move || mioclip_app::build_app_with_startup_ext_check(MockBackend::new(s), driver, 4)
        });
        let mut cfg = EngineConfig {
            viewport: Size::new(Points(760.0), Points(500.0)),
            ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
        };
        cfg.environment.os = Os::Windows;
        let mut app = Headless::start(cfg).expect("start headless app");

        app.wait_for("id:ext-update-dot")?;
        app.wait_for("Check extension updates on startup")?;
        app.settle();

        let issues = audit_screen_layout(&app, 760.0, 500.0, "EN 760x500 settings-ext-update-pref");
        assert!(
            issues.is_empty(),
            "Unexpected layout issues on Settings General:\n{}",
            issues.join("\n")
        );

        app.press("label:Check extension updates on startup")?;
        app.wait_for_gone("id:ext-update-dot", Duration::from_secs(1))?;
        assert!(
            state
                .lock()
                .unwrap()
                .changes
                .iter()
                .any(|(k, v, en)| k == "checkExtUpdatesOnStartup" && v.is_empty() && !*en),
            "expected checkExtUpdatesOnStartup=false change"
        );
    }

    Ok(())
}

#[test]
fn accessibility_permission_banner_opens_settings_and_hides_once_granted() -> Result<(), String> {
    // 1. Absent when permission is already granted.
    {
        let state = MockBackend::with_sample_data();
        let driver = Arc::new(MockUpdateDriver {
            available: Mutex::new(None),
            installed: AtomicBool::new(false),
        });
        let id = register_test_fixture({
            let s = state.clone();
            move || build_app_with_backend(MockBackend::new(s), driver, 0)
        });
        let mut cfg = EngineConfig {
            viewport: Size::new(Points(960.0), Points(660.0)),
            ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
        };
        cfg.environment.os = Os::MacOs;
        let mut app = Headless::start(cfg).expect("start headless app");
        app.wait_for("工具条动作")?;
        assert!(!app.shows("id:ax-permission-banner"));
    }

    // 2. Chinese: shown when missing, clicking "前往授权" invokes launcher and hides once granted.
    {
        let state = MockBackend::with_sample_data();
        {
            let mut st = state.lock().unwrap();
            st.needs_ax_permission = true;
            st.grant_ax_on_open = true;
        }
        let driver = Arc::new(MockUpdateDriver {
            available: Mutex::new(None),
            installed: AtomicBool::new(false),
        });
        let id = register_test_fixture({
            let s = state.clone();
            move || build_app_with_backend(MockBackend::new(s), driver, 0)
        });
        let mut cfg = EngineConfig {
            viewport: Size::new(Points(960.0), Points(660.0)),
            ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
        };
        cfg.environment.os = Os::MacOs;
        let mut app = Headless::start(cfg).expect("start headless app");
        app.wait_for("id:ax-permission-banner")?;
        app.wait_for("需要辅助功能权限才能划词")?;
        app.wait_for("前往授权")?;

        let issues = audit_screen_layout(&app, 960.0, 660.0, "ZH 960x660 ax-banner");
        assert!(
            issues.is_empty(),
            "Unexpected layout issues with AX banner (ZH):\n{}",
            issues.join("\n")
        );

        app.press("id:ax-permission-open-btn")?;
        app.wait_for_gone("id:ax-permission-banner", Duration::from_secs(1))?;
        assert_eq!(state.lock().unwrap().ax_settings_opened, 1);
    }

    // 3. English rendering and compact 760x500 layout.
    {
        let state = MockBackend::with_sample_data();
        {
            let mut st = state.lock().unwrap();
            st.snapshot.language = 2;
            st.needs_ax_permission = true;
            st.grant_ax_on_open = false;
        }
        let driver = Arc::new(MockUpdateDriver {
            available: Mutex::new(None),
            installed: AtomicBool::new(false),
        });
        let id = register_test_fixture({
            let s = state.clone();
            move || build_app_with_backend(MockBackend::new(s), driver, 0)
        });
        let mut cfg = EngineConfig {
            viewport: Size::new(Points(760.0), Points(500.0)),
            ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps { id }))
        };
        cfg.environment.os = Os::MacOs;
        let mut app = Headless::start(cfg).expect("start headless app");
        app.wait_for("id:ax-permission-banner")?;
        app.wait_for("Accessibility permission required")?;
        app.wait_for("Open Settings")?;

        let issues = audit_screen_layout(&app, 760.0, 500.0, "EN 760x500 ax-banner");
        assert!(
            issues.is_empty(),
            "Unexpected layout issues with AX banner (EN):\n{}",
            issues.join("\n")
        );
    }

    Ok(())
}

#[test]
fn stranslate_multi_engine_card_layout_and_interactions() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_card};
    use mioclip_app::ui::card_view::CardCallbacks;
    use mioclip_app::ui::theme::apply_appearance;
    use mioclip_exec::card::{CardNodePatch, ResultCardDoc};
    use nsh_base::button;
    use nsh_core::prelude::*;

    let badge_svg = r##"<svg viewBox="0 0 24 24" width="18" height="18"><rect width="24" height="24" rx="6" fill="#007AFF"/><path d="M15.2 8.2c-.8-.6-1.9-.9-3.1-.9-2 0-3.4 1-3.4 2.5 0 1.3.9 2 2.8 2.4l1.1.2c1.1.2 1.6.6 1.6 1.3 0 .8-.9 1.4-2.2 1.4-1.2 0-2.3-.4-3.1-1.1l-1.1 1.5c1 .8 2.4 1.3 4.1 1.3 2.3 0 3.9-1.1 3.9-2.8 0-1.4-.9-2.2-2.9-2.6l-1.1-.2c-1-.2-1.5-.5-1.5-1.1 0-.7.7-1.2 1.8-1.2.9 0 1.8.3 2.4.7l.7-1.4z" fill="#FFFFFF"/></svg>"##;

    let doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
        "frameless": true,
        "width": 440,
        "maxHeight": 580,
        "icon": badge_svg,
        "window": {
            "showCopy": false,
            "showPin": true,
            "showSettings": true
        },
        "styles": {
            "cardBody": { "padding": [0, 0, 0, 0] }
        },
        "header": {
            "type": "col",
            "gap": "sm",
            "children": [
                {
                    "type": "input",
                    "id": "query",
                    "value": "start",
                    "variant": "ghost",
                    "placeholder": "输入要翻译的文本…"
                },
                {
                    "type": "row",
                    "gap": "xs",
                    "align": "center",
                    "children": [
                        {
                            "type": "select",
                            "id": "from",
                            "value": "auto",
                            "variant": "ghost",
                            "options": [
                                { "label": "自动检测", "value": "auto" },
                                { "label": "English", "value": "en" }
                            ]
                        },
                        { "type": "text", "text": "→", "tone": "muted", "size": "xs" },
                        {
                            "type": "select",
                            "id": "to",
                            "value": "zh-CN",
                            "variant": "ghost",
                            "options": [
                                { "label": "中文（简体）", "value": "zh-CN" },
                                { "label": "English", "value": "en" }
                            ]
                        },
                        { "type": "spacer" },
                        { "type": "button", "id": "speak_src", "icon": "volume2", "speak": "{{values.query}}" },
                        { "type": "button", "id": "copy_src", "icon": "copy", "copy": "{{values.query}}" },
                        { "type": "divider", "vertical": true },
                        {
                            "type": "button",
                            "id": "clear_src",
                            "icon": "x",
                            "on": { "press": { "setValues": { "query": "" } } }
                        }
                    ]
                }
            ]
        },
        "blocks": [
            {
                "type": "group",
                "id": "bilibili",
                "title": "Bilibili",
                "collapsible": true,
                "status": "ok",
                "children": [
                    { "type": "text", "id": "bilibili_text", "text": "开始", "size": "md" },
                    {
                        "type": "row",
                        "gap": "xs",
                        "children": [
                            { "type": "button", "icon": "volume2", "speak": "开始" },
                            { "type": "button", "icon": "copy", "copy": "开始" }
                        ]
                    }
                ]
            },
            {
                "type": "group",
                "id": "deeplx",
                "title": "DeepLX",
                "collapsible": true,
                "status": "ok",
                "children": [
                    { "type": "text", "text": "开始", "size": "md" },
                    {
                        "type": "row",
                        "gap": "xs",
                        "children": [
                            { "type": "button", "icon": "volume2", "speak": "开始" },
                            { "type": "button", "icon": "copy", "copy": "开始" }
                        ]
                    }
                ]
            },
            {
                "type": "group",
                "id": "youdao",
                "title": "有道查词与翻译",
                "collapsible": true,
                "status": "ok",
                "children": [
                    { "type": "text", "text": "start", "size": "lg", "weight": "semibold" },
                    {
                        "type": "row",
                        "gap": "sm",
                        "children": [
                            { "type": "text", "text": "英 /stɑːt/", "tone": "muted", "size": "xs" },
                            { "type": "button", "icon": "volume2", "speak": "start", "lang": "en-GB" },
                            { "type": "text", "text": "美 /stɑːrt/", "tone": "muted", "size": "xs" },
                            { "type": "button", "icon": "volume2", "speak": "start", "lang": "en-US" }
                        ]
                    },
                    { "type": "text", "text": "v. 开始，着手；（使）发生；出发，启程", "size": "sm" },
                    { "type": "text", "text": "n. 开始，开端；起程，启动；起点", "size": "sm" },
                    { "type": "text", "text": "例句", "tone": "muted", "size": "xs" },
                    { "type": "text", "text": "It was a chance to start afresh.", "size": "sm" },
                    { "type": "text", "text": "这是个重新开始的机会。", "tone": "muted", "size": "xs" },
                    {
                        "type": "row",
                        "gap": "xs",
                        "children": [
                            { "type": "button", "icon": "copy", "copy": "start" }
                        ]
                    }
                ]
            }
        ]
    }))
    .unwrap()
    .sanitize()
    .expect("sanitize stranslate card");

    let settings_clicks = Arc::new(Mutex::new(0usize));
    let js_events = Arc::new(Mutex::new(0usize));
    let folded_flag = Arc::new(AtomicBool::new(false));
    let sc_ui = Arc::clone(&settings_clicks);
    let je_ui = Arc::clone(&js_events);
    let ff_ui = Arc::clone(&folded_flag);

    let fid = register_test_fixture(move || {
        apply_appearance(0, 1, "window", "blue");
        let doc_sig = signal(doc.clone());
        let state = ResultBubbleState {
            x: 60.0,
            y: 40.0,
            rev: 1,
            place: BarPlace::Below,
            text: "start".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 777,
            window: doc.window.clone(),
            card: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1280.0, 900.0]),
        };
        let sc = Arc::clone(&sc_ui);
        let je = Arc::clone(&je_ui);
        let cbs = CardCallbacks {
            on_open_settings: Rc::new(move || {
                *sc.lock().unwrap() += 1;
            }),
            on_event: Rc::new(move |_| {
                *je.lock().unwrap() += 1;
            }),
            ..Default::default()
        };
        view()
            .w_full()
            .h_full()
            .p(px(20.0))
            .bg(rgb(0x141416))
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
            .child(
                button()
                    .test_id("trigger-append-patch")
                    .on_press(move || {
                        if let Some(mut d) = doc_sig.try_get() {
                            d.apply_patch(
                                "bilibili_text",
                                CardNodePatch {
                                    append_text: Some("（已更新）".into()),
                                    ..Default::default()
                                },
                            );
                            let _ = doc_sig.try_set(d);
                        }
                    })
                    .child(text("AppendPatch")),
            )
            .child(
                button()
                    .test_id("trigger-collapse-patch")
                    .on_press({
                        let ff = Arc::clone(&ff_ui);
                        move || {
                            if let Some(mut d) = doc_sig.try_get() {
                                d.apply_patch(
                                    "deeplx",
                                    CardNodePatch {
                                        collapsed: Some(true),
                                        ..Default::default()
                                    },
                                );
                                let folded = matches!(
                                    &d.blocks[1],
                                    mioclip_exec::card::CardNode::Group {
                                        collapsed: true,
                                        ..
                                    }
                                );
                                ff.store(folded, Ordering::SeqCst);
                                let _ = doc_sig.try_set(d);
                            }
                        }
                    })
                    .child(text("CollapsePatch")),
            )
            .child(
                button()
                    .test_id("trigger-select-patch")
                    .on_press(move || {
                        if let Some(mut d) = doc_sig.try_get() {
                            d.apply_patch(
                                "to",
                                CardNodePatch {
                                    value: Some("en".into()),
                                    ..Default::default()
                                },
                            );
                            let _ = doc_sig.try_set(d);
                        }
                    })
                    .child(text("SelectPatch")),
            )
    });

    let cfg = EngineConfig {
        viewport: Size::new(Points(560.0), Points(720.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    let mut app = Headless::start(cfg).expect("start headless stranslate card");
    app.wait_for("id:result-settings-btn")?;
    app.wait_for("Bilibili")?;
    app.wait_for("DeepLX")?;
    app.wait_for("有道查词与翻译")?;
    app.wait_for("自动检测")?;
    app.wait_for("中文（简体）")?;

    // 1. Clicking settings gear invokes on_open_settings.
    app.press("id:result-settings-btn")?;
    assert_eq!(*settings_clicks.lock().unwrap(), 1);

    // 2. Clear button uses pure local setValues with zero JS callbacks.
    app.press("id:card-btn-clear_src")?;
    assert_eq!(*js_events.lock().unwrap(), 0);

    // 3. Generalized patchUI appendText works live.
    app.press("id:trigger-append-patch")?;
    app.wait_for("开始（已更新）")?;

    // 4. Programmatic patchUI collapsed: true collapses the card body.
    app.press("id:trigger-collapse-patch")?;
    assert!(folded_flag.load(Ordering::SeqCst));

    // 5. Programmatic patchUI value: "en" syncs Select label from 中文（简体） to English.
    app.press("id:trigger-select-patch")?;
    app.wait_for("English")?;

    Ok(())
}
