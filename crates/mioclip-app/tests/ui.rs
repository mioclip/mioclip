//! Full headless UI integration tests for MioClip.

use std::{
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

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

fn desktop_config(root: nsh_engine::Root) -> EngineConfig {
    let mut cfg = EngineConfig {
        viewport: Size::new(Points(960.0), Points(660.0)),
        ..EngineConfig::new(root)
    };
    cfg.environment.os = Os::Windows;
    cfg
}

fn start_viewport<T: nsh_core::element::Component<Props = mioclip_app::EmptyProps> + 'static>()
-> Headless {
    Headless::start(desktop_config(windowed_root::<T>())).expect("start headless component")
}

#[derive(Default)]
struct MockState {
    snapshot: AppSnapshot,
    changes: Vec<(String, String, bool)>,
    uninstalled: Vec<String>,
    installed_urls: Vec<String>,
    batch_confirmed: usize,
    batch_selected_ids: Vec<Vec<String>>,
    batch_preview_override: Option<BatchUpdatePreview>,
    sub_mutations: Vec<(String, String, String, bool)>,
    running_visible: Vec<String>,
    running_all: Vec<String>,
    cloud_config: Option<CloudSyncPublicConfig>,
    cloud_ops: Vec<String>,
    store_catalog: Vec<StoreExtensionItem>,
    store_installed: Vec<(String, String)>,
    store_fetch_calls: Vec<bool>,
    store_return_stale_once: bool,
    source_views: HashMap<String, ExtensionSourceView>,
    opened_extension_folders: Vec<String>,
    diag_log_path: Option<std::path::PathBuf>,
    diag_read_count: usize,
    copied_texts: Vec<String>,
    needs_ax_permission: bool,
    grant_ax_on_open: bool,
    ax_settings_opened: usize,
    settings_ui_doc: Option<mioclip_exec::ui::ResultCardDoc>,
    settings_ui_events: Vec<String>,
    ext_data_bytes: HashMap<String, u64>,
}

struct MockBackend {
    state: Arc<Mutex<MockState>>,
}

impl MockBackend {
    fn new(state: Arc<Mutex<MockState>>) -> Rc<Self> {
        Rc::new(Self { state })
    }

    fn with_sample_data() -> Arc<Mutex<MockState>> {
        Arc::new(Mutex::new(MockState {
            snapshot: sample_snapshot(),
            running_visible: vec!["notepad.exe".into(), "code.exe".into()],
            running_all: vec![
                "notepad.exe".into(),
                "code.exe".into(),
                "explorer.exe".into(),
                "svchost.exe".into(),
            ],
            ..MockState::default()
        }))
    }
}

fn sample_snapshot() -> AppSnapshot {
    AppSnapshot {
        language: 1,
        appearance: 1,
        click_feedback: 1,
        tooltip_speed: 2,
        bar_size: 1,
        bar_max_items: 0,
        ui_scale: 0,
        cloud_provider: 0,
        offset: 8,
        offset_x: 0,
        hotkey: "Ctrl+Alt+Q".to_owned(),
        update_priority: "mirror".to_owned(),
        shortcut_enabled: true,
        accent: "blue".to_owned(),
        material: "window".to_owned(),
        silent_start: false,
        check_ext_updates_on_startup: true,
        verbose_diag_log: false,
        auto: true,
        hold: true,
        fallback: true,
        delay: 500,
        extensions: vec![
            ExtensionItem {
                version: Some("1.0.0".into()),
                online: false,
                id: "builtin.copy".into(),
                name: "复制".into(),
                separator: false,
                folder: false,
                folder_items: Vec::new(),
                parent_folder: None,
                enabled: true,
                builtin: true,
                error: None,
                icon: Some("copy".into()),
                custom_icon: None,
                default_icon: Some("copy".into()),
                description: Some("复制所选文本到剪贴板".into()),
                fields: vec![],
                app_filter: None,
                has_settings_ui: false,
            },
            ExtensionItem {
                version: Some("1.2.0".into()),
                online: true,
                id: "cloud.translate".into(),
                name: "Translate".into(),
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
                description: Some("翻译所选文本".into()),
                fields: vec![
                    ExtensionField {
                        id: "engine".into(),
                        label: "搜索引擎".into(),
                        hint: None,
                        kind: "choice".into(),
                        value: Some("google".into()),
                        choices: Some(vec![
                            ChoiceItem {
                                label: "Google".into(),
                                value: "google".into(),
                            },
                            ChoiceItem {
                                label: "DeepL".into(),
                                value: "deepl".into(),
                            },
                        ]),
                        filters: None,
                        configured: false,
                        integer: false,
                        min: None,
                        max: None,
                        step: None,
                        unit: None,
                        tokens: None,
                        item_label: None,
                        list_fields: None,
                    },
                    ExtensionField {
                        id: "auto_copy".into(),
                        label: "自动复制译文".into(),
                        hint: None,
                        kind: "toggle".into(),
                        value: Some("0".into()),
                        choices: None,
                        filters: None,
                        configured: false,
                        integer: false,
                        min: None,
                        max: None,
                        step: None,
                        unit: None,
                        tokens: None,
                        item_label: None,
                        list_fields: None,
                    },
                    ExtensionField {
                        id: "note".into(),
                        label: "Prompt".into(),
                        hint: None,
                        kind: "text".into(),
                        value: Some("default".into()),
                        choices: None,
                        filters: None,
                        configured: false,
                        integer: false,
                        min: None,
                        max: None,
                        step: None,
                        unit: None,
                        tokens: None,
                        item_label: None,
                        list_fields: None,
                    },
                    ExtensionField {
                        id: "apiKey".into(),
                        label: "API 密钥".into(),
                        hint: None,
                        kind: "secret".into(),
                        value: None,
                        choices: None,
                        filters: None,
                        configured: true,
                        integer: false,
                        min: None,
                        max: None,
                        step: None,
                        unit: None,
                        tokens: None,
                        item_label: None,
                        list_fields: None,
                    },
                ],
                app_filter: None,
                has_settings_ui: false,
            },
            ExtensionItem {
                version: Some("0.9.0".into()),
                online: false,
                id: "local.helper".into(),
                name: "LocalHelper".into(),
                separator: false,
                folder: false,
                folder_items: Vec::new(),
                parent_folder: None,
                enabled: false,
                builtin: false,
                error: None,
                icon: Some("sparkles".into()),
                custom_icon: None,
                default_icon: Some("sparkles".into()),
                description: Some("本地工具扩展".into()),
                fields: vec![ExtensionField {
                    id: "snippets".into(),
                    label: "常用片段".into(),
                    hint: None,
                    kind: "list".into(),
                    value: Some(r#"[{"icon":"clock","content":"{{time}}"}]"#.into()),
                    choices: None,
                    filters: None,
                    configured: false,
                    integer: false,
                    min: None,
                    max: None,
                    step: None,
                    unit: None,
                    tokens: None,
                    item_label: Some("片段".into()),
                    list_fields: Some(vec![
                        ListSubField {
                            id: "icon".into(),
                            label: "外观".into(),
                            placeholder: None,
                            kind: "icon".into(),
                            choices: None,
                            filters: None,
                            default_value: None,
                            required: false,
                            fallback_field: Some("content".into()),
                            integer: false,
                            min: None,
                            max: None,
                            step: None,
                            unit: None,
                            tokens: None,
                        },
                        ListSubField {
                            id: "content".into(),
                            label: "内容".into(),
                            placeholder: Some("支持 {{time}}".into()),
                            kind: "multiline".into(),
                            choices: None,
                            filters: None,
                            default_value: None,
                            required: true,
                            fallback_field: None,
                            integer: false,
                            min: None,
                            max: None,
                            step: None,
                            unit: None,
                            tokens: None,
                        },
                    ]),
                }],
                app_filter: None,
                has_settings_ui: false,
            },
        ],
        preview: Some(vec![
            ActionOffer {
                title: "复制".into(),
                icon: Some("copy".into()),
                separator: false,
                deferred_wait: false,
                has_submenu: false,
                primary_action: false,
                submenu: Vec::new(),
            },
            ActionOffer {
                title: "Translate".into(),
                icon: Some("translate".into()),
                separator: false,
                deferred_wait: false,
                has_submenu: false,
                primary_action: false,
                submenu: Vec::new(),
            },
        ]),
        apps: vec![AppRuleItem {
            pattern: "Code.exe".into(),
            mode: "pure_uia".into(),
        }],
        sites: vec!["github.com".into()],
        subscriptions: vec![RuleSubscriptionView {
            id: "official".into(),
            name: "官方精选规则".into(),
            description: "内置常用软件适配与网址排除规则".into(),
            author: Some("MioClip".into()),
            homepage: None,
            version: "2026.1".into(),
            url: Some(
                "https://raw.githubusercontent.com/MioClip/MioClipRules/main/rules.miocliprules"
                    .into(),
            ),
            is_local: false,
            enabled: true,
            last_synced_ms: Some(1_700_000_000_000),
            last_error: None,
            last_error_code: None,
            active_count: 1,
            total_count: 2,
            incompatible_count: 1,
            rules: vec![
                RuleItemView {
                    id: "vscode-adapter".into(),
                    name: "VS Code 深度适配".into(),
                    description: "".into(),
                    kind: "adapter".into(),
                    mode: Some("pure_uia".into()),
                    enabled: true,
                    status: "active".into(),
                    compat_reason: None,
                    required_version: None,
                    summary: "Code.exe".into(),
                },
                RuleItemView {
                    id: "future-rule".into(),
                    name: "Future Adapter".into(),
                    description: "".into(),
                    kind: "adapter".into(),
                    mode: None,
                    enabled: true,
                    status: "incompatible".into(),
                    compat_reason: Some("Requires newer MioClip version".into()),
                    required_version: Some("9.9.0".into()),
                    summary: "future.exe".into(),
                },
            ],
        }],
        active_rule_count: Some(1),
        today_stats: Some(TodayStats {
            popups: 18,
            runs: 9,
            extensions: HashMap::from([("cloud.translate".into(), 6), ("builtin.copy".into(), 3)]),
        }),
        can_undo_layout: false,
        can_redo_layout: false,
        store_sources: Vec::new(),
    }
}

impl AppBackend for MockBackend {
    fn snapshot(&self) -> AppSnapshot {
        self.state.lock().unwrap().snapshot.clone()
    }

    fn change(&self, key: &str, value: &str, enabled: bool) -> String {
        let mut st = self.state.lock().unwrap();
        st.changes.push((key.to_owned(), value.to_owned(), enabled));
        match key {
            "auto" => st.snapshot.auto = enabled,
            "hold" => st.snapshot.hold = enabled,
            "fallback" => st.snapshot.fallback = enabled,
            "silentStart" => st.snapshot.silent_start = enabled,
            "checkExtUpdatesOnStartup" => st.snapshot.check_ext_updates_on_startup = enabled,
            "verboseDiagLog" => st.snapshot.verbose_diag_log = enabled,
            "clickFeedback" => st.snapshot.click_feedback = value.parse().unwrap_or(1),
            "tooltipSpeed" => st.snapshot.tooltip_speed = value.parse().unwrap_or(3),
            "barSize" => st.snapshot.bar_size = value.parse().unwrap_or(1),
            "barMaxItems" => st.snapshot.bar_max_items = value.parse().unwrap_or(0),
            "uiScale" => st.snapshot.ui_scale = value.parse().unwrap_or(0),
            "cloudProvider" => st.snapshot.cloud_provider = value.parse().unwrap_or(0),
            "language" => st.snapshot.language = value.parse().unwrap_or(0),
            "appearance" => st.snapshot.appearance = value.parse().unwrap_or(0),
            "material" => st.snapshot.material = value.to_owned(),
            "accent" => st.snapshot.accent = value.to_owned(),
            "updatePriority" => st.snapshot.update_priority = value.to_owned(),
            "offset" => {
                if let Ok(v) = value.parse() {
                    st.snapshot.offset = v;
                }
            }
            "offsetX" => {
                if let Ok(v) = value.parse() {
                    st.snapshot.offset_x = v;
                }
            }
            "delay" => {
                if let Ok(v) = value.parse() {
                    st.snapshot.delay = v;
                }
            }
            "extension" => {
                if let Some(ext) = st.snapshot.extensions.iter_mut().find(|e| e.id == value) {
                    ext.enabled = enabled;
                }
            }
            "options" => {
                if let Ok((id, changes)) =
                    serde_json::from_str::<(String, HashMap<String, String>)>(value)
                    && let Some(ext) = st.snapshot.extensions.iter_mut().find(|e| e.id == id)
                {
                    for field in &mut ext.fields {
                        if let Some(next) = changes.get(&field.id) {
                            if field.kind == "secret" {
                                field.configured = !next.trim().is_empty();
                            } else {
                                field.value = Some(next.clone());
                            }
                        }
                    }
                }
            }
            "icon" => {
                if let Ok((id, raw)) = serde_json::from_str::<(String, String)>(value)
                    && let Some(ext) = st.snapshot.extensions.iter_mut().find(|e| e.id == id)
                {
                    if raw.is_empty() {
                        ext.custom_icon = None;
                        ext.icon = ext.default_icon.clone();
                    } else {
                        ext.custom_icon = Some(raw.clone());
                        ext.icon = Some(raw);
                    }
                }
            }
            "extAppFilter" => {
                if let Ok((id, mode, apps)) =
                    serde_json::from_str::<(String, String, Vec<String>)>(value)
                    && let Some(ext) = st.snapshot.extensions.iter_mut().find(|e| e.id == id)
                {
                    if mode == "all" || apps.is_empty() {
                        ext.app_filter = None;
                    } else {
                        ext.app_filter = Some(ExtensionAppFilterView { mode, apps });
                    }
                }
            }
            "separator" => {
                if enabled {
                    st.snapshot.extensions.push(ExtensionItem {
                        version: None,
                        online: false,
                        id: "sep.1".into(),
                        name: "分隔线".into(),
                        separator: true,
                        folder: false,
                        folder_items: Vec::new(),
                        parent_folder: None,
                        enabled: true,
                        builtin: false,
                        error: None,
                        icon: None,
                        custom_icon: None,
                        default_icon: None,
                        description: None,
                        fields: vec![],
                        app_filter: None,
                        has_settings_ui: false,
                    });
                } else {
                    st.snapshot.extensions.retain(|e| e.id != value);
                }
            }
            "folderCreate" => {
                let next_num = st.snapshot.extensions.iter().filter(|e| e.folder).count() + 1;
                let fid = format!("mioclip.folder.{next_num}");
                let parent = (!value.is_empty()).then(|| value.to_owned());
                st.snapshot.extensions.insert(
                    0,
                    ExtensionItem {
                        version: None,
                        online: false,
                        id: fid.clone(),
                        name: "新建文件夹".into(),
                        separator: false,
                        folder: true,
                        folder_items: Vec::new(),
                        parent_folder: parent.clone(),
                        enabled: true,
                        builtin: false,
                        error: None,
                        icon: Some("folder".into()),
                        custom_icon: None,
                        default_icon: Some("folder".into()),
                        description: None,
                        fields: vec![],
                        app_filter: None,
                        has_settings_ui: false,
                    },
                );
                if let Some(pid) = parent
                    && let Some(p) = st.snapshot.extensions.iter_mut().find(|e| e.id == pid)
                {
                    p.folder_items.insert(0, fid);
                }
            }
            "folderRename" => {
                if let Ok((id, new_name)) = serde_json::from_str::<(String, String)>(value)
                    && let Some(ext) = st.snapshot.extensions.iter_mut().find(|e| e.id == id)
                {
                    ext.name = new_name.trim().to_owned();
                }
            }
            "folderItems" => {
                if let Ok((fid, items)) = serde_json::from_str::<(String, Vec<String>)>(value) {
                    for ext in &mut st.snapshot.extensions {
                        if ext.id == fid {
                            ext.folder_items = items.clone();
                        } else if items.contains(&ext.id) {
                            ext.parent_folder = Some(fid.clone());
                        } else if ext.parent_folder.as_deref() == Some(fid.as_str()) {
                            ext.parent_folder = None;
                        }
                    }
                }
            }
            "folderDelete" => {
                let removed = st
                    .snapshot
                    .extensions
                    .iter()
                    .find(|e| e.id == value)
                    .cloned();
                st.snapshot.extensions.retain(|e| e.id != value);
                if let Some(rem) = removed {
                    let parent_id = rem.parent_folder.clone();
                    if let Some(pid) = parent_id.as_deref()
                        && let Some(p) = st.snapshot.extensions.iter_mut().find(|e| e.id == pid)
                        && let Some(pos) = p.folder_items.iter().position(|x| x == value)
                    {
                        p.folder_items.remove(pos);
                        for (ins, c) in (pos..).zip(rem.folder_items.iter()) {
                            p.folder_items.insert(ins, c.clone());
                        }
                    }
                    for ext in &mut st.snapshot.extensions {
                        if ext.parent_folder.as_deref() == Some(value) {
                            ext.parent_folder = parent_id.clone();
                        }
                    }
                }
            }
            "treeMove" => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(value)
                    && let Some(id) = v.get("id").and_then(|x| x.as_str())
                {
                    let pid = v
                        .get("parentId")
                        .and_then(|x| x.as_str())
                        .map(str::to_owned);
                    let idx = v.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                    for ext in &mut st.snapshot.extensions {
                        ext.folder_items.retain(|c| c != id);
                    }
                    if let Some(target_pid) = pid.as_deref()
                        && let Some(p) = st
                            .snapshot
                            .extensions
                            .iter_mut()
                            .find(|e| e.id == target_pid)
                    {
                        let pos = idx.min(p.folder_items.len());
                        p.folder_items.insert(pos, id.to_owned());
                    }
                    if let Some(ext) = st.snapshot.extensions.iter_mut().find(|e| e.id == id) {
                        ext.parent_folder = pid;
                    }
                }
            }
            "app" => {
                if enabled {
                    st.snapshot.apps.push(AppRuleItem {
                        pattern: value.to_owned(),
                        mode: "disabled".into(),
                    });
                } else {
                    st.snapshot.apps.retain(|a| a.pattern != value);
                }
            }
            "mode" => {
                if let Ok((name, mode)) = serde_json::from_str::<(String, String)>(value)
                    && let Some(app) = st.snapshot.apps.iter_mut().find(|a| a.pattern == name)
                {
                    app.mode = mode;
                }
            }
            "site" => {
                if enabled {
                    st.snapshot.sites.push(value.to_owned());
                } else {
                    st.snapshot.sites.retain(|s| s != value);
                }
            }
            "shortcut" => {
                st.snapshot.hotkey = value.to_owned();
                st.snapshot.shortcut_enabled = enabled && !value.is_empty();
            }
            _ => {}
        }
        String::new()
    }

    fn trigger(&self) -> bool {
        true
    }
    fn poll(&self) -> String {
        String::new()
    }
    fn dismiss(&self) {}
    fn needs_accessibility_permission(&self) -> bool {
        self.state.lock().unwrap().needs_ax_permission
    }
    fn open_accessibility_settings(&self) -> bool {
        let mut st = self.state.lock().unwrap();
        st.ax_settings_opened += 1;
        if st.grant_ax_on_open {
            st.needs_ax_permission = false;
        }
        true
    }
    fn run(&self, _rev: u32, _idx: u32) -> String {
        String::new()
    }
    fn wait_event(&self) -> LocalBoxFuture<'static, Result<String, String>> {
        Box::pin(async { Ok(String::new()) })
    }
    fn open_folder(&self) -> bool {
        true
    }
    fn running_apps(&self, all: bool) -> Vec<String> {
        let st = self.state.lock().unwrap();
        if all {
            st.running_all.clone()
        } else {
            st.running_visible.clone()
        }
    }
    fn take_launch_args(&self) -> Vec<String> {
        Vec::new()
    }
    fn trim_memory(&self) {}

    fn usage_stats(&self, range: &str) -> UsageReport {
        match range {
            "today" => UsageReport {
                range: "today".into(),
                days_span: 1,
                active_days: 1,
                stored_days: 12,
                popups: 18,
                runs: 9,
                triggers: UsageTriggers {
                    sel: 14,
                    hold: 3,
                    key: 1,
                },
                buckets: vec![UsageBucket {
                    label: "10:00".into(),
                    tooltip: "10:00-11:00".into(),
                    popups: 18,
                    runs: 9,
                }],
                extensions: HashMap::from([
                    ("cloud.translate".into(), 6),
                    ("builtin.copy".into(), 3),
                ]),
            },
            "30d" => UsageReport {
                range: "30d".into(),
                days_span: 30,
                active_days: 20,
                stored_days: 30,
                popups: 300,
                runs: 150,
                triggers: UsageTriggers {
                    sel: 240,
                    hold: 40,
                    key: 20,
                },
                buckets: vec![
                    UsageBucket {
                        label: "W1".into(),
                        tooltip: "Week 1".into(),
                        popups: 120,
                        runs: 60,
                    },
                    UsageBucket {
                        label: "W2".into(),
                        tooltip: "Week 2".into(),
                        popups: 180,
                        runs: 90,
                    },
                ],
                extensions: HashMap::from([
                    ("cloud.translate".into(), 110),
                    ("builtin.copy".into(), 40),
                ]),
            },
            _ => UsageReport {
                range: range.to_owned(),
                days_span: 7,
                active_days: 5,
                stored_days: 12,
                popups: 84,
                runs: 42,
                triggers: UsageTriggers {
                    sel: 60,
                    hold: 14,
                    key: 10,
                },
                buckets: vec![
                    UsageBucket {
                        label: "Mon".into(),
                        tooltip: "Monday".into(),
                        popups: 30,
                        runs: 15,
                    },
                    UsageBucket {
                        label: "Tue".into(),
                        tooltip: "Tuesday".into(),
                        popups: 54,
                        runs: 27,
                    },
                ],
                extensions: HashMap::from([
                    ("cloud.translate".into(), 30),
                    ("builtin.copy".into(), 12),
                ]),
            },
        }
    }

    fn pick_file_path(&self, _filters: String) -> LocalBoxFuture<'static, String> {
        Box::pin(async { "C:\\Tools\\app.exe".to_owned() })
    }

    fn prepare_install(
        &self,
        _kind: String,
        value: String,
    ) -> LocalBoxFuture<'static, Result<InstallPreview, String>> {
        self.state
            .lock()
            .unwrap()
            .installed_urls
            .push(value.clone());
        if value.contains("needs-upgrade") {
            return Box::pin(async {
                Err(
                    "需要 MioClip v0.9.0 或更高版本，请先更新主程序 / Requires MioClip v0.9.0 or later"
                        .into(),
                )
            });
        }
        Box::pin(async {
            Ok(InstallPreview {
                ticket: "ticket-1".into(),
                name: "DeepSeek".into(),
                id: "cloud.deepseek".into(),
                source: Some("https://example.com/DeepSeek.mioclipextz".into()),
                version: Some("1.0.0".into()),
                previous: None,
                existing: false,
                actions: 1,
            })
        })
    }

    fn finish_install(
        &self,
        _ticket: String,
        confirm: bool,
    ) -> LocalBoxFuture<'static, Result<(), String>> {
        if confirm {
            let mut st = self.state.lock().unwrap();
            st.snapshot.extensions.push(ExtensionItem {
                version: Some("1.0.0".into()),
                online: true,
                id: "cloud.deepseek".into(),
                name: "DeepSeek".into(),
                separator: false,
                folder: false,
                folder_items: Vec::new(),
                parent_folder: None,
                enabled: true,
                builtin: false,
                error: None,
                icon: Some("sparkles".into()),
                custom_icon: None,
                default_icon: Some("sparkles".into()),
                description: Some("AI assistant".into()),
                fields: vec![],
                app_filter: None,
                has_settings_ui: false,
            });
        }
        Box::pin(async { Ok(()) })
    }

    fn prepare_update_all(&self) -> LocalBoxFuture<'static, Result<BatchUpdatePreview, String>> {
        let preview = self.state.lock().unwrap().batch_preview_override.clone();
        Box::pin(async move {
            Ok(preview.unwrap_or_else(|| BatchUpdatePreview {
                ticket: "batch-1".into(),
                checked: 1,
                up_to_date: 0,
                updates: vec![BatchUpdateItem {
                    id: "cloud.translate".into(),
                    name: "Translate".into(),
                    previous: Some("1.2.0".into()),
                    version: Some("1.3.0".into()),
                    source: "https://example.com/Translate.mioclipextz".into(),
                }],
                failed: vec![],
            }))
        })
    }

    fn finish_update_all(
        &self,
        _ticket: String,
        confirm: bool,
        selected_ids: Vec<String>,
    ) -> LocalBoxFuture<'static, Result<BatchUpdateResult, String>> {
        let updated = if confirm {
            let mut st = self.state.lock().unwrap();
            st.batch_confirmed += 1;
            let n = selected_ids.len();
            st.batch_selected_ids.push(selected_ids);
            n
        } else {
            0
        };
        Box::pin(async move {
            Ok(BatchUpdateResult {
                updated,
                failed: vec![],
            })
        })
    }

    fn uninstall_extension(&self, id: String) -> LocalBoxFuture<'static, Result<(), String>> {
        let mut st = self.state.lock().unwrap();
        st.uninstalled.push(id.clone());
        st.snapshot.extensions.retain(|e| e.id != id);
        Box::pin(async { Ok(()) })
    }

    fn fetch_store_catalog(
        &self,
        force: bool,
    ) -> LocalBoxFuture<'static, Result<StoreCatalog, String>> {
        let mut st = self.state.lock().unwrap();
        st.store_fetch_calls.push(force);
        let return_stale = !force && st.store_return_stale_once;
        if return_stale {
            st.store_return_stale_once = false;
        }
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(1_700_000_000);
        let mut items = st.store_catalog.clone();
        let mut sources = vec![mioclip_app::backend::StoreSourceStatus {
            id: mioclip_app::backend::store::OFFICIAL_SOURCE_ID.into(),
            name: mioclip_app::backend::store::OFFICIAL_SOURCE_NAME.into(),
            url: mioclip_app::backend::store::OFFICIAL_STORE_INDEX_URL.into(),
            enabled: true,
            builtin: true,
            item_count: items.len(),
            from_cache: return_stale,
            stale: return_stale,
            fetched_at_unix: if return_stale { 1 } else { now_unix },
            error: None,
        }];
        for src in &st.snapshot.store_sources {
            let count = items.iter().filter(|i| i.source_id == src.id).count();
            sources.push(mioclip_app::backend::StoreSourceStatus {
                id: src.id.clone(),
                name: src.name.clone(),
                url: src.url.clone(),
                enabled: src.enabled,
                builtin: false,
                item_count: if src.enabled { count } else { 0 },
                from_cache: false,
                stale: false,
                fetched_at_unix: now_unix,
                error: None,
            });
            if !src.enabled {
                items.retain(|i| i.source_id != src.id);
            }
        }
        Box::pin(async move {
            Ok(StoreCatalog {
                extensions: items,
                sources,
                from_cache: return_stale,
                stale: return_stale,
                fetched_at_unix: if return_stale { 1 } else { now_unix },
            })
        })
    }

    fn save_store_source(
        &self,
        id: Option<String>,
        name: String,
        url: String,
        enabled: Option<bool>,
    ) -> Result<String, String> {
        let norm_url = mioclip_app::backend::store::validate_store_url(&url)?;
        let mut st = self.state.lock().unwrap();
        let saved_id = if let Some(eid) = id.filter(|s| !s.is_empty()) {
            let target = st
                .snapshot
                .store_sources
                .iter_mut()
                .find(|s| s.id == eid)
                .ok_or_else(|| "not found".to_owned())?;
            target.name = name.clone();
            target.url = norm_url;
            if let Some(en) = enabled {
                target.enabled = en;
            }
            for item in &mut st.store_catalog {
                if item.source_id == eid {
                    item.source_name = name.clone();
                }
            }
            eid
        } else {
            let new_id = format!("custom-{}", st.snapshot.store_sources.len() + 1);
            st.snapshot
                .store_sources
                .push(mioclip_runtime::settings::StoreSourceConfig {
                    id: new_id.clone(),
                    name: name.clone(),
                    url: norm_url,
                    enabled: enabled.unwrap_or(true),
                });
            st.store_catalog.push(StoreExtensionItem {
                id: format!("com.team.{new_id}"),
                folder_name: "TeamHelper".into(),
                name: "Team Helper".into(),
                name_zh: "团队助手".into(),
                name_en: "Team Helper".into(),
                description: "Custom third-party extension".into(),
                description_zh: "自定义第三方扩展".into(),
                category: "developer".into(),
                icon: "sparkles".into(),
                version: Some("1.0.0".into()),
                min_app_version: None,
                author: None,
                author_url: None,
                featured: false,
                featured_order: None,
                r#type: "js".into(),
                has_options: false,
                download_url: "https://team.example.com/TeamHelper.mioclipextz".into(),
                source_id: new_id.clone(),
                source_name: name,
            });
            new_id
        };
        Ok(saved_id)
    }

    fn toggle_store_source(&self, id: String, enabled: bool) -> Result<(), String> {
        let mut st = self.state.lock().unwrap();
        let target = st
            .snapshot
            .store_sources
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| "not found".to_owned())?;
        target.enabled = enabled;
        Ok(())
    }

    fn delete_store_source(&self, id: String) -> Result<(), String> {
        let mut st = self.state.lock().unwrap();
        st.snapshot.store_sources.retain(|s| s.id != id);
        st.store_catalog.retain(|i| i.source_id != id);
        Ok(())
    }

    fn probe_store_source(
        &self,
        url: String,
    ) -> LocalBoxFuture<'static, Result<StoreSourceProbeResult, String>> {
        let res =
            mioclip_app::backend::store::validate_store_url(&url).map(|_| StoreSourceProbeResult {
                item_count: 3,
                suggested_name: Some("自动识别源".into()),
            });
        Box::pin(async move { res })
    }

    fn install_store_extension(
        &self,
        download_url: String,
        expected_id: String,
    ) -> LocalBoxFuture<'static, Result<StoreInstallResult, String>> {
        let mut st = self.state.lock().unwrap();
        st.store_installed
            .push((download_url.clone(), expected_id.clone()));
        let item = st
            .store_catalog
            .iter()
            .find(|e| e.id == expected_id)
            .cloned();
        let (name, version) = match item {
            Some(ref it) => (
                if it.name_zh.is_empty() {
                    it.name.clone()
                } else {
                    it.name_zh.clone()
                },
                it.version.clone(),
            ),
            None => (expected_id.clone(), None),
        };
        let updated = if let Some(ext) = st
            .snapshot
            .extensions
            .iter_mut()
            .find(|e| e.id == expected_id)
        {
            ext.version = version.clone();
            ext.online = true;
            true
        } else {
            st.snapshot.extensions.push(ExtensionItem {
                version: version.clone(),
                online: true,
                id: expected_id.clone(),
                name: name.clone(),
                separator: false,
                folder: false,
                folder_items: Vec::new(),
                parent_folder: None,
                enabled: true,
                builtin: false,
                error: None,
                icon: item.as_ref().map(|i| i.icon.clone()),
                custom_icon: None,
                default_icon: item.as_ref().map(|i| i.icon.clone()),
                description: item.as_ref().map(|i| i.description_zh.clone()),
                fields: Vec::new(),
                app_filter: None,
                has_settings_ui: false,
            });
            false
        };
        Box::pin(async move {
            Ok(StoreInstallResult {
                id: expected_id,
                name,
                version,
                updated,
            })
        })
    }

    fn probe_subscription(
        &self,
        _kind: String,
        url: String,
    ) -> LocalBoxFuture<'static, Result<SubProbePreview, String>> {
        Box::pin(async move {
            Ok(SubProbePreview {
                ticket: "sub-ticket-1".into(),
                existing: false,
                previous_version: None,
                subscription: RuleSubscriptionView {
                    id: "community".into(),
                    name: "Community Pack".into(),
                    description: "Community rules".into(),
                    author: None,
                    homepage: None,
                    version: "1.0.0".into(),
                    url: Some(url),
                    is_local: false,
                    enabled: true,
                    last_synced_ms: None,
                    last_error: None,
                    last_error_code: None,
                    active_count: 1,
                    total_count: 1,
                    incompatible_count: 0,
                    rules: vec![RuleItemView {
                        id: "comm-1".into(),
                        name: "Notion Web Exclude".into(),
                        description: "".into(),
                        kind: "website".into(),
                        mode: None,
                        enabled: true,
                        status: "active".into(),
                        compat_reason: None,
                        required_version: None,
                        summary: "*.notion.so".into(),
                    }],
                },
            })
        })
    }

    fn confirm_subscription(
        &self,
        _ticket: String,
        _selected_json: String,
        confirm: bool,
    ) -> String {
        if confirm {
            let mut st = self.state.lock().unwrap();
            st.snapshot.subscriptions.push(RuleSubscriptionView {
                id: "community".into(),
                name: "Community Pack".into(),
                description: "Community rules".into(),
                author: None,
                homepage: None,
                version: "1.0.0".into(),
                url: Some("https://example.com/comm.miocliprules".into()),
                is_local: false,
                enabled: true,
                last_synced_ms: None,
                last_error: None,
                last_error_code: None,
                active_count: 1,
                total_count: 1,
                incompatible_count: 0,
                rules: vec![],
            });
        }
        String::new()
    }

    fn sync_subscriptions(
        &self,
        _id: String,
        _force: bool,
    ) -> LocalBoxFuture<'static, Result<SyncResult, String>> {
        Box::pin(async { Ok(SyncResult { changed: true }) })
    }

    fn mutate_subscription(
        &self,
        action: String,
        id: String,
        value: String,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<(), String>> {
        let mut st = self.state.lock().unwrap();
        st.sub_mutations
            .push((action.clone(), id.clone(), value.clone(), enabled));
        match action.as_str() {
            "toggle" => {
                if let Some(sub) = st.snapshot.subscriptions.iter_mut().find(|s| s.id == id) {
                    sub.enabled = enabled;
                }
            }
            "toggleRule" => {
                if let Some(sub) = st.snapshot.subscriptions.iter_mut().find(|s| s.id == id)
                    && let Some(r) = sub.rules.iter_mut().find(|r| r.id == value)
                {
                    r.enabled = enabled;
                }
            }
            "remove" => {
                st.snapshot.subscriptions.retain(|s| s.id != id);
            }
            _ => {}
        }
        Box::pin(async { Ok(()) })
    }

    fn open_extension_settings_ui(
        &self,
        _ext_id: &str,
        session_id: u64,
    ) -> async_channel::Receiver<mioclip_app::backend::CardStreamEvent> {
        let (tx, rx) = async_channel::bounded(4);
        let doc_opt = self.state.lock().unwrap().settings_ui_doc.clone();
        if let Some(doc) = doc_opt {
            let _ = tx.try_send(mioclip_app::backend::CardStreamEvent::Envelope(Box::new(
                mioclip_exec::ui::UiEnvelope {
                    window_id: mioclip_exec::ui::WindowId(session_id),
                    view_id: mioclip_exec::ui::ViewId(1),
                    generation: 1,
                    execution_id: mioclip_exec::ui::ExecutionId(1),
                    sequence: 1,
                    update: mioclip_exec::ui::UiUpdate::Replace { doc: Box::new(doc) },
                    single_entry_ignore_missing: false,
                },
            )));
        }
        let _ = tx.try_send(mioclip_app::backend::CardStreamEvent::Done);
        rx
    }

    fn dispatch_extension_settings_event(
        &self,
        _ext_id: &str,
        session_id: u64,
        view_id: mioclip_exec::ui::ViewId,
        generation: u64,
        event: mioclip_exec::ui::CardEventPayload,
    ) -> async_channel::Receiver<mioclip_app::backend::CardStreamEvent> {
        self.state
            .lock()
            .unwrap()
            .settings_ui_events
            .push(event.action.unwrap_or_default());
        let (tx, rx) = async_channel::bounded(4);
        let _ = tx.try_send(mioclip_app::backend::CardStreamEvent::Envelope(Box::new(
            mioclip_exec::ui::UiEnvelope {
                window_id: mioclip_exec::ui::WindowId(session_id),
                view_id,
                generation,
                execution_id: mioclip_exec::ui::ExecutionId(2),
                sequence: 1,
                update: mioclip_exec::ui::UiUpdate::single_op(mioclip_exec::ui::UiOp::Toast {
                    message: "自定义设置已保存".into(),
                    tone: Some("success".into()),
                    duration_ms: Some(1500),
                }),
                single_entry_ignore_missing: false,
            },
        )));
        let _ = tx.try_send(mioclip_app::backend::CardStreamEvent::Done);
        rx
    }

    fn pick_save_backup_path(&self, default_name: String) -> LocalBoxFuture<'static, String> {
        Box::pin(async move { format!("C:\\Backups\\{default_name}") })
    }

    fn export_local_backup(
        &self,
        path: String,
        include_secrets: bool,
    ) -> LocalBoxFuture<'static, Result<BackupSummary, String>> {
        self.state
            .lock()
            .unwrap()
            .cloud_ops
            .push(format!("export:{include_secrets}"));
        Box::pin(async move {
            Ok(BackupSummary {
                bytes: 2048,
                created_at: "2026-12-19T10:00:00Z".into(),
                includes_secrets: include_secrets,
                extension_count: 3,
                rule_count: 2,
                subscription_count: 1,
                saved_path: Some(path),
            })
        })
    }

    fn load_cloud_sync_config(&self) -> CloudSyncPublicConfig {
        self.state
            .lock()
            .unwrap()
            .cloud_config
            .clone()
            .unwrap_or_else(|| CloudSyncPublicConfig {
                active_provider: "webdav".into(),
                webdav: WebDavPublicConfig {
                    remote_dir: "/MioClip".into(),
                    include_secrets: true,
                    ..Default::default()
                },
                s3: S3PublicConfig {
                    region: "auto".into(),
                    prefix: "mioclip".into(),
                    path_style: true,
                    include_secrets: true,
                    ..Default::default()
                },
            })
    }

    fn save_cloud_sync_config(
        &self,
        input: SaveCloudSyncInput,
    ) -> LocalBoxFuture<'static, Result<CloudSyncPublicConfig, String>> {
        let mut st = self.state.lock().unwrap();
        let prev = st.cloud_config.clone().unwrap_or_default();
        let next = CloudSyncPublicConfig {
            active_provider: input.active_provider.clone(),
            webdav: WebDavPublicConfig {
                server_url: input.webdav_server_url,
                remote_dir: if input.webdav_remote_dir.trim().is_empty() {
                    "/MioClip".into()
                } else {
                    input.webdav_remote_dir
                },
                username: input.webdav_username,
                has_password: prev.webdav.has_password || !input.webdav_password.is_empty(),
                include_secrets: input.webdav_include_secrets,
                last_synced_at_ms: prev.webdav.last_synced_at_ms,
                last_remote_bytes: prev.webdav.last_remote_bytes,
            },
            s3: S3PublicConfig {
                endpoint: input.s3_endpoint,
                region: if input.s3_region.trim().is_empty() {
                    "auto".into()
                } else {
                    input.s3_region
                },
                bucket: input.s3_bucket,
                prefix: input.s3_prefix,
                access_key_id: input.s3_access_key_id,
                has_secret_key: prev.s3.has_secret_key || !input.s3_secret_access_key.is_empty(),
                path_style: input.s3_path_style,
                include_secrets: input.s3_include_secrets,
                last_synced_at_ms: prev.s3.last_synced_at_ms,
                last_remote_bytes: prev.s3.last_remote_bytes,
            },
        };
        st.cloud_ops.push(format!("save:{}", input.active_provider));
        st.cloud_config = Some(next.clone());
        Box::pin(async move { Ok(next) })
    }

    fn test_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<CloudTestReport, String>> {
        self.state
            .lock()
            .unwrap()
            .cloud_ops
            .push(format!("test:{provider}"));
        Box::pin(async move {
            Ok(CloudTestReport {
                ok: true,
                provider,
                remote_exists: true,
                remote_bytes: Some(4096),
                target_url: "https://example.com/mioclip-sync.zip".into(),
                message: "连接成功，已检测到云端备份".into(),
            })
        })
    }

    fn upload_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<CloudUploadReport, String>> {
        self.state
            .lock()
            .unwrap()
            .cloud_ops
            .push(format!("upload:{provider}"));
        Box::pin(async move {
            Ok(CloudUploadReport {
                provider,
                remote_url: "https://example.com/mioclip-sync.zip".into(),
                summary: BackupSummary {
                    bytes: 4096,
                    created_at: "2026-12-19T10:00:00Z".into(),
                    includes_secrets: true,
                    extension_count: 3,
                    rule_count: 2,
                    subscription_count: 1,
                    saved_path: None,
                },
                synced_at_ms: 1_797_667_200_000,
            })
        })
    }

    fn inspect_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<BackupPreview, String>> {
        self.state
            .lock()
            .unwrap()
            .cloud_ops
            .push(format!("inspect:{provider}"));
        Box::pin(async move {
            Ok(BackupPreview {
                source: provider,
                app_version: "0.1.5".into(),
                created_at: "2026-12-19T10:00:00Z".into(),
                device_name: "DESKTOP-TEST".into(),
                includes_secrets: true,
                extension_count: 3,
                rule_count: 2,
                subscription_count: 1,
                bytes: 4096,
            })
        })
    }

    fn restore_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<BackupRestoreReport, String>> {
        self.state
            .lock()
            .unwrap()
            .cloud_ops
            .push(format!("restore:{provider}"));
        Box::pin(async {
            Ok(BackupRestoreReport {
                extension_count: 3,
                rule_count: 2,
                subscription_count: 1,
                includes_secrets: true,
            })
        })
    }

    fn clear_cloud_sync(&self, provider: String) -> LocalBoxFuture<'static, Result<(), String>> {
        self.state
            .lock()
            .unwrap()
            .cloud_ops
            .push(format!("clear:{provider}"));
        Box::pin(async { Ok(()) })
    }

    fn open_data_dir(&self) -> Result<(), String> {
        self.state
            .lock()
            .unwrap()
            .cloud_ops
            .push("open_data_dir".to_owned());
        Ok(())
    }

    fn extension_data_bytes(&self, id: &str) -> u64 {
        self.state
            .lock()
            .unwrap()
            .ext_data_bytes
            .get(id)
            .copied()
            .unwrap_or(0)
    }

    fn clear_extension_data(&self, id: &str) -> Result<u64, String> {
        let mut st = self.state.lock().unwrap();
        let freed = st.ext_data_bytes.remove(id).unwrap_or(0);
        st.cloud_ops.push(format!("clear_extension_data:{id}"));
        Ok(freed)
    }

    fn extension_source(&self, id: &str) -> Result<ExtensionSourceView, String> {
        self.state
            .lock()
            .unwrap()
            .source_views
            .get(id)
            .cloned()
            .ok_or_else(|| "找不到该扩展".to_owned())
    }

    fn open_extension_folder(&self, id: &str) -> Result<(), String> {
        self.state
            .lock()
            .unwrap()
            .opened_extension_folders
            .push(id.to_owned());
        Ok(())
    }

    fn copy_text(&self, text: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .copied_texts
            .push(text.to_owned());
        true
    }

    fn diagnostic_log_path(&self) -> String {
        self.state
            .lock()
            .unwrap()
            .diag_log_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn read_diagnostic_log(
        &self,
        max_bytes: usize,
        min_level: Option<&str>,
        scope: Option<&str>,
        query: Option<&str>,
    ) -> Result<mioclip_core::diag_log::DiagnosticLogPage, String> {
        let Some(path) = self.state.lock().unwrap().diag_log_path.clone() else {
            return Ok(mioclip_core::diag_log::DiagnosticLogPage {
                path: String::new(),
                total_bytes: 0,
                loaded_bytes: 0,
                start_offset: 0,
                has_more: false,
                truncated_by_line_cap: false,
                lines: Vec::new(),
            });
        };
        mioclip_core::diag_log::read_log_tail(&path, max_bytes, min_level, scope, query).inspect(
            |_| {
                self.state.lock().unwrap().diag_read_count += 1;
            },
        )
    }

    fn clear_diagnostic_log(&self) -> Result<(), String> {
        if let Some(path) = self.state.lock().unwrap().diag_log_path.clone() {
            mioclip_core::diag_log::clear_log_file(&path);
        }
        Ok(())
    }
}

struct MockUpdateDriver {
    available: Mutex<Option<AppUpdateInfo>>,
    installed: AtomicBool,
}

impl MockUpdateDriver {
    fn with_update(ver: &str) -> Arc<Self> {
        Arc::new(Self {
            available: Mutex::new(Some(AppUpdateInfo {
                version: ver.to_owned(),
                can_install: true,
                url: "https://example.com/update.zip".to_owned(),
                notes: Some("Release highlights".to_owned()),
                sha256: Some("abc".into()),
                size: Some(1000),
            })),
            installed: AtomicBool::new(false),
        })
    }
}

impl UpdateDriver for MockUpdateDriver {
    fn shell_info(&self) -> ShellInfo {
        ShellInfo {
            version: Some("0.1.3".into()),
            nsh_version: "0.11.0".into(),
            packages: true,
        }
    }

    fn check_for_update<'a>(
        &'a self,
        _url: String,
        _locale: String,
    ) -> UpdateFuture<'a, Result<Option<AppUpdateInfo>, String>> {
        let out = self.available.lock().unwrap().clone();
        Box::pin(async move { Ok(out) })
    }

    fn download_update<'a>(
        &'a self,
        _update: AppUpdateInfo,
        on_progress: Rc<dyn Fn(UpdateProgress)>,
        _aborted: Arc<AtomicBool>,
    ) -> UpdateFuture<'a, Result<(), String>> {
        on_progress(UpdateProgress {
            received: 500,
            total: Some(1000),
        });
        on_progress(UpdateProgress {
            received: 1000,
            total: Some(1000),
        });
        Box::pin(async { Ok(()) })
    }

    fn install_and_restart<'a>(&'a self) -> UpdateFuture<'a, Result<(), String>> {
        self.installed.store(true, Ordering::Release);
        Box::pin(async { Ok(()) })
    }
}

fn start_app_with(
    state: Arc<Mutex<MockState>>,
    driver: Arc<dyn UpdateDriver>,
    initial_tab: usize,
) -> Headless {
    let id = register_test_fixture(move || {
        build_app_with_backend(MockBackend::new(state), driver, initial_tab)
    });
    Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id }
    })))
    .expect("start headless app")
}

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

#[test]
fn show_image_e2e_local_file_data_uri_svg_4096_limit_and_async_copy() -> Result<(), String> {
    use base64::Engine as _;
    use mioclip_app::ui::action_bar::{
        ActionBarState, BarPlace, ResultBubbleState, ResultCopyPayload, SelectionBarController,
        selection_bar_overlay,
    };
    use nsh_core::prelude::*;

    fn run_js_image(script: String) -> mioclip_exec::Effect {
        let opts = std::collections::HashMap::new();
        let inv = mioclip_exec::Invocation {
            full_text: "img",
            matched: "img",
            html: None,
            markdown: None,
            options: &opts,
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
        let action = mioclip_ext::CompiledAction {
            title: "Show Image".into(),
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
        mioclip_exec::run(&action, &inv).expect("run showImage JS action")
    }

    let dir = std::env::temp_dir().join(format!("mioclip_show_img_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    // 1. Real 2048x1536 JPEG
    let jpg_path = dir.join("large.jpg");
    let jpg_img = image::RgbImage::from_fn(2048, 1536, |x, y| {
        image::Rgb([((x * 3) & 0xFF) as u8, ((y * 5) & 0xFF) as u8, 120])
    });
    jpg_img
        .save_with_format(&jpg_path, image::ImageFormat::Jpeg)
        .expect("save 2048x1536 jpeg");
    let jpg_bytes = std::fs::read(&jpg_path).expect("read jpeg bytes");

    // 2. Real 120x90 PNG for base64 data URI
    let png_path = dir.join("sample.png");
    let png_img = image::RgbaImage::from_fn(120, 90, |x, y| {
        image::Rgba([(x & 0xFF) as u8, (y & 0xFF) as u8, 200, 255])
    });
    png_img
        .save_with_format(&png_path, image::ImageFormat::Png)
        .expect("save png");
    let png_bytes = std::fs::read(&png_path).expect("read png bytes");
    let png_uri = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png_bytes)
    );

    // 3. Valid 16x16 GIF89a
    let gif_path = dir.join("anim.gif");
    let gif_bytes: Vec<u8> = vec![
        b'G', b'I', b'F', b'8', b'9', b'a', 16, 0, 16, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255, 0x2C,
        0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3B,
    ];
    std::fs::write(&gif_path, &gif_bytes).expect("write gif");

    // 4. Oversized 4097x16 PNG header (both local file & data URI)
    let oversized_path = dir.join("oversized.png");
    let mut oversized_hdr = Vec::with_capacity(24);
    oversized_hdr.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    oversized_hdr.extend_from_slice(&13u32.to_be_bytes());
    oversized_hdr.extend_from_slice(b"IHDR");
    oversized_hdr.extend_from_slice(&4097u32.to_be_bytes());
    oversized_hdr.extend_from_slice(&16u32.to_be_bytes());
    std::fs::write(&oversized_path, &oversized_hdr).expect("write oversized png");
    let oversized_uri = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&oversized_hdr)
    );

    // 5. Inline SVG
    let svg_markup = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><rect width="20" height="20" fill="#000"/></svg>"##;

    // Verify QuickJS -> media.rs returns the optimal variant without base64 for local rasters
    let jpg_eff = run_js_image(format!(
        "mioclip.showImage({}, {{ caption: 'JPG-FILE', width: 320, height: 240 }});",
        serde_json::to_string(&jpg_path.to_string_lossy()).unwrap()
    ));
    let jpg_resolved_path = match jpg_eff {
        mioclip_exec::Effect::ShowImage {
            svg: None,
            data_uri: None,
            file_path: Some(p),
            caption,
            width: 320,
            height: 240,
            ..
        } => {
            assert_eq!(caption, "JPG-FILE");
            p
        }
        other => panic!("expected local JPG FilePath effect, got {other:?}"),
    };
    let jpg_loc = nsh_core::image::loader::resolve(&jpg_resolved_path, None)
        .expect("nsh loader should resolve local JPG path");
    let jpg_loaded = nsh_core::image::loader::read_now(&jpg_loc, &Default::default())
        .expect("nsh loader should read local JPG bytes");
    assert_eq!(jpg_loaded.bytes(), jpg_bytes.as_slice());

    let gif_eff = run_js_image(format!(
        "mioclip.showImage({}, {{ caption: 'GIF-FILE', width: 160, height: 160 }});",
        serde_json::to_string(&gif_path.to_string_lossy()).unwrap()
    ));
    let gif_resolved_path = match gif_eff {
        mioclip_exec::Effect::ShowImage {
            svg: None,
            data_uri: None,
            file_path: Some(p),
            caption,
            ..
        } => {
            assert_eq!(caption, "GIF-FILE");
            p
        }
        other => panic!("expected local GIF FilePath effect, got {other:?}"),
    };
    let gif_loc = nsh_core::image::loader::resolve(&gif_resolved_path, None)
        .expect("nsh loader should resolve local GIF path");
    let gif_loaded = nsh_core::image::loader::read_now(&gif_loc, &Default::default())
        .expect("nsh loader should read local GIF bytes");
    assert_eq!(gif_loaded.bytes(), gif_bytes.as_slice());

    let uri_eff = run_js_image(format!(
        "mioclip.showImage({}, {{ caption: 'PNG-URI', width: 200, height: 150 }});",
        serde_json::to_string(&png_uri).unwrap()
    ));
    let uri_resolved = match uri_eff {
        mioclip_exec::Effect::ShowImage {
            svg: None,
            data_uri: Some(u),
            file_path: None,
            caption,
            ..
        } => {
            assert_eq!(caption, "PNG-URI");
            u
        }
        other => panic!("expected PNG DataUri effect, got {other:?}"),
    };

    let svg_eff = run_js_image(format!(
        "mioclip.showImage({}, {{ caption: 'SVG-INLINE', width: 220, height: 220 }});",
        serde_json::to_string(svg_markup).unwrap()
    ));
    let svg_resolved = match svg_eff {
        mioclip_exec::Effect::ShowImage {
            svg: Some(s),
            data_uri: None,
            file_path: None,
            caption,
            ..
        } => {
            assert_eq!(caption, "SVG-INLINE");
            s
        }
        other => panic!("expected inline SVG effect, got {other:?}"),
    };

    // Oversized 4097x16 must be rejected for BOTH local file and data URI
    let over_file_eff = run_js_image(format!(
        "if (mioclip.showImage({})) throw new Error('expected false for oversized file');",
        serde_json::to_string(&oversized_path.to_string_lossy()).unwrap()
    ));
    assert!(!matches!(
        over_file_eff,
        mioclip_exec::Effect::ShowImage { .. }
    ));
    let over_uri_eff = run_js_image(format!(
        "if (mioclip.showImage({})) throw new Error('expected false for oversized uri');",
        serde_json::to_string(&oversized_uri).unwrap()
    ));
    assert!(!matches!(
        over_uri_eff,
        mioclip_exec::Effect::ShowImage { .. }
    ));

    // Mount selection_bar_overlay in Headless and verify rendering + copy payload for all 4 cases
    let captured_copies: Arc<std::sync::Mutex<Vec<ResultCopyPayload>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    let copies_ui = Arc::clone(&captured_copies);
    let states = vec![
        ResultBubbleState {
            x: 200.0,
            y: 120.0,
            rev: 1,
            place: BarPlace::Below,
            text: "JPG-FILE".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: false,
            image_svg: None,
            image_data_uri: None,
            image_file_path: Some(jpg_resolved_path.clone()),
            image_size: Some((320.0, 240.0)),
            bubble_id: 0,
            window: Default::default(),
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        },
        ResultBubbleState {
            x: 200.0,
            y: 120.0,
            rev: 2,
            place: BarPlace::Below,
            text: "GIF-FILE".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: false,
            image_svg: None,
            image_data_uri: None,
            image_file_path: Some(gif_resolved_path.clone()),
            image_size: Some((160.0, 160.0)),
            bubble_id: 0,
            window: Default::default(),
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        },
        ResultBubbleState {
            x: 200.0,
            y: 120.0,
            rev: 3,
            place: BarPlace::Below,
            text: "PNG-URI".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: false,
            image_svg: None,
            image_data_uri: Some(uri_resolved.clone()),
            image_file_path: None,
            image_size: Some((200.0, 150.0)),
            bubble_id: 0,
            window: Default::default(),
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        },
        ResultBubbleState {
            x: 200.0,
            y: 120.0,
            rev: 4,
            place: BarPlace::Below,
            text: "SVG-INLINE".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: false,
            image_svg: Some(svg_resolved.clone()),
            image_data_uri: None,
            image_file_path: None,
            image_size: Some((220.0, 220.0)),
            bubble_id: 0,
            window: Default::default(),
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        },
    ];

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
        let ctrl = SelectionBarController::new();
        let copies_cb = Arc::clone(&copies_ui);
        let st_list = states.clone();

        let mk_btn = |id: &'static str, idx: usize| {
            let st = st_list[idx].clone();
            nsh_base::button()
                .test_id(id)
                .on_press(move || result.set(Some(st.clone())))
                .child(text(id))
        };

        view()
            .w(px(720.0))
            .h(px(640.0))
            .gap(px(6.0))
            .child(
                view()
                    .flex_row()
                    .gap(px(6.0))
                    .child(mk_btn("show-jpg", 0))
                    .child(mk_btn("show-gif", 1))
                    .child(mk_btn("show-uri", 2))
                    .child(mk_btn("show-svg", 3)),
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
                || {},
                move |payload| {
                    copies_cb.lock().unwrap().push(payload);
                    result.set(None);
                },
                |_| {},
                |_| {},
                move || result.set(None),
            ))
            .into_element()
    });

    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: fixture_id }
    })))
    .expect("start showImage headless fixture");

    for (btn_id, caption_pat) in [
        ("id:show-jpg", "text:JPG-FILE"),
        ("id:show-gif", "text:GIF-FILE"),
        ("id:show-uri", "text:PNG-URI"),
        ("id:show-svg", "text:SVG-INLINE"),
    ] {
        app.wait_for(btn_id)?;
        app.press(btn_id)?;
        app.wait_for("id:result-bubble")?;
        app.wait_for(caption_pat)?;
        app.press("id:result-copy-btn")?;
        app.wait_for_gone("id:result-bubble", Duration::from_secs(1))?;
    }

    let got = captured_copies.lock().unwrap().clone();
    assert_eq!(got.len(), 4);
    assert_eq!(
        got[0],
        ResultCopyPayload::Image {
            svg: None,
            data_uri: None,
            file_path: Some(jpg_resolved_path),
            size: Some((320.0, 240.0)),
        }
    );
    assert_eq!(
        got[1],
        ResultCopyPayload::Image {
            svg: None,
            data_uri: None,
            file_path: Some(gif_resolved_path),
            size: Some((160.0, 160.0)),
        }
    );
    assert_eq!(
        got[2],
        ResultCopyPayload::Image {
            svg: None,
            data_uri: Some(uri_resolved),
            file_path: None,
            size: Some((200.0, 150.0)),
        }
    );
    assert_eq!(
        got[3],
        ResultCopyPayload::Image {
            svg: Some(svg_resolved),
            data_uri: None,
            file_path: None,
            size: Some((220.0, 220.0)),
        }
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn online_icon_picker_selected_choice_hover_keeps_primary_background() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    state.lock().unwrap().snapshot.appearance = 2;
    let mut app = start_app_with(state, MockUpdateDriver::with_update("0.2.0"), 1);

    app.wait_for("id:extensions-enabled")?;
    app.press("id:icon-btn-cloud.translate")?;
    app.wait_for("自定义图标")?;
    app.press("在线图标")?;
    app.wait_for("Lucide")?;

    let all_id = app
        .screen()
        .press_target("全部")?
        .expect("All press target");
    let lucide_id = app
        .screen()
        .press_target("Lucide")?
        .expect("Lucide press target");
    let tabler_id = app
        .screen()
        .press_target("Tabler")?
        .expect("Tabler press target");
    let all_sel = format!("view:{all_id}");
    let lucide_sel = format!("view:{lucide_id}");
    let tabler_sel = format!("view:{tabler_id}");

    let to_rgb = |raw: u32| -> (f32, f32, f32, f32) {
        let c = nsh_core::Rgba::from(nsh_core::Color(raw));
        (c.r, c.g, c.b, c.a)
    };
    let get_rgba =
        |app: &nsh_testing::Headless, sel: &str| -> Result<(f32, f32, f32, f32), String> {
            let st = app
                .screen()
                .view_style(sel)?
                .unwrap_or_else(|| panic!("missing view_style for {sel}"));
            let raw = st
                .background_color
                .unwrap_or_else(|| panic!("missing bg for {sel}: {st:?}"));
            Ok(to_rgb(raw))
        };

    // 1. Hover unselected Lucide -> light muted gray (#E8E8ED).
    app.hover(&lucide_sel)?;
    app.settle();
    let (r, g, b, a) = get_rgba(&app, &lucide_sel)?;
    println!("1_LUCIDE_UNSELECTED_HOVER=({r:.3}, {g:.3}, {b:.3}, {a:.3})");
    assert!(
        r > 0.85 && g > 0.85 && b > 0.85,
        "expected unselected hovered Lucide to be light muted gray, got ({r:.3}, {g:.3}, {b:.3}, {a:.3})"
    );

    // 2. Click Lucide while hovered -> MUST turn blue primary (#007AFFE6).
    app.press(&lucide_sel)?;
    app.settle();
    let (r, g, b, a) = get_rgba(&app, &lucide_sel)?;
    println!("2_LUCIDE_AFTER_PRESS=({r:.3}, {g:.3}, {b:.3}, {a:.3})");
    assert!(
        r < 0.15 && g > 0.40 && b > 0.90 && a > 0.85,
        "expected Lucide after-press bg to be blue primary, got ({r:.3}, {g:.3}, {b:.3}, {a:.3})"
    );

    // 3. Move hover to 全部 (now unselected) -> 全部 muted gray, Lucide solid blue.
    app.hover(&all_sel)?;
    app.settle();
    let (ar, ag, ab, aa) = get_rgba(&app, &all_sel)?;
    let (lr, lg, lb, la) = get_rgba(&app, &lucide_sel)?;
    println!(
        "3_ALL_HOVER=({ar:.3}, {ag:.3}, {ab:.3}, {aa:.3}) LUCIDE_IDLE=({lr:.3}, {lg:.3}, {lb:.3}, {la:.3})"
    );
    assert!(
        ar > 0.85 && ag > 0.85 && ab > 0.85,
        "expected unselected hovered 全部 to be light muted gray, got ({ar:.3}, {ag:.3}, {ab:.3}, {aa:.3})"
    );
    assert!(
        lr < 0.15 && lg > 0.40 && lb > 0.90 && la > 0.98,
        "expected idle selected Lucide to be solid blue primary, got ({lr:.3}, {lg:.3}, {lb:.3}, {la:.3})"
    );

    // 4. Move hover back to Lucide -> still blue (#007AFFE6).
    app.hover(&lucide_sel)?;
    app.settle();
    let (r, g, b, a) = get_rgba(&app, &lucide_sel)?;
    println!("4_LUCIDE_REHOVER=({r:.3}, {g:.3}, {b:.3}, {a:.3})");
    assert!(
        r < 0.15 && g > 0.40 && b > 0.90 && a > 0.85,
        "expected re-hovered selected Lucide to stay blue primary, got ({r:.3}, {g:.3}, {b:.3}, {a:.3})"
    );

    // 5. Click Tabler & hover Tabler -> blue (#007AFFE6).
    app.press(&tabler_sel)?;
    app.hover(&tabler_sel)?;
    app.settle();
    let (r, g, b, a) = get_rgba(&app, &tabler_sel)?;
    println!("5_TABLER_SELECTED_HOVER=({r:.3}, {g:.3}, {b:.3}, {a:.3})");
    assert!(
        r < 0.15 && g > 0.40 && b > 0.90 && a > 0.85,
        "expected selected hovered Tabler to be blue primary, got ({r:.3}, {g:.3}, {b:.3}, {a:.3})"
    );

    Ok(())
}

fn sample_store_catalog() -> Vec<StoreExtensionItem> {
    vec![
        StoreExtensionItem {
            id: "com.mioclip.extension.new-tool".into(),
            folder_name: "NewTool".into(),
            name: "New Tool".into(),
            name_zh: "全新工具".into(),
            name_en: "New Tool".into(),
            description: "Brand new featured helper".into(),
            description_zh: "精选新工具".into(),
            category: "text_tools".into(),
            icon: "sparkles".into(),
            version: Some("1.0.0".into()),
            min_app_version: Some("0.4.0".into()),
            author: Some("alice".into()),
            author_url: Some("https://github.com/alice".into()),
            featured: true,
            featured_order: Some(0),
            r#type: "js".into(),
            has_options: false,
            download_url: "https://mioclip.github.io/downloads/extensions/NewTool.mioclipextz"
                .into(),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        },
        StoreExtensionItem {
            id: "com.mioclip.extension.already".into(),
            folder_name: "Already".into(),
            name: "Already Installed".into(),
            name_zh: "已装扩展".into(),
            name_en: "Already Installed".into(),
            description: "Already present".into(),
            description_zh: "本地已存在".into(),
            category: "developer".into(),
            icon: "code".into(),
            version: Some("1.0.0".into()),
            min_app_version: None,
            author: None,
            author_url: None,
            featured: false,
            featured_order: None,
            r#type: "url".into(),
            has_options: false,
            download_url: "https://mioclip.github.io/downloads/extensions/Already.mioclipextz"
                .into(),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        },
        StoreExtensionItem {
            id: "com.mioclip.extension.upgradable".into(),
            folder_name: "Upgradable".into(),
            name: "Upgradable Ext".into(),
            name_zh: "可更新扩展".into(),
            name_en: "Upgradable Ext".into(),
            description: "Has a newer version".into(),
            description_zh: "有新版本可更新".into(),
            category: "developer".into(),
            icon: "terminal".into(),
            version: Some("2.0.0".into()),
            min_app_version: None,
            author: None,
            author_url: None,
            featured: false,
            featured_order: None,
            r#type: "js".into(),
            has_options: false,
            download_url: "https://mioclip.github.io/downloads/extensions/Upgradable.mioclipextz"
                .into(),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        },
        StoreExtensionItem {
            id: "com.mioclip.extension.future".into(),
            folder_name: "Future".into(),
            name: "Future Ext".into(),
            name_zh: "未来版本扩展".into(),
            name_en: "Future Ext".into(),
            description: "Requires newer MioClip".into(),
            description_zh: "需要更高版本主程序".into(),
            category: "search_ai".into(),
            icon: "globe".into(),
            version: Some("1.0.0".into()),
            min_app_version: Some("9.9.0".into()),
            author: None,
            author_url: None,
            featured: false,
            featured_order: None,
            r#type: "js".into(),
            has_options: false,
            download_url: "https://mioclip.github.io/downloads/extensions/Future.mioclipextz"
                .into(),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        },
    ]
}

fn push_installed_ext(state: &Arc<Mutex<MockState>>, id: &str, name: &str, version: &str) {
    state
        .lock()
        .unwrap()
        .snapshot
        .extensions
        .push(ExtensionItem {
            version: Some(version.into()),
            online: true,
            id: id.into(),
            name: name.into(),
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            enabled: true,
            builtin: false,
            error: None,
            icon: Some("code".into()),
            custom_icon: None,
            default_icon: Some("code".into()),
            description: None,
            fields: Vec::new(),
            app_filter: None,
            has_settings_ui: false,
        });
}

#[test]
fn extension_store_browse_filter_and_direct_install() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    state.lock().unwrap().store_catalog = sample_store_catalog();
    push_installed_ext(&state, "com.mioclip.extension.already", "已装扩展", "1.0.0");
    push_installed_ext(
        &state,
        "com.mioclip.extension.upgradable",
        "可更新扩展",
        "1.0.0",
    );
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 1);
    app.wait_for("id:ext-open-store-btn")?;
    app.press("id:ext-open-store-btn")?;
    app.wait_for("id:extension-store")?;

    app.wait_for("text:/全新工具/")?;
    app.wait_for("text:/已装扩展/")?;
    app.wait_for("text:/可更新扩展/")?;
    app.wait_for("text:/未来版本扩展/")?;
    assert!(
        app.wait_for_gone("id:store-load-more", Duration::from_millis(200))
            .is_ok(),
        "virtualized store list should not render a manual Load More button"
    );

    // Filter to featured only.
    app.press("id:store-cat-featured")?;
    app.wait_for("text:/全新工具/")?;
    app.wait_for_gone("text:/已装扩展/", Duration::from_secs(1))?;

    // Direct one-click install (no confirmation modal).
    app.press("安装 全新工具")?;
    app.settle();
    {
        let st = state.lock().unwrap();
        assert_eq!(st.store_installed.len(), 1);
        assert_eq!(st.store_installed[0].1, "com.mioclip.extension.new-tool");
    }
    assert!(
        app.wait_for_gone("text:/确认安装/", Duration::from_millis(500))
            .is_ok(),
        "direct store install should not open confirmation modal"
    );

    Ok(())
}

#[test]
fn extension_store_light_mode_hover_contrast() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    state.lock().unwrap().snapshot.appearance = 2;
    state.lock().unwrap().store_catalog = sample_store_catalog();
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state, driver, 1);
    app.wait_for("id:ext-open-store-btn")?;
    app.press("id:ext-open-store-btn")?;
    app.wait_for("id:extension-store")?;
    app.wait_for("id:store-cat-featured")?;

    let get_rgba =
        |app: &nsh_testing::Headless, sel: &str| -> Result<(f32, f32, f32, f32), String> {
            let st = app
                .screen()
                .view_style(sel)?
                .unwrap_or_else(|| panic!("missing view_style for {sel}"));
            let raw = st
                .background_color
                .unwrap_or_else(|| panic!("missing bg for {sel}: {st:?}"));
            let c = nsh_core::Rgba::from(nsh_core::Color(raw));
            Ok((c.r, c.g, c.b, c.a))
        };

    // Hover category pill (unselected -> selected -> re-hover) in Light mode.
    app.hover("id:store-cat-featured")?;
    app.settle();
    app.press("id:store-cat-featured")?;
    app.settle();
    app.hover("id:store-cat-all")?;
    app.settle();
    app.hover("id:store-cat-featured")?;
    app.settle();

    let cat_bg = get_rgba(&app, "id:store-cat-featured")?;
    assert!(
        cat_bg.2 > cat_bg.0,
        "selected featured pill in Light mode should keep blue tint on hover, got {cat_bg:?}"
    );

    app.wait_for("安装 全新工具")?;
    let btn_id = app
        .screen()
        .press_target("安装 全新工具")?
        .expect("install button press target");
    let btn_sel = format!("view:{btn_id}");
    app.hover(&btn_sel)?;
    app.settle();
    let btn_bg = get_rgba(&app, &btn_sel)?;
    assert!(
        btn_bg.2 > 0.85 && btn_bg.0 < 0.25,
        "primary Install button in Light mode should stay blue on hover, got {btn_bg:?}"
    );

    Ok(())
}

#[test]
fn extension_store_auto_refreshes_stale_cache() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.store_catalog = sample_store_catalog();
        st.store_return_stale_once = true;
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 1);
    app.wait_for("id:ext-open-store-btn")?;
    app.press("id:ext-open-store-btn")?;
    app.wait_for("text:/全新工具/")?;
    app.settle();

    let calls = state.lock().unwrap().store_fetch_calls.clone();
    assert_eq!(
        calls,
        vec![false, true],
        "expired cache should render immediately then trigger silent force=true refresh"
    );
    Ok(())
}

fn load_real_or_synthetic_153_items() -> Vec<StoreExtensionItem> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../mioclip.github.io/public/downloads/extensions/index.json");
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && let Some(arr) = val.get("extensions")
        && let Ok(items) = serde_json::from_value::<Vec<StoreExtensionItem>>(arr.clone())
        && !items.is_empty()
    {
        return items;
    }
    (0..153)
        .map(|i| StoreExtensionItem {
            id: format!("com.mioclip.extension.item-{i}"),
            folder_name: format!("Item{i}"),
            name: format!("Item {i}"),
            name_zh: format!("扩展条目 {i}"),
            name_en: format!("Item {i}"),
            description: "Synthetic item for virtualization benchmark".into(),
            description_zh: "用于虚拟列表与滚动性能验证的示例扩展".into(),
            category: if i % 2 == 0 {
                "developer".into()
            } else {
                "text_tools".into()
            },
            icon: "code".into(),
            version: Some("1.0.0".into()),
            min_app_version: None,
            author: None,
            author_url: None,
            featured: i < 11,
            featured_order: (i < 11).then_some(i),
            r#type: "js".into(),
            has_options: false,
            download_url: format!(
                "https://mioclip.github.io/downloads/extensions/Item{i}.mioclipextz"
            ),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        })
        .collect()
}

#[test]
fn extension_store_virtualization_and_performance_153_items() -> Result<(), String> {
    use std::time::Instant;

    let catalog = load_real_or_synthetic_153_items();
    let total_items = catalog.len();
    let state = MockBackend::with_sample_data();
    state.lock().unwrap().store_catalog = catalog;
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state, driver, 1);
    app.wait_for("id:ext-open-store-btn")?;

    let t_open = Instant::now();
    app.press("id:ext-open-store-btn")?;
    app.wait_for("id:store-card-cell")?;
    app.settle();
    let open_ms = t_open.elapsed().as_secs_f64() * 1000.0;
    let initial_cells = app.screen().count("id:store-card-cell")?;

    let t_scroll = Instant::now();
    for _ in 0..3 {
        app.scroll("id:main-scroll", nsh_core::geometry::Points(600.0))?;
        app.settle();
    }
    let scroll_ms = t_scroll.elapsed().as_secs_f64() * 1000.0;
    let scrolled_cells = app.screen().count("id:store-card-cell")?;

    let t_cat = Instant::now();
    app.press("id:store-cat-developer")?;
    app.settle();
    app.press("id:store-cat-featured")?;
    app.settle();
    app.press("id:store-cat-all")?;
    app.settle();
    let cat_ms = t_cat.elapsed().as_secs_f64() * 1000.0;

    let t_search = Instant::now();
    app.type_text("id:store-search", "json")?;
    app.settle();
    let search_cells = app.screen().count("id:store-card-cell")?;
    let search_ms = t_search.elapsed().as_secs_f64() * 1000.0;

    println!(
        "STORE_PERF total={total_items} initial_cells={initial_cells} scrolled_cells={scrolled_cells} search_cells={search_cells} open_ms={open_ms:.1} scroll_ms={scroll_ms:.1} cat_ms={cat_ms:.1} search_ms={search_ms:.1}"
    );
    assert!(
        initial_cells > 0 && initial_cells < 40,
        "expected virtualized initial cell count < 40 for {total_items} items, got {initial_cells}"
    );
    assert!(
        scrolled_cells > 0 && scrolled_cells < 40,
        "expected virtualized cell count < 40 while scrolling, got {scrolled_cells}"
    );
    Ok(())
}

#[test]
fn toolbar_overflow_setting_and_dispatch() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{
        ActionBarState, BarMetrics, BarPlace, ResultBubbleState, SelectionBarController,
        collapse_overflow_actions_with_label, selection_bar_overlay,
    };
    use nsh_core::prelude::*;

    // 1. Preferences dropdown updates barMaxItems cleanly.
    let state = MockBackend::with_sample_data();
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });
    let mut prefs_app = start_app_with(state.clone(), driver, 4);
    prefs_app.wait_for("触发与位置")?;
    prefs_app.press("触发与位置")?;
    prefs_app.wait_for("text:/最大显示数量/")?;
    prefs_app.press("最大显示数量")?;
    prefs_app.wait_for("text:/6 个/")?;
    prefs_app.press("6 个")?;
    prefs_app.settle();
    {
        let st = state.lock().unwrap();
        assert_eq!(st.snapshot.bar_max_items, 6);
        assert!(
            st.changes
                .iter()
                .any(|(k, v, en)| k == "barMaxItems" && v == "6" && *en),
            "expected barMaxItems change, got {:?}",
            st.changes
        );
    }

    // 2. Overlay collapses 8 actions into 5 + `...` and dispatches original ID 5.
    let dispatched = Arc::new(Mutex::new(Vec::<u32>::new()));
    let dispatched_ui = Arc::clone(&dispatched);
    let raw_labels: Vec<ActionOffer> = (0..8)
        .map(|i| ActionOffer {
            title: format!("Action{i}"),
            icon: Some("copy".into()),
            separator: false,
            deferred_wait: false,
            has_submenu: false,
            primary_action: false,
            submenu: Vec::new(),
        })
        .collect();
    let collapsed = collapse_overflow_actions_with_label(
        &raw_labels,
        6,
        Some(800.0),
        BarMetrics::for_size(1),
        "更多",
    );
    assert_eq!(collapsed.len(), 6);
    assert!(collapsed[5].has_submenu);

    let fixture_id = register_test_fixture(move || {
        mioclip_app::i18n::set_language(1);
        let actions = signal(ActionBarState {
            x: 320.0,
            y: 120.0,
            rev: 1,
            place: BarPlace::Below,
            labels: collapsed.clone(),
            work_area: Some([0.0, 0.0, 1280.0, 720.0]),
        });
        let result: Signal<Option<ResultBubbleState>> = signal(None);
        let open_path: Signal<Vec<usize>> = signal(Vec::new());
        let ctrl = SelectionBarController::new();
        let disp = Arc::clone(&dispatched_ui);
        view()
            .w(px(640.0))
            .h(px(400.0))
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
                move |idx| disp.lock().unwrap().push(idx),
                || {},
                |_| {},
                |_| {},
                |_| {},
                || {},
            ))
            .into_element()
    });

    let mut overlay_app =
        Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
            TestHostProps { id: fixture_id }
        })))
        .expect("start overflow overlay fixture");
    overlay_app.wait_for("label:更多")?;
    overlay_app.hover("label:更多")?;
    overlay_app.wait_for("id:dropdown-panel-0")?;
    overlay_app.wait_for("id:menu-item-5")?;
    overlay_app.press("id:menu-item-5")?;
    overlay_app.settle();

    assert_eq!(
        *dispatched.lock().unwrap(),
        vec![5],
        "clicking first overflow item should dispatch original action ID 5"
    );
    Ok(())
}

#[test]
fn extension_app_filter_modal_and_row_badge() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 1);
    app.wait_for("id:expand-builtin.copy")?;
    app.press("id:expand-builtin.copy")?;
    app.wait_for("id:ext-settings-modal")?;
    assert!(
        app.screen().layout("id:ext-app-filter-input")?.is_none(),
        "app filter should be collapsed out of main settings modal"
    );
    app.press("id:modal-more-btn")?;
    app.wait_for("id:modal-app-filter")?;
    app.press("id:modal-app-filter")?;
    app.wait_for("id:ext-app-filter-view")?;
    app.wait_for("text:/生效应用/")?;

    // 1. Switching to "仅限以下" with 0 apps must NOT emit a no-op backend reload.
    app.press("仅限以下")?;
    app.wait_for("id:ext-app-filter-input")?;
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .all(|(k, _, _)| k != "extAppFilter"),
        "switching mode with 0 apps should not trigger extAppFilter save"
    );

    // 2. Inline running-app tray supports rapid multi-select without closing.
    app.press("id:ext-app-filter-pick")?;
    app.wait_for("id:ext-app-pick-code.exe")?;
    app.press("id:ext-app-pick-code.exe")?;
    app.wait_for("id:ext-app-chip-code.exe")?;
    app.wait_for("id:ext-app-pick-notepad.exe")?;
    app.press("id:ext-app-pick-notepad.exe")?;
    app.wait_for("id:ext-app-chip-notepad.exe")?;

    // 3. Removing all chips clears backend filter WITHOUT snapping mode back to "全部".
    app.press("id:ext-app-chip-notepad.exe")?;
    app.wait_for_gone("id:ext-app-chip-notepad.exe", Duration::from_secs(1))?;
    app.press("id:ext-app-chip-code.exe")?;
    app.wait_for_gone("id:ext-app-chip-code.exe", Duration::from_secs(1))?;
    app.wait_for("id:ext-app-filter-input")?;
    assert!(
        state
            .lock()
            .unwrap()
            .snapshot
            .extensions
            .iter()
            .find(|e| e.id == "builtin.copy")
            .unwrap()
            .app_filter
            .is_none(),
        "removing last chip should clear persisted app_filter"
    );

    // 4. Add manually, switch to "排除以下", close modal -> row badge updates.
    app.type_text("id:ext-app-filter-input", "code.exe")?;
    app.press("id:ext-app-filter-add")?;
    app.wait_for("id:ext-app-chip-code.exe")?;
    app.press("排除以下")?;
    app.press("id:app-filter-back-btn")?;
    app.wait_for("id:ext-settings-modal")?;
    app.press("id:settings-modal-close")?;
    app.wait_for_gone("id:ext-settings-modal", Duration::from_secs(1))?;
    app.wait_for("text:/排除 1 个应用/")?;

    {
        let st = state.lock().unwrap();
        let copy_ext = st
            .snapshot
            .extensions
            .iter()
            .find(|e| e.id == "builtin.copy")
            .unwrap();
        assert_eq!(
            copy_ext
                .app_filter
                .as_ref()
                .map(|f| (f.mode.as_str(), f.apps.as_slice())),
            Some(("exclude", ["code.exe".to_owned()].as_slice()))
        );
    }

    // 5. Reopening modal restores persisted filter state.
    app.press("id:expand-builtin.copy")?;
    app.wait_for("id:ext-settings-modal")?;
    app.press("id:modal-more-btn")?;
    app.wait_for("id:modal-app-filter")?;
    app.press("id:modal-app-filter")?;
    app.wait_for("id:ext-app-filter-view")?;
    app.wait_for("id:ext-app-chip-code.exe")?;
    Ok(())
}

#[test]
fn extension_source_viewer_back_open_folder_and_reload() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.appearance = 2; // Light mode check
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
                        content: "exports.v = 1;".into(),
                    },
                ],
            },
        );
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 1);
    app.wait_for("id:expand-cloud.translate")?;
    app.press("id:expand-cloud.translate")?;
    app.wait_for("id:modal-more-btn")?;
    app.press("id:modal-more-btn")?;
    app.wait_for("id:modal-view-source")?;
    app.press("id:modal-view-source")?;
    app.wait_for("id:ext-source-viewer")?;
    app.wait_for("text:/identifier: cloud\\.translate/")?;

    // Back button is positioned to the left of reload and open-folder buttons,
    // and all header controls fit cleanly inside the modal card bounds without overlapping.
    let screen = app.screen();
    let card_node = screen
        .layout("id:ext-source-viewer")?
        .ok_or("missing ext-source-viewer")?;
    let back_node = screen
        .layout("id:source-back-btn")?
        .ok_or("missing source-back-btn")?;
    let reload_node = screen
        .layout("id:source-reload-btn")?
        .ok_or("missing source-reload-btn")?;
    let open_node = screen
        .layout("id:source-open-dir-btn")?
        .ok_or("missing source-open-dir-btn")?;
    let card_right = card_node.bounds.origin.x + card_node.bounds.size.width;
    let card_bottom = card_node.bounds.origin.y + card_node.bounds.size.height;
    let back_right = back_node.bounds.origin.x + back_node.bounds.size.width;
    let reload_right = reload_node.bounds.origin.x + reload_node.bounds.size.width;
    let open_right = open_node.bounds.origin.x + open_node.bounds.size.width;
    assert!(
        back_node.bounds.origin.x < reload_node.bounds.origin.x
            && reload_right <= open_node.bounds.origin.x,
        "expected back on left, reload before open: back={:?}..{:?} reload={:?}..{:?} open={:?}..{:?}",
        back_node.bounds.origin.x,
        back_right,
        reload_node.bounds.origin.x,
        reload_right,
        open_node.bounds.origin.x,
        open_right
    );
    for (name, node) in [
        ("back", back_node),
        ("reload", reload_node),
        ("open", open_node),
    ] {
        let right = node.bounds.origin.x + node.bounds.size.width;
        let bottom = node.bounds.origin.y + node.bounds.size.height;
        assert!(
            !node.hidden
                && node.bounds.origin.x >= card_node.bounds.origin.x
                && right <= card_right
                && node.bounds.origin.y >= card_node.bounds.origin.y
                && bottom <= card_bottom,
            "header control `{name}` escaped card bounds: node={node:?} card={card_node:?}"
        );
    }

    // Open extension folder invokes backend with this extension ID.
    app.press("id:source-open-dir-btn")?;
    assert_eq!(
        state.lock().unwrap().opened_extension_folders,
        vec!["cloud.translate".to_owned()]
    );

    // Switch to second file tab, simulate external edit, click reload -> keeps tab & refreshes.
    app.press("id:source-tab-1")?;
    app.wait_for("text:/exports\\.v = 1;/")?;
    state
        .lock()
        .unwrap()
        .source_views
        .get_mut("cloud.translate")
        .unwrap()
        .files[1]
        .content = "exports.v = 2;".into();
    app.press("id:source-reload-btn")?;
    app.wait_for("text:/exports\\.v = 2;/")?;
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .any(|(k, v, en)| k == "refresh" && v.is_empty() && *en),
        "expected reload button to trigger backend refresh"
    );

    // Back button returns to extension settings modal.
    app.press("id:source-back-btn")?;
    app.wait_for_gone("id:ext-source-viewer", Duration::from_secs(1))?;
    app.wait_for("id:ext-settings-modal")?;
    Ok(())
}

#[test]
fn result_bubble_markdown_scroll_top_bar_and_pin_callback() -> Result<(), String> {
    let mut app = start_viewport::<mioclip_app::PopClipParityOverlayFixture>();
    app.wait_for("id:show-md-btn")?;

    app.press("id:show-md-btn")?;
    app.wait_for("id:result-bubble")?;
    app.wait_for("id:result-markdown-view")?;
    app.wait_for("id:result-paste-btn")?;
    app.wait_for("id:result-copy-btn")?;
    app.wait_for("id:result-pin-btn")?;
    app.wait_for("id:result-close-btn")?;

    // Header buttons sit above the body markdown view (top action bar).
    let screen = app.screen();
    let copy_layout = screen
        .layout("id:result-copy-btn")?
        .ok_or("missing result-copy-btn")?;
    let pin_layout = screen
        .layout("id:result-pin-btn")?
        .ok_or("missing result-pin-btn")?;
    let md_layout = screen
        .layout("id:result-markdown-view")?
        .ok_or("missing result-markdown-view")?;
    assert!(
        copy_layout.bounds.origin.y < md_layout.bounds.origin.y
            && pin_layout.bounds.origin.y < md_layout.bounds.origin.y,
        "expected top action bar above markdown body: copy={:?} pin={:?} md={:?}",
        copy_layout.bounds.origin.y,
        pin_layout.bounds.origin.y,
        md_layout.bounds.origin.y
    );

    // Pin passes the full un-truncated Markdown text (including final item).
    app.press("id:result-pin-btn")?;
    app.wait_for("text:/pinned:# Summary/")?;
    app.wait_for("text:/- Item 21/")?;

    app.press("id:result-close-btn")?;
    app.wait_for_gone("id:result-bubble", Duration::from_secs(1))?;
    Ok(())
}

#[test]
fn result_card_multi_event_select_toggle_canvas_svg_and_patch() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_card};
    use mioclip_app::ui::card_view::CardCallbacks;
    use mioclip_exec::card::{CardEventPayload, CardNodePatch, ResultCardDoc};
    use nsh_core::prelude::*;

    let raw_doc = serde_json::json!({
        "title": "STranslate Demo",
        "source": "hello",
        "width": 440,
        "maxHeight": 520,
        "frameless": true,
        "styles": {
            "badge": { "bg": "#007AFF", "color": "#FFFFFF", "radius": 6, "padding": [2, 6], "fontSize": 11 }
        },
        "state": { "engineGroup": "default" },
        "header": {
            "type": "row",
            "gap": "xs",
            "children": [
                {
                    "type": "select",
                    "id": "to",
                    "value": "zh-CN",
                    "options": [
                        { "label": "中文", "value": "zh-CN" },
                        { "label": "English", "value": "en" }
                    ]
                },
                { "type": "toggle", "id": "auto_speak", "label": "朗读", "checked": true, "variant": "pill" },
                { "type": "spacer" },
                {
                    "type": "button",
                    "id": "multi",
                    "icon": "<svg viewBox=\"0 0 24 24\"><path d=\"M5 12h14\"/></svg>",
                    "label": "操作",
                    "variant": "secondary",
                    "copy": "hello-copied",
                    "on": {
                        "rightClick": { "action": "alt_copy", "payload": { "mode": "raw" } }
                    }
                }
            ]
        },
        "blocks": [
            {
                "type": "group",
                "id": "bilibili",
                "title": "Bilibili",
                "collapsible": true,
                "children": [
                    { "type": "markdown", "text": "**你好**" }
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
                    { "type": "button", "id": "retry_deepl", "label": "重试", "action": "retry", "payload": "deepl", "variant": "secondary" }
                ]
            },
            { "type": "divider" },
            {
                "type": "canvas",
                "id": "overlay_demo",
                "height": 34,
                "children": [
                    { "type": "text", "text": "PRO", "rect": { "x": 4, "y": 4 }, "style": "badge" }
                ]
            }
        ]
    });
    let doc = serde_json::from_value::<ResultCardDoc>(raw_doc)
        .unwrap()
        .sanitize()
        .expect("sanitize demo card");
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
            text: "hello".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 42,
            window: Default::default(),
            card: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let cp = Arc::clone(&copied_cb);
        let ev = Arc::clone(&events_cb);
        let doc_for_patch = doc_sig;
        let cbs = CardCallbacks {
            on_copy: Rc::new(move |t| cp.lock().unwrap().push(t)),
            on_paste: Rc::new(|_| {}),
            on_speak: Rc::new(|_, _| {}),
            on_audio: Rc::new(|_| {}),
            on_open_url: Rc::new(|_| {}),
            on_event: Rc::new(move |payload| {
                let is_retry = payload.action.as_deref() == Some("retry");
                ev.lock().unwrap().push(payload);
                if is_retry {
                    let patch: CardNodePatch = serde_json::from_value(serde_json::json!({
                        "status": "ok",
                        "children": [{ "type": "markdown", "text": "**DeepL OK**" }]
                    }))
                    .unwrap();
                    if let Some(mut d) = untracked(|| doc_for_patch.try_get()) {
                        let _ = d.apply_patch("deepl", patch);
                        let _ = doc_for_patch.try_set(d);
                    }
                }
            }),
            ..Default::default()
        };
        view()
            .p(px(16.0))
            .w(px(640.0))
            .h(px(600.0))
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
    .expect("start card headless app");

    app.wait_for("id:result-bubble")?;
    app.wait_for("text:/Bilibili/")?;
    app.wait_for("text:/凭证无效/")?;
    app.wait_for("text:/PRO/")?;

    // 1. Toggle updates values dict and emits change event with default select value preserved.
    app.press("id:card-toggle-auto_speak")?;
    app.wait(Duration::from_millis(30))?;
    {
        let evs = events.lock().unwrap();
        let last = evs.last().expect("toggle event");
        assert_eq!(last.event, "change");
        assert_eq!(last.component, "toggle");
        assert_eq!(last.value, Some(serde_json::json!(false)));
        assert_eq!(last.values.get("to"), Some(&serde_json::json!("zh-CN")));
        assert_eq!(
            last.values.get("auto_speak"),
            Some(&serde_json::json!(false))
        );
    }

    // 2. Multi-event button: left click triggers built-in copy; right click triggers custom callback.
    app.press("id:card-btn-multi")?;
    app.wait(Duration::from_millis(20))?;
    assert_eq!(
        copied.lock().unwrap().as_slice(),
        &["hello-copied".to_owned()]
    );
    app.right_click("id:card-btn-multi")?;
    app.wait(Duration::from_millis(30))?;
    {
        let evs = events.lock().unwrap();
        let last = evs.last().expect("rightClick event");
        assert_eq!(last.event, "rightClick");
        assert_eq!(last.action.as_deref(), Some("alt_copy"));
        assert_eq!(last.payload, Some(serde_json::json!({ "mode": "raw" })));
    }

    // 3. Retry triggers live in-place patch on DeepL card while preserving Bilibili.
    app.press("id:card-btn-retry_deepl")?;
    app.wait_for("text:/DeepL OK/")?;
    assert!(app.screen().shows("Bilibili"));

    // 4. Collapsing Bilibili hides its body content.
    assert!(app.screen().shows("你好"));
    app.press("id:card-section-toggle-bilibili")?;
    app.wait_for_gone("text:/你好/", Duration::from_secs(1))?;
    Ok(())
}

#[test]
fn result_card_input_types_max_length_shared_actions_and_debounce() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_card};
    use mioclip_app::ui::card_view::CardCallbacks;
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
    use mioclip_app::ui::card_view::CardCallbacks;
    use mioclip_app::ui::theme::apply_appearance;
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
    use mioclip_app::ui::card_view::CardCallbacks;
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
    use mioclip_app::ui::card_view::CardCallbacks;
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
    use mioclip_app::ui::card_view::CardCallbacks;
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

#[test]
fn card_scroll_viewport_never_clips_below_bubble_and_scroll_node_works() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_card};
    use mioclip_app::ui::card_view::CardCallbacks;
    use mioclip_exec::card::ResultCardDoc;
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
    let tall_doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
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
            card: Some(tall_doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        view()
            .p(px(16.0))
            .w(px(560.0))
            .h(px(720.0))
            .child(result_bubble_with_card(
                state,
                Some(doc_sig),
                Some(CardCallbacks::default()),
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
    let short_doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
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
            card: Some(short_doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        view()
            .p(px(16.0))
            .w(px(560.0))
            .h(px(720.0))
            .child(result_bubble_with_card(
                state,
                Some(doc_sig),
                Some(CardCallbacks::default()),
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

    // Case 3: Explicit CardNode::Scroll (vertical maxHeight: 120 + horizontal).
    let inner_rows: Vec<serde_json::Value> = (0..12)
        .map(|i| serde_json::json!({ "type": "text", "text": format!("Inner item {i}") }))
        .collect();
    let h_items: Vec<serde_json::Value> = (0..8)
        .map(|i| serde_json::json!({ "type": "text", "text": format!("Chip-{i}") }))
        .collect();
    let scroll_node_doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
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
            card: Some(scroll_node_doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        view()
            .p(px(16.0))
            .w(px(560.0))
            .h(px(720.0))
            .child(result_bubble_with_card(
                state,
                Some(doc_sig),
                Some(CardCallbacks::default()),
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
        "vertical CardNode::Scroll did not clamp maxHeight: {inner_layout:?}"
    );
    Ok(())
}

#[test]
fn card_multiline_input_renders_tall_and_preserves_newlines() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_card};
    use mioclip_app::ui::card_view::CardCallbacks;
    use mioclip_exec::card::ResultCardDoc;
    use nsh_core::prelude::*;

    let captured = Arc::new(Mutex::new(None::<String>));
    let cap_ui = Arc::clone(&captured);

    let doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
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
            card: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let cap = Arc::clone(&cap_ui);
        let cbs = CardCallbacks {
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
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_card};
    use mioclip_app::ui::card_view::CardCallbacks;
    use mioclip_exec::card::{CardNodePatch, ResultCardDoc};
    use nsh_base::button;
    use nsh_core::prelude::*;

    let last_events = Arc::new(Mutex::new(Vec::<(String, String, Option<String>)>::new()));
    let ev_ui = Arc::clone(&last_events);

    let doc = serde_json::from_value::<ResultCardDoc>(serde_json::json!({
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
            card: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let ev_cb = Arc::clone(&ev_ui);
        let cbs = CardCallbacks {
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
                    .test_id("patch-tab-dict")
                    .on_press(move || {
                        if let Some(mut d) = doc_sig.try_get() {
                            d.apply_patch(
                                "mode",
                                CardNodePatch {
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
                                CardNodePatch {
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
                                CardNodePatch {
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
                                CardNodePatch {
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
                                CardNodePatch {
                                    options: Some(vec![
                                        mioclip_exec::card::CardSelectOption {
                                            label: "English".into(),
                                            value: "en".into(),
                                        },
                                        mioclip_exec::card::CardSelectOption {
                                            label: "日本語".into(),
                                            value: "ja".into(),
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
    use mioclip_app::ui::card_view::{CardCallbacks, CardSessionHandle, render_card_session};
    use mioclip_exec::ui::{
        BatchMode, ExecutionId, NodePropsPatch, NodeVisibility, ResultCardDoc, UiEnvelope, UiOp,
        UiUpdate, ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let doc: ResultCardDoc = serde_json::from_value(serde_json::json!({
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
        let sess = CardSessionHandle::new(WindowId(10), doc.clone());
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
            .child(render_card_session(
                sess,
                "src".into(),
                false,
                None,
                CardCallbacks::default(),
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
    use mioclip_app::ui::card_view::{CardCallbacks, CardSessionHandle};
    use mioclip_exec::ui::{
        ExecutionId, PatchField, ResultCardDoc, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let fired = Arc::new(Mutex::new(Vec::<String>::new()));
    let closed_count = Arc::new(Mutex::new(0usize));
    let f_ui = Arc::clone(&fired);
    let c_ui = Arc::clone(&closed_count);

    let doc: ResultCardDoc = serde_json::from_value(serde_json::json!({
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
        let sess = CardSessionHandle::new(WindowId(20), doc.clone());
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
            card: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1280.0, 720.0]),
        };
        let f_cb = Arc::clone(&f_ui);
        let c_cb = Arc::clone(&c_ui);
        let cbs = CardCallbacks {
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
                                    execution_id: ExecutionId(1),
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
                                let sub: ResultCardDoc =
                                    serde_json::from_value(serde_json::json!({
                                        "title": "Subpage",
                                        "blocks": [{ "type": "text", "text": "Detail View" }]
                                    }))
                                    .unwrap();
                                s_push.apply_envelope(UiEnvelope {
                                    window_id: WindowId(20),
                                    view_id: ViewId(1),
                                    generation: 1,
                                    execution_id: ExecutionId(2),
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
                                    execution_id: ExecutionId(3),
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
    use mioclip_app::ui::card_view::{CardCallbacks, CardSessionHandle, render_card_session};
    use mioclip_exec::ui::{ResultCardDoc, WindowId};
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
    let doc: ResultCardDoc = serde_json::from_value(serde_json::json!({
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
        let sess = CardSessionHandle::new(WindowId(30), doc.clone());
        let ev_cb = Arc::clone(&ev_ui);
        let cbs = CardCallbacks {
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
            .child(render_card_session(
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
    use mioclip_app::ui::card_view::{CardCallbacks, CardSessionHandle, render_card_session};
    use mioclip_exec::ui::{
        ExecutionId, NodePropsPatch, PatchField, ResultCardDoc, StyleRef, UiEnvelope, UiOp,
        UiUpdate, ViewId, WindowId,
    };
    use nsh_base::button;
    use nsh_core::prelude::*;

    let doc: ResultCardDoc = serde_json::from_value(serde_json::json!({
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
        let sess = CardSessionHandle::new(WindowId(40), doc.clone());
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
            .child(render_card_session(
                sess,
                String::new(),
                false,
                None,
                CardCallbacks::default(),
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
fn ui_engine_reorderable_list_drag_and_event() -> Result<(), String> {
    use mioclip_app::ui::card_view::{CardCallbacks, CardSessionHandle, render_card_session};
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
    use mioclip_app::ui::card_view::{CardCallbacks, CardSessionHandle};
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
    use mioclip_app::ui::card_view::{CardCallbacks, CardSessionHandle, render_card_session};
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
    use mioclip_app::ui::card_view::{CardCallbacks, CardSessionHandle, render_card_session};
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
