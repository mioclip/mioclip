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
fn about_fixture_renders_development_status() -> Result<(), String> {
    let mut app = start_viewport::<AboutFixture>();
    app.wait_for("text:/开发模式/")?;
    Ok(())
}

#[test]
fn tooltip_fixture_shows_and_hides_on_hover() -> Result<(), String> {
    let mut app = start_viewport::<TooltipFixture>();
    app.wait_for("TooltipTarget")?;
    app.hover("id:tip-target")?;
    app.wait_for("复制")?;
    let tip = app
        .screen()
        .layout("复制")?
        .ok_or("missing tooltip text node")?;
    let w = tip.bounds.size.width.0;
    let h = tip.bounds.size.height.0;
    assert!(
        h > 0.0 && h < 24.0 && w >= h,
        "expected single-line horizontal tooltip, got {w}x{h}"
    );
    Ok(())
}

#[test]
fn toolbar_fixture_triggers_confirmation_pill_and_action_callback() -> Result<(), String> {
    let mut app = start_viewport::<ToolbarFixture>();
    app.wait_for("text:pressed:0")?;
    app.press("label:复制")?;
    app.wait_for("text:pressed:1")?;
    app.wait_for("已复制")?;
    Ok(())
}

#[test]
fn startup_hud_and_selection_overlay_fixtures_work() -> Result<(), String> {
    let mut hud = start_viewport::<StartupHudFixture>();
    hud.wait_for("已在后台就绪")?;
    hud.press("已在后台就绪")?;
    hud.wait_for("hud-opened")?;

    let mut ov = start_viewport::<SelectionBarOverlayFixture>();
    ov.wait_for("label:复制")?;
    ov.press("label:复制")?;
    ov.wait_for("已复制")?;
    ov.wait_for("overlay-done")?;
    Ok(())
}

#[test]
fn app_navigation_overview_toggles_and_quick_links() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        0,
    );

    app.wait_for("划词规则")?;
    assert!(app.shows("正在监听划词"));
    assert!(app.screen().matches("id:today-popups")?);

    // Toggle sidebar selection switch
    app.press("label:划词弹出")?;
    app.wait_for("仅长按粘贴")?;
    app.press("label:长按粘贴")?;
    app.wait_for("自动划词已暂停")?;
    app.press("label:划词弹出")?;
    app.wait_for("正在监听划词")?;

    // Verify toolbar preview present & clickable
    assert!(app.screen().matches("id:overview-toolbar-preview")?);

    // Quick link to Extensions
    app.press("管理扩展")?;
    app.wait_for("id:extensions-enabled")?;

    // Navigate through all remaining pages
    app.press("规则管理")?;
    app.wait_for("id:rules-sub-drop")?;

    app.press("使用统计")?;
    app.wait_for("id:stats-popups")?;

    app.press("常规设置")?;
    app.wait_for("外观与语言")?;

    app.press("关于")?;
    app.wait_for("MioClip")?;

    app.press("概览")?;
    app.wait_for("详细统计")?;
    app.press("详细统计")?;
    app.wait_for("id:stats-chart")?;

    let st = state.lock().unwrap();
    assert!(st.changes.iter().any(|(k, _, _)| k == "auto"));
    Ok(())
}

#[test]
fn extensions_search_toggle_options_separator_icon_picker_install_and_delete() -> Result<(), String>
{
    let state = MockBackend::with_sample_data();
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    app.wait_for("id:extensions-enabled")?;
    assert!(app.screen().matches("id:extensions-enabled >> Translate")?);
    assert!(
        app.screen()
            .matches("id:extensions-disabled >> LocalHelper")?
    );

    // Search filter & empty search state
    app.type_text("id:ext-search", "no-such-ext")?;
    app.wait_for("没有匹配的扩展")?;
    app.clear("id:ext-search")?;
    app.wait_for("Translate")?;

    // Open Translate centered Settings Modal: save/cancel appear only after editing
    app.press("id:expand-cloud.translate")?;
    app.wait_for("id:ext-settings-modal")?;
    app.wait_for("搜索引擎")?;
    assert!(!app.shows("保存设置"));
    app.press("DeepL")?;
    app.wait_for("保存设置")?;
    assert!(app.shows("取消更改"));
    app.press("保存设置")?;
    app.wait_for_gone("保存设置", Duration::from_secs(1))?;
    app.press("id:settings-modal-close")?;
    app.wait_for_gone("id:ext-settings-modal", Duration::from_secs(1))?;
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .any(|(k, v, _)| k == "options" && v.contains("deepl"))
    );

    // Add separator via `+` menu & verify right-side buttons
    assert!(app.shows("安装扩展"));
    assert!(app.shows("获取扩展"));
    app.press("id:ext-add-menu")?;
    app.wait_for("id:ext-new-separator-btn")?;
    app.press("id:ext-new-separator-btn")?;
    app.wait_for("id:extensions-enabled >> 分隔线")?;

    // IconPicker: pick library icon -> verify change("icon", ...)
    app.press("id:icon-btn-cloud.translate")?;
    app.wait_for("自定义图标")?;
    app.press("id:picker-icon-sparkles")?;
    app.press("保存")?;
    app.wait_for_gone("自定义图标", Duration::from_secs(1))?;
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .any(|(k, v, _)| k == "icon" && v.contains("sparkles"))
    );

    // IconPicker: SVG validation rejects invalid markup, then text mode saves
    app.press("id:icon-btn-cloud.translate")?;
    app.wait_for("SVG")?;
    app.press("SVG")?;
    app.type_text("id:icon-svg-input", "<bad>")?;
    app.wait_for("text:/SVG 格式无效/")?;
    app.press("文字")?;
    app.type_text("id:icon-text-input", "AI")?;
    app.press("保存")?;
    app.wait_for_gone("自定义图标", Duration::from_secs(1))?;
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .any(|(k, v, _)| k == "icon" && v.contains("text:AI"))
    );

    // IconPicker: reset default
    app.press("id:icon-btn-cloud.translate")?;
    app.wait_for("恢复默认")?;
    app.press("恢复默认")?;
    app.wait_for_gone("恢复默认", Duration::from_secs(1))?;

    // Batch update all
    app.press("label:更新扩展")?;
    app.wait_for("text:/发现 1 个云端扩展更新/")?;
    app.press("id:batch-confirm-update")?;
    app.wait_for("text:/已更新 1 个扩展/")?;
    assert_eq!(state.lock().unwrap().batch_confirmed, 1);

    // Install from URL popover
    app.press("id:installer-add")?;
    app.wait_for("从链接安装")?;
    app.press("从链接安装")?;
    app.wait_for("id:installer-url-input")?;
    app.type_text(
        "id:installer-url-input",
        "https://example.com/DeepSeek.mioclipextz",
    )?;
    app.press("检查扩展")?;
    app.wait_for("text:/DeepSeek/")?;
    app.press("确认安装")?;
    app.wait_for("DeepSeek")?;

    // Delete non-builtin extension (LocalHelper) from inside its settings modal
    app.press("id:expand-local.helper")?;
    app.wait_for("id:ext-settings-modal")?;
    app.press("id:delete-local.helper")?;
    app.wait_for("text:/删除「LocalHelper」/")?;
    app.press("确认删除")?;
    app.wait(Duration::from_millis(30))?;
    assert_eq!(state.lock().unwrap().uninstalled, vec!["local.helper"]);
    Ok(())
}

#[test]
fn rules_subscriptions_apps_and_sites_work() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        2,
    );

    // Subscriptions tab
    app.wait_for("id:rules-sub-drop")?;
    app.wait_for("官方精选规则")?;

    // Add subscription URL -> Preview -> Import
    app.press("添加订阅")?;
    app.wait_for("从链接订阅")?;
    app.press("从链接订阅")?;
    app.wait_for("id:sub-url-input")?;
    app.type_text("id:sub-url-input", "https://example.com/comm.miocliprules")?;
    app.press("下一步")?;
    app.wait_for("Community Pack")?;
    assert!(app.shows("网址"));
    app.press("确认订阅")?;
    app.wait_for("text:/已订阅/")?;

    // Compatibility dialog -> jump to About
    app.press("label:需升级应用")?;
    app.wait_for("text:/Future Adapter/")?;
    app.press("检查应用更新")?;
    app.wait_for("软件更新")?;

    // Back to Rules -> Apps tab
    app.press("规则管理")?;
    app.wait_for("应用规则")?;
    app.press("应用规则")?;
    app.wait_for("Code.exe")?;

    // Duplicate rule warning
    app.type_text("id:app-rule-input", "Code.exe")?;
    app.press("添加规则")?;
    app.wait_for("该规则已存在")?;

    // Add valid app rule
    app.clear("id:app-rule-input")?;
    app.type_text("id:app-rule-input", "notepad.exe")?;
    app.press("添加规则")?;
    app.wait_for("notepad.exe")?;

    // Running apps dialog
    app.press("从运行中的应用选择")?;
    app.wait_for("选择运行中的应用")?;
    app.press("显示全部")?;
    app.wait_for("explorer.exe")?;
    app.press("explorer.exe")?;
    app.wait_for_gone("选择运行中的应用", Duration::from_secs(1))?;

    // Sites tab
    app.press("网址规则")?;
    app.wait_for("github.com")?;
    app.type_text("id:site-rule-input", "figma.com")?;
    app.press("添加规则")?;
    app.wait_for("figma.com")?;

    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .any(|(k, v, _)| k == "site" && v == "figma.com")
    );
    Ok(())
}

#[test]
fn statistics_ranges_and_metrics_update() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let mut app = start_app_with(state, MockUpdateDriver::with_update("0.2.0"), 3);

    app.wait_for("id:stats-popups")?;
    assert!(app.screen().matches("id:stats-popups >> 18")?);
    assert!(app.screen().matches("id:stats-extensions >> Translate")?);

    app.press("近 7 天")?;
    app.wait_for("id:stats-popups >> 84")?;

    app.press("近 30 天")?;
    app.wait_for("id:stats-popups >> 300")?;

    app.press("今天")?;
    app.wait_for("id:stats-popups >> 18")?;

    app.press("调用")?;
    app.press("弹出")?;
    Ok(())
}

#[test]
fn preferences_and_about_updater_full_flow() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let driver = MockUpdateDriver::with_update("0.2.0");
    let mut app = start_app_with(
        Arc::clone(&state),
        Arc::clone(&driver) as Arc<dyn UpdateDriver>,
        4,
    );

    app.wait_for("外观与语言")?;
    app.press("id:accent-purple")?;
    app.wait(Duration::from_millis(20))?;
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .any(|(k, v, _)| k == "accent" && v == "purple")
    );

    // Shortcut recorder dialog flow (open -> clear -> confirm empty)
    app.press("id:hotkey-recorder-trigger")?;
    app.wait_for("id:hotkey-recorder-pad")?;
    app.press("清理")?;
    app.wait_for("等待按键输入…")?;
    app.press("确认")?;
    app.wait_for_gone("id:hotkey-recorder-pad", Duration::from_secs(1))?;
    app.wait_for("点击设置快捷键")?;
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .any(|(k, v, en)| k == "shortcut" && v.is_empty() && !*en)
    );

    // Switch to the standalone 2nd tab: 触发与位置
    app.press("触发与位置")?;
    app.wait_for("长按时长")?;
    app.press("label:工具条大小")?;
    app.wait_for("舒适")?;
    app.press("舒适")?;
    app.press("label:点击反馈")?;
    app.wait_for("关闭")?;
    app.press("关闭")?;
    app.press("label:按钮提示速度")?;
    app.wait_for("慢速")?;
    app.press("慢速")?;
    app.press("id:bar-offset-y-inc")?;
    app.press("id:bar-offset-x-inc")?;
    app.wait(Duration::from_millis(20))?;
    {
        let st = state.lock().unwrap();
        assert!(
            st.changes
                .iter()
                .any(|(k, v, en)| k == "barSize" && v == "2" && *en)
        );
        assert!(
            st.changes
                .iter()
                .any(|(k, v, _)| k == "clickFeedback" && v == "0")
        );
        assert!(
            st.changes
                .iter()
                .any(|(k, v, _)| k == "tooltipSpeed" && v == "3")
        );
        assert!(st.changes.iter().any(|(k, v, _)| k == "offset" && v == "9"));
        assert!(
            st.changes
                .iter()
                .any(|(k, v, _)| k == "offsetX" && v == "1")
        );
    }

    // Switch to About & run full check -> download -> install update lifecycle
    assert!(!app.screen().matches("id:update-dot")?);
    assert!(!app.screen().matches("id:about-tab-update-dot")?);
    app.press("关于")?;
    app.wait_for("检查更新")?;
    app.press("检查更新")?;
    app.wait_for("text:/发现新版本/")?;
    app.wait_for("id:update-dot")?;
    app.wait_for("id:about-tab-update-dot")?;

    // Both dots stay visible when switching to another settings sub-tab
    app.press("常规")?;
    app.wait_for("外观与语言")?;
    assert!(app.screen().matches("id:update-dot")?);
    assert!(app.screen().matches("id:about-tab-update-dot")?);

    app.press("关于")?;
    app.wait_for("下载更新")?;
    app.press("下载更新")?;
    app.wait_for("text:/更新已验证/")?;
    app.press("安装并重启")?;
    app.wait(Duration::from_millis(30))?;
    assert!(driver.installed.load(Ordering::Acquire));
    Ok(())
}

#[test]
fn secret_option_masked_input_save_and_clear_works() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    app.wait_for("id:extensions-enabled")?;
    app.press("id:expand-cloud.translate")?;
    app.wait_for("API 密钥")?;
    assert!(!app.shows("暂不支持编辑密钥。"));
    assert!(app.shows("清除"));

    // Mark secret for clearing -> save -> configured flips false & clear button hides
    app.press("清除")?;
    app.wait_for("已标记清除，保存设置后生效。")?;
    app.press("保存设置")?;
    app.wait_for_gone("保存设置", Duration::from_secs(1))?;
    app.wait_for_gone("清除", Duration::from_secs(1))?;

    // Enter a new secret & save -> recorded in backend options payload
    app.type_text("label:API 密钥", "sk-live-test-key")?;
    app.wait_for("保存设置")?;
    app.press("保存设置")?;
    app.wait_for_gone("保存设置", Duration::from_secs(1))?;
    assert!(state.lock().unwrap().changes.iter().any(|(k, v, _)| {
        k == "options" && v.contains("apiKey") && v.contains("sk-live-test-key")
    }));
    Ok(())
}

#[test]
fn list_option_add_edit_icon_picker_and_save_works() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    app.wait_for("id:extensions-enabled")?;
    app.press("id:expand-local.helper")?;
    app.wait_for("常用片段")?;
    app.wait_for("id:list-add-snippets")?;

    // Toggle first item off via per-item switch, add a second row, type content, pick an icon via IconPicker, and save
    app.press("label:启用 片段 #1")?;
    app.press("id:list-add-snippets")?;
    app.wait_for("id:list-item-field-snippets-1-content")?;
    app.type_text("id:list-item-field-snippets-1-content", "会议纪要 {{time}}")?;
    app.press("id:list-item-icon-snippets-1")?;
    app.wait_for("自定义图标")?;
    app.press("id:picker-icon-sparkles")?;
    app.press("保存")?;
    app.wait_for_gone("自定义图标", Duration::from_secs(1))?;

    app.press("保存设置")?;
    app.wait_for_gone("保存设置", Duration::from_secs(1))?;
    assert!(state.lock().unwrap().changes.iter().any(|(k, v, _)| {
        k == "options"
            && serde_json::from_str::<(String, HashMap<String, String>)>(v)
                .ok()
                .and_then(|(_, m)| m.get("snippets").cloned())
                .is_some_and(|s| {
                    s.contains("\"enabled\":false")
                        && s.contains("会议纪要 {{time}}")
                        && s.contains("sparkles")
                })
    }));
    Ok(())
}

#[test]
fn range_and_number_with_unit_controls_work() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.extensions.push(ExtensionItem {
            version: Some("1.0.0".into()),
            online: false,
            id: "local.numeric".into(),
            name: "NumericShowcase".into(),
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            enabled: true,
            builtin: false,
            error: None,
            icon: Some("sliders".into()),
            custom_icon: None,
            default_icon: Some("sliders".into()),
            description: Some("数值与滑块示例".into()),
            fields: vec![
                ExtensionField {
                    id: "port".into(),
                    label: "服务端口".into(),
                    hint: None,
                    kind: "number".into(),
                    value: Some("30020".into()),
                    choices: None,
                    filters: None,
                    configured: false,
                    integer: true,
                    min: Some(1.0),
                    max: Some(65535.0),
                    step: Some(1.0),
                    unit: None,
                    tokens: None,
                    item_label: None,
                    list_fields: None,
                },
                ExtensionField {
                    id: "delay".into(),
                    label: "防抖延迟".into(),
                    hint: None,
                    kind: "range".into(),
                    value: Some("500".into()),
                    choices: None,
                    filters: None,
                    configured: false,
                    integer: true,
                    min: Some(100.0),
                    max: Some(2000.0),
                    step: Some(50.0),
                    unit: Some("ms".into()),
                    tokens: None,
                    item_label: None,
                    list_fields: None,
                },
            ],
            app_filter: None,
            has_settings_ui: false,
        });
    }
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    app.wait_for("id:extensions-enabled")?;
    app.press("id:expand-local.numeric")?;
    app.wait_for("服务端口")?;
    app.wait_for("label:防抖延迟 数值")?;
    app.wait_for("2000 ms")?;

    // Step port up via '+' stepper button and delay up by dragging the slider thumb right
    app.press("id:number-option-port-inc")?;
    app.wait_for("保存设置")?;
    app.drag(
        "label:防抖延迟",
        nsh_core::geometry::point(Points(60.0), Points(0.0)),
        nsh_testing::DragOptions::default(),
    )?;

    app.press("保存设置")?;
    app.wait_for_gone("保存设置", Duration::from_secs(1))?;
    assert!(state.lock().unwrap().changes.iter().any(|(k, v, _)| {
        k == "options"
            && serde_json::from_str::<(String, HashMap<String, String>)>(v)
                .ok()
                .and_then(|(_, m)| {
                    Some((m.get("port")?.clone(), m.get("delay")?.parse::<i64>().ok()?))
                })
                .is_some_and(|(port, delay)| port == "30021" && delay > 500 && delay % 50 == 0)
    }));
    Ok(())
}

#[test]
fn backup_and_cloud_sync_ui_flow() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        4,
    );

    // Switch from 常规设置 to 备份与同步
    app.wait_for("外观与语言")?;
    app.press("备份与同步")?;
    app.wait_for("本地备份与恢复")?;
    app.wait_for("id:webdav-url-input")?;

    // Local export & open data folder
    app.press("id:backup-export-btn")?;
    app.wait_for("text:/备份已导出/")?;
    app.press("id:backup-open-dir-btn")?;

    // Switch cloud provider to S3, verify tab persists across settings tab switches
    app.press("S3")?;
    app.wait_for("id:s3-endpoint-input")?;
    app.press("常规")?;
    app.wait_for("外观与语言")?;
    app.press("备份与同步")?;
    app.wait_for("id:s3-endpoint-input")?;
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .any(|(k, v, en)| k == "cloudProvider" && v == "1" && *en)
    );
    app.type_text("id:s3-endpoint-input", "https://r2.example.com")?;
    app.type_text("id:s3-bucket-input", "mioclip-backup")?;
    app.press("id:cloud-save-btn")?;
    app.wait_for("配置已保存")?;
    app.press("id:cloud-test-btn")?;
    app.wait_for("text:/连接成功/")?;
    app.press("id:cloud-restore-btn")?;
    app.wait_for("确认恢复备份")?;
    app.wait_for("DESKTOP-TEST")?;
    app.press("id:restore-confirm-btn")?;
    app.wait_for("text:/恢复成功/")?;

    // Clear remote confirmation modal
    app.press("id:cloud-clear-btn")?;
    app.wait_for("确认清空云端备份")?;
    app.press("id:clear-confirm-btn")?;
    app.wait_for("云端备份已清空")?;

    let ops = state.lock().unwrap().cloud_ops.clone();
    assert!(ops.contains(&"export:false".to_owned()));
    assert!(ops.contains(&"open_data_dir".to_owned()));
    assert!(ops.contains(&"save:s3".to_owned()));
    assert!(ops.contains(&"test:s3".to_owned()));
    assert!(ops.contains(&"inspect:s3".to_owned()));
    assert!(ops.contains(&"restore:s3".to_owned()));
    assert!(ops.contains(&"clear:s3".to_owned()));
    Ok(())
}

#[test]
fn primary_action_left_click_and_right_click_submenu_work() -> Result<(), String> {
    let mut app = start_viewport::<mioclip_app::PopClipParityOverlayFixture>();
    app.wait_for("label:Quick Search")?;

    // Left click on primary+submenu runs primary action directly without opening submenu.
    app.press("label:Quick Search")?;
    app.wait_for("text:last-action:0")?;

    // Right click on primary+submenu opens dropdown; selecting GitHub runs child id 11.
    app.right_click("label:Quick Search")?;
    app.wait_for("Bing")?;
    app.wait_for("GitHub")?;
    app.press("GitHub")?;
    app.wait_for("text:last-action:11")?;

    // Pure submenu ignores click (no action runs) and opens on hover; selecting Lower runs child id 21.
    app.press("label:Cases")?;
    app.wait(Duration::from_millis(40))?;
    assert!(app.screen().matches("text:last-action:11")?);
    app.hover("label:Cases")?;
    app.wait_for("Upper")?;
    app.wait_for("Lower")?;
    app.press("Lower")?;
    app.wait_for("text:last-action:21")?;
    Ok(())
}

#[test]
fn large_type_and_preview_result_bubbles_render_and_copy() -> Result<(), String> {
    let mut app = start_viewport::<mioclip_app::PopClipParityOverlayFixture>();
    app.wait_for("id:show-large-btn")?;

    app.press("id:show-large-btn")?;
    app.wait_for("id:result-bubble")?;
    app.wait_for("408")?;
    app.press("id:result-copy-btn")?;
    app.wait_for("text:copied:408")?;
    app.press("id:result-close-btn")?;
    app.wait_for_gone("id:result-bubble", Duration::from_secs(1))?;

    app.press("id:show-preview-btn")?;
    app.wait_for("id:result-bubble")?;
    app.wait_for("text:/Line 14/")?;
    app.wait_for("id:result-paste-btn")?;
    app.press("id:result-paste-btn")?;
    app.wait_for("text:/pasted:Line 0/")?;
    app.press("id:result-close-btn")?;
    app.wait_for_gone("id:result-bubble", Duration::from_secs(1))?;

    app.press("id:show-fail-pill-btn")?;
    app.wait_for("id:result-bubble")?;
    app.wait_for("操作失败")?;
    Ok(())
}

#[test]
fn extensions_nested_folders_tree_and_settings_modal_work() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    // Create root folder via `+` menu -> directly creates and selects row without opening modal.
    app.wait_for("id:ext-add-menu")?;
    app.press("id:ext-add-menu")?;
    app.wait_for("id:ext-new-folder-btn")?;
    app.press("id:ext-new-folder-btn")?;
    app.wait_for("id:row-mioclip.folder.1")?;
    app.wait_for_gone("id:ext-settings-modal", Duration::from_secs(1))?;
    // Empty folder hides its expand/collapse chevron.
    app.wait_for_gone("id:toggle-folder-mioclip.folder.1", Duration::from_secs(1))?;

    // Open streamlined Folder Modal (rename, change icon, delete only).
    app.press("id:expand-mioclip.folder.1")?;
    app.wait_for("id:ext-settings-modal")?;
    app.wait_for("id:modal-icon-btn")?;
    app.wait_for("id:delete-mioclip.folder.1")?;
    app.wait_for("保存名称")?;

    // Rename root folder to "工具箱".
    app.clear("id:folder-name-mioclip.folder.1")?;
    app.type_text("id:folder-name-mioclip.folder.1", "工具箱")?;
    app.press("保存名称")?;
    app.wait_for("id:extensions-enabled >> 工具箱")?;
    app.press("id:settings-modal-close")?;
    app.wait_for_gone("id:ext-settings-modal", Duration::from_secs(1))?;

    // Delete folder via the streamlined modal.
    app.press("id:expand-mioclip.folder.1")?;
    app.wait_for("id:ext-settings-modal")?;
    app.press("id:delete-mioclip.folder.1")?;
    app.wait_for_gone("id:ext-settings-modal", Duration::from_secs(1))?;
    app.wait_for_gone("工具箱", Duration::from_secs(1))?;

    let changes = state.lock().unwrap().changes.clone();
    assert!(
        changes
            .iter()
            .any(|(k, v, _)| k == "folderCreate" && v.is_empty())
    );
    assert!(
        changes
            .iter()
            .any(|(k, v, _)| k == "folderRename" && v.contains("工具箱"))
    );
    assert!(
        changes
            .iter()
            .any(|(k, v, _)| k == "folderDelete" && v == "mioclip.folder.1")
    );
    Ok(())
}

#[test]
fn extensions_direct_row_drag_nests_into_folder() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    // Create a folder at row 0 via `+` menu (directly created and selected, no modal).
    app.wait_for("id:ext-add-menu")?;
    app.press("id:ext-add-menu")?;
    app.wait_for("id:ext-new-folder-btn")?;
    app.press("id:ext-new-folder-btn")?;
    app.wait_for("id:row-mioclip.folder.1")?;

    // Tree order: [mioclip.folder.1 (0), builtin.copy (1), cloud.translate (2), local.helper (3)].
    // Drag Translate directly (no grip button) upward onto folder center (-64px).
    app.wait_for("id:row-cloud.translate")?;
    app.drag(
        "id:row-cloud.translate",
        nsh_engine::geometry::point(
            nsh_engine::geometry::Points(0.0),
            nsh_engine::geometry::Points(-64.0),
        ),
        nsh_testing::DragOptions::default(),
    )?;
    app.wait(Duration::from_millis(50))?;

    let parent = state
        .lock()
        .unwrap()
        .snapshot
        .extensions
        .iter()
        .find(|e| e.id == "cloud.translate")
        .and_then(|e| e.parent_folder.clone());
    assert_eq!(parent.as_deref(), Some("mioclip.folder.1"));

    // Collapsing the folder hides Translate.
    app.press("id:toggle-folder-mioclip.folder.1")?;
    app.wait_for_gone("Translate", Duration::from_secs(1))?;
    Ok(())
}

#[test]
fn overview_preview_expands_nested_folder_and_right_click_submenu() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    state.lock().unwrap().snapshot.preview = Some(vec![
        ActionOffer {
            title: "Tools".into(),
            icon: Some("folder".into()),
            separator: false,
            deferred_wait: false,
            has_submenu: true,
            primary_action: false,
            submenu: vec![mioclip_app::backend::MenuEntry {
                id: 1,
                title: "Sub".into(),
                icon: Some("folder".into()),
                separator: false,
                deferred_wait: false,
                primary_action: false,
                children: vec![mioclip_app::backend::MenuEntry {
                    id: 2,
                    title: "Leaf".into(),
                    icon: None,
                    separator: false,
                    deferred_wait: false,
                    primary_action: false,
                    children: vec![],
                }],
            }],
        },
        ActionOffer {
            title: "Search".into(),
            icon: Some("search".into()),
            separator: false,
            deferred_wait: false,
            has_submenu: true,
            primary_action: true,
            submenu: vec![mioclip_app::backend::MenuEntry {
                id: 3,
                title: "Bing".into(),
                icon: None,
                separator: false,
                deferred_wait: false,
                primary_action: false,
                children: vec![],
            }],
        },
    ]);
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        0,
    );

    app.wait_for("id:overview-toolbar-preview")?;
    app.hover("label:Tools")?;
    app.wait_for("id:dropdown-panel-0")?;
    app.hover("label:Sub")?;
    app.wait_for("id:dropdown-panel-1")?;
    app.wait_for("Leaf")?;

    app.right_click("label:Search")?;
    app.wait_for("id:dropdown-panel-0")?;
    app.wait_for("Bing")?;
    Ok(())
}

#[test]
fn extensions_active_inactive_sections_collapse_toggle_and_version_error() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    state
        .lock()
        .unwrap()
        .snapshot
        .extensions
        .push(ExtensionItem {
            version: Some("1.0.0".into()),
            online: false,
            id: "cloud.future".into(),
            name: "FutureExt".into(),
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            enabled: false,
            builtin: false,
            error: Some("需要 MioClip v0.9.0 或更高版本 / Requires MioClip v0.9.0 or later".into()),
            icon: Some("sparkles".into()),
            custom_icon: None,
            default_icon: Some("sparkles".into()),
            description: None,
            fields: Vec::new(),
            app_filter: None,
            has_settings_ui: false,
        });
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );

    app.wait_for("id:extensions-enabled")?;
    assert!(app.screen().matches("id:extensions-enabled >> Translate")?);
    assert!(
        app.screen()
            .matches("id:extensions-disabled >> LocalHelper")?
    );
    assert!(
        app.screen()
            .matches("id:extensions-disabled >> FutureExt")?
    );
    assert!(
        app.screen()
            .matches("id:extensions-disabled >> text:/v0\\.9\\.0/")?
    );
    assert!(app.screen().matches("id:delete-cloud.future")?);

    // Collapse & expand the inactive section.
    app.press("id:extensions-disabled-toggle")?;
    app.wait_for_gone("id:extensions-disabled", Duration::from_secs(1))?;
    app.press("id:extensions-disabled-toggle")?;
    app.wait_for("id:extensions-disabled >> LocalHelper")?;

    // Enabling LocalHelper moves it up into the active section.
    app.press("label:LocalHelper")?;
    app.wait_for("id:extensions-enabled >> LocalHelper")?;
    Ok(())
}

#[test]
fn installer_shows_upgrade_required_modal_and_jumps_to_updates() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.9.0"),
        1,
    );

    app.wait_for("id:installer-add")?;
    app.press("id:installer-add")?;
    app.wait_for("从链接安装")?;
    app.press("从链接安装")?;
    app.wait_for("id:installer-url-input")?;
    app.type_text(
        "id:installer-url-input",
        "https://example.com/needs-upgrade.mioclipextz",
    )?;
    app.press("检查扩展")?;

    app.wait_for("id:installer-upgrade-modal")?;
    app.wait_for("需要更新 MioClip")?;
    app.wait_for("text:/v0\\.9\\.0/")?;

    app.press("id:installer-upgrade-go")?;
    app.wait_for_gone("id:installer-upgrade-modal", Duration::from_secs(1))?;
    app.wait_for("关于")?;
    Ok(())
}

#[test]
fn extensions_center_handles_large_list_search_and_folder_ops() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut s = state.lock().unwrap();
        let mut exts = vec![ExtensionItem {
            version: None,
            online: false,
            id: "mioclip.folder.big".into(),
            name: "BigFolder".into(),
            separator: false,
            folder: true,
            folder_items: vec!["ext.bulk.001".into(), "ext.bulk.002".into()],
            parent_folder: None,
            enabled: true,
            builtin: false,
            error: None,
            icon: Some("folder".into()),
            custom_icon: None,
            default_icon: Some("folder".into()),
            description: None,
            fields: Vec::new(),
            app_filter: None,
            has_settings_ui: false,
        }];
        for i in 1..=249_usize {
            let parent = if i <= 2 {
                Some("mioclip.folder.big".to_owned())
            } else {
                None
            };
            exts.push(ExtensionItem {
                version: Some("1.0.0".into()),
                online: false,
                id: format!("ext.bulk.{i:03}"),
                name: format!("BulkExt {i:03}"),
                separator: false,
                folder: false,
                folder_items: Vec::new(),
                parent_folder: parent,
                enabled: i <= 210 || i == 220,
                builtin: false,
                error: None,
                icon: None,
                custom_icon: None,
                default_icon: None,
                description: Some(format!("Synthetic item #{i}")),
                fields: Vec::new(),
                app_filter: None,
                has_settings_ui: false,
            });
        }
        s.snapshot.extensions = exts;
    }

    let t0 = std::time::Instant::now();
    let mut app = start_app_with(
        Arc::clone(&state),
        MockUpdateDriver::with_update("0.2.0"),
        1,
    );
    app.wait_for("id:extensions-enabled")?;
    app.wait_for("id:row-mioclip.folder.big")?;
    let mount_ms = t0.elapsed().as_millis();

    // Debounced search for item #220.
    let t_search = std::time::Instant::now();
    app.type_text("id:ext-search", "BulkExt 220")?;
    app.wait_for("id:row-ext.bulk.220")?;
    let search_ms = t_search.elapsed().as_millis();

    // Clear search immediately restores the normal tree view.
    app.clear("id:ext-search")?;
    app.wait_for("id:row-mioclip.folder.big")?;

    // Collapse & expand folder hides/shows child rows.
    app.wait_for("id:row-ext.bulk.001")?;
    app.press("id:toggle-folder-mioclip.folder.big")?;
    app.wait_for_gone("id:row-ext.bulk.001", Duration::from_secs(1))?;
    app.press("id:toggle-folder-mioclip.folder.big")?;
    app.wait_for("id:row-ext.bulk.001")?;

    // Drag BulkExt 003 (row 3) upward onto BigFolder (row 0, center delta ~ -96px).
    app.wait_for("id:row-ext.bulk.003")?;
    app.drag(
        "id:row-ext.bulk.003",
        nsh_engine::geometry::point(
            nsh_engine::geometry::Points(0.0),
            nsh_engine::geometry::Points(-96.0),
        ),
        nsh_testing::DragOptions::default(),
    )?;
    app.wait(Duration::from_millis(50))?;
    let moved_parent = state
        .lock()
        .unwrap()
        .snapshot
        .extensions
        .iter()
        .find(|e| e.id == "ext.bulk.003")
        .and_then(|e| e.parent_folder.clone());
    assert_eq!(moved_parent.as_deref(), Some("mioclip.folder.big"));

    // Mutate an unrelated snapshot field and verify list remains intact.
    if let Some(stats) = state.lock().unwrap().snapshot.today_stats.as_mut() {
        stats.popups += 1;
    }
    app.wait(Duration::from_millis(20))?;
    assert!(app.screen().matches("id:row-mioclip.folder.big")?);

    eprintln!("BENCH_250_ITEMS mount_ms={mount_ms} search_ms={search_ms}");
    Ok(())
}

#[test]
fn streaming_ai_sse_updates_result_bubble_live_and_cancels_cleanly() -> Result<(), String> {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    use mioclip_app::ui::action_bar::{
        ActionBarState, BarPlace, ResultBubbleState, ResultCopyPayload, SelectionBarController,
        selection_bar_overlay,
    };
    use nsh_core::prelude::*;

    fn spawn_sse_server(
        chunks: Vec<Vec<u8>>,
        delay: Duration,
        sent_counter: Arc<AtomicUsize>,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind sse test server");
        let port = listener.local_addr().expect("local addr").port();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 2048];
                let _ = stream.read(&mut req);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
                );
                let _ = stream.flush();
                for (idx, chunk) in chunks.into_iter().enumerate() {
                    if idx > 0 {
                        std::thread::sleep(delay);
                    }
                    if stream.write_all(&chunk).is_err() || stream.flush().is_err() {
                        break;
                    }
                    sent_counter.fetch_add(1, Ordering::Release);
                }
            }
        });
        format!("http://127.0.0.1:{port}/v1/chat/completions")
    }

    fn make_stream_js(url: &str) -> String {
        format!(
            r#"
let buf = "";
let answer = "";
mioclip.fetch({url_json}, {{
    method: "POST",
    headers: {{ "Content-Type": "application/json" }},
    body: JSON.stringify({{ model: "test", stream: true, messages: [{{ role: "user", content: mioclip.input.text }}] }}),
    onChunk(chunk) {{
        buf += chunk;
        const lines = buf.split("\n");
        buf = lines.pop() || "";
        for (const line of lines) {{
            if (!line.startsWith("data: ")) continue;
            const data = line.slice(6).trim();
            if (data === "[DONE]") return false;
            try {{
                const delta = JSON.parse(data).choices?.[0]?.delta?.content;
                if (delta) {{
                    answer += delta;
                    mioclip.showText(answer, {{ preview: true, pastable: true }});
                }}
            }} catch (_) {{}}
        }}
    }}
}});
"#,
            url_json = serde_json::to_string(url).unwrap()
        )
    }

    // Split UTF-8 bytes of "流式输出完成" right across chunk boundaries.
    let e1 = b"data: {\"choices\":[{\"delta\":{\"content\":\"\xe4\xbd\xa0\xe5\xa5\xbd\"}}]}\n\n"
        .to_vec();
    let e2_full = "data: {\"choices\":[{\"delta\":{\"content\":\"，世界！\"}}]}\n\n".as_bytes();
    let e2a = e2_full[..45].to_vec();
    let e2b = e2_full[45..].to_vec();
    let e3_full = "data: {\"choices\":[{\"delta\":{\"content\":\"流式输出完成\"}}]}\n\n".as_bytes();
    let e3a = e3_full[..43].to_vec();
    let e3b = e3_full[43..].to_vec();
    let done = b"data: [DONE]\n\n".to_vec();

    let sent_a = Arc::new(AtomicUsize::new(0));
    let url_a = spawn_sse_server(
        vec![e1, e2a, e2b, e3a, e3b, done],
        Duration::from_millis(45),
        Arc::clone(&sent_a),
    );
    let js_a = make_stream_js(&url_a);

    let sent_b = Arc::new(AtomicUsize::new(0));
    let slow_chunks: Vec<Vec<u8>> = (1..=15)
        .map(|i| {
            format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"第{i}段 \"}}}}]}}\n\n")
                .into_bytes()
        })
        .collect();
    let url_b = spawn_sse_server(slow_chunks, Duration::from_millis(70), Arc::clone(&sent_b));
    let js_b = make_stream_js(&url_b);

    let live_updates = Arc::new(AtomicUsize::new(0));
    let live_updates_ui = Arc::clone(&live_updates);
    let cancel_b_flag = Arc::new(AtomicBool::new(false));
    let cancel_b_ui = Arc::clone(&cancel_b_flag);

    let fixture_id = register_test_fixture(move || {
        mioclip_app::i18n::set_language(0);
        let actions = signal(ActionBarState {
            x: 200.0,
            y: 120.0,
            rev: 1,
            place: BarPlace::Below,
            labels: Vec::new(),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        });
        let result: Signal<Option<ResultBubbleState>> = signal(None);
        let open_path: Signal<Vec<usize>> = signal(Vec::new());
        let last_copied: Signal<String> = signal(String::new());
        let active_cancel: Stored<Option<Arc<AtomicBool>>> = stored(None);
        let rev_seq: Stored<u32> = stored(1);
        let (tx, rx) = async_channel::unbounded::<(String, bool, bool, bool, Arc<AtomicBool>)>();
        let rx_pump = rx.clone();

        spawn(async move {
            while let Ok((txt, pastable, large, preview, cancel)) = rx_pump.recv().await {
                if cancel.load(Ordering::Acquire) {
                    continue;
                }
                let next_rev = rev_seq.with(|r| {
                    *r += 1;
                    *r
                });
                let _ = result.try_set(Some(ResultBubbleState {
                    x: 200.0,
                    y: 120.0,
                    rev: next_rev,
                    place: BarPlace::Below,
                    text: txt,
                    ok: true,
                    pastable,
                    large,
                    preview,
                    image_svg: None,
                    image_data_uri: None,
                    image_file_path: None,
                    image_size: None,
                    bubble_id: 0,
                    window: Default::default(),
                    card: None,
                    work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
                }));
            }
        });

        let ctrl = SelectionBarController::new();
        let js_a_click = js_a.clone();
        let tx_a = tx.clone();
        let live_a = Arc::clone(&live_updates_ui);

        let js_b_click = js_b.clone();
        let tx_b = tx.clone();
        let cancel_b_btn = Arc::clone(&cancel_b_ui);

        let start_stream =
            move |script: String,
                  tx_chan: async_channel::Sender<(String, bool, bool, bool, Arc<AtomicBool>)>,
                  cancel: Arc<AtomicBool>,
                  counter: Option<Arc<AtomicUsize>>| {
                let _ = active_cancel.try_with(|slot| *slot = Some(Arc::clone(&cancel)));
                std::thread::spawn(move || {
                    let c_live = Arc::clone(&cancel);
                    let live_cb: mioclip_exec::LiveShowCallback =
                        Arc::new(move |text, pastable, large, preview, _window| {
                            if c_live.load(Ordering::Acquire) {
                                return;
                            }
                            if let Some(cnt) = &counter {
                                cnt.fetch_add(1, Ordering::Release);
                            }
                            let _ = tx_chan.send_blocking((
                                text,
                                pastable,
                                large,
                                preview,
                                Arc::clone(&c_live),
                            ));
                        });
                    let opts = std::collections::HashMap::new();
                    let inv = mioclip_exec::Invocation {
                        full_text: "hello",
                        matched: "hello",
                        html: None,
                        markdown: None,
                        options: &opts,
                        boolean_options: None,
                        number_options: None,
                        item: None,
                        modifiers: mioclip_ext::keycombo::Modifiers::default(),
                        can_paste: true,
                        can_cut: false,
                        app_name: "test",
                        process: "test.exe",
                        copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
                        paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
                        paste_settle_ms: None,
                    };
                    let action = mioclip_ext::CompiledAction {
                        title: "AI Stream".into(),
                        identifier: None,
                        icon: None,
                        matcher: mioclip_ext::Matcher::default(),
                        kind: mioclip_ext::runtime::CompiledKind::JavaScript {
                            source: mioclip_ext::ScriptSource::Inline(script),
                        },
                        before: None,
                        after: None,
                        stay_visible: false,
                        capture_html: false,
                        restore_pasteboard: false,
                        from_option: None,
                        icon_field: None,
                        title_field: None,
                        submenu_option: None,
                        auto_unwrap: true,
                        submenu: Vec::new(),
                        base: None,
                    };
                    let _ = mioclip_exec::with_cancel(cancel, || {
                        mioclip_exec::with_live_show(live_cb, || mioclip_exec::run(&action, &inv))
                    });
                });
            };

        let start_a = start_stream;
        let start_b = start_stream;

        view()
            .w(px(640.0))
            .h(px(420.0))
            .gap(px(8.0))
            .child(
                view()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        nsh_base::button()
                            .test_id("start-sse-a")
                            .on_press(move || {
                                let cancel = Arc::new(AtomicBool::new(false));
                                start_a(
                                    js_a_click.clone(),
                                    tx_a.clone(),
                                    cancel,
                                    Some(Arc::clone(&live_a)),
                                );
                            })
                            .child(text("StartA")),
                    )
                    .child(
                        nsh_base::button()
                            .test_id("start-sse-b")
                            .on_press(move || {
                                cancel_b_btn.store(false, Ordering::Release);
                                start_b(
                                    js_b_click.clone(),
                                    tx_b.clone(),
                                    Arc::clone(&cancel_b_btn),
                                    None,
                                );
                            })
                            .child(text("StartB")),
                    )
                    .child(text(move || format!("copied:{}", last_copied.get()))),
            )
            .child(selection_bar_overlay(
                actions,
                result,
                open_path,
                signal(false),
                ctrl,
                || 0,
                || 2,
                || 1,
                || 1.0,
                |_| {},
                move || {
                    let _ = active_cancel.try_with(|slot| {
                        if let Some(f) = slot.take() {
                            f.store(true, Ordering::Release);
                        }
                    });
                },
                move |payload| {
                    let _ = active_cancel.try_with(|slot| {
                        if let Some(f) = slot.take() {
                            f.store(true, Ordering::Release);
                        }
                    });
                    if let ResultCopyPayload::Text(t) = payload {
                        last_copied.set(t);
                    }
                    result.set(None);
                },
                |_| {},
                |_| {},
                move || {
                    let _ = active_cancel.try_with(|slot| {
                        if let Some(f) = slot.take() {
                            f.store(true, Ordering::Release);
                        }
                    });
                    result.set(None);
                },
            ))
            .into_element()
    });

    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: fixture_id }
    })))
    .expect("start streaming fixture");

    // Part A: progressive OpenAI SSE stream with split UTF-8 bytes
    app.wait_for("id:start-sse-a")?;
    app.press("id:start-sse-a")?;
    app.wait_for("id:result-bubble")?;
    app.wait_for("text:/你好/")?;
    app.wait_for("text:/你好，世界！流式输出完成/")?;
    assert!(
        live_updates.load(Ordering::Acquire) >= 3,
        "expected >= 3 live updates, got {}",
        live_updates.load(Ordering::Acquire)
    );
    app.press("id:result-copy-btn")?;
    app.wait_for("text:copied:你好，世界！流式输出完成")?;
    app.wait_for_gone("id:result-bubble", Duration::from_secs(1))?;

    // Part B: mid-stream cancellation via close button
    app.press("id:start-sse-b")?;
    app.wait_for("id:result-bubble")?;
    app.wait_for("text:/第1段/")?;
    app.press("id:result-close-btn")?;
    app.wait_for_gone("id:result-bubble", Duration::from_secs(1))?;
    app.wait(Duration::from_millis(350))?;
    assert!(
        cancel_b_flag.load(Ordering::Acquire),
        "close button should flip cancel flag"
    );
    assert!(
        !app.screen().matches("id:result-bubble")?,
        "result bubble must not re-open after mid-stream cancel"
    );
    let sent_count = sent_b.load(Ordering::Acquire);
    assert!(
        sent_count < 15,
        "expected stream to abort early, but server sent {sent_count}/15 chunks"
    );

    Ok(())
}
