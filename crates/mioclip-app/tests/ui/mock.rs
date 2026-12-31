//! Full headless UI integration tests for MioClip.

use std::{
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use mioclip_app::{
    TestHost, TestHostProps,
    backend::{
        ActionOffer, AppBackend, AppRuleItem, AppSnapshot, BackupPreview, BackupRestoreReport,
        BackupSummary, BatchUpdateItem, BatchUpdatePreview, BatchUpdateResult, ChoiceItem,
        CloudSyncPublicConfig, CloudTestReport, CloudUploadReport, ExtensionAppFilterView,
        ExtensionField, ExtensionItem, ExtensionSourceView, InstallPreview, ListSubField,
        LocalBoxFuture, RuleItemView, RuleSubscriptionView, S3PublicConfig, SaveCloudSyncInput,
        StoreCatalog, StoreExtensionItem, StoreInstallResult, StoreSourceProbeResult,
        SubProbePreview, SyncResult, TodayStats, UsageBucket, UsageReport, UsageTriggers,
        WebDavPublicConfig,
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

pub(crate) fn desktop_config(root: nsh_engine::Root) -> EngineConfig {
    let mut cfg = EngineConfig {
        viewport: Size::new(Points(960.0), Points(660.0)),
        ..EngineConfig::new(root)
    };
    cfg.environment.os = Os::Windows;
    cfg
}

pub(crate) fn start_viewport<
    T: nsh_core::element::Component<Props = mioclip_app::EmptyProps> + 'static,
>() -> Headless {
    Headless::start(desktop_config(windowed_root::<T>())).expect("start headless component")
}

#[derive(Default)]
pub(crate) struct MockState {
    pub(crate) snapshot: AppSnapshot,
    pub(crate) changes: Vec<(String, String, bool)>,
    pub(crate) uninstalled: Vec<String>,
    pub(crate) installed_urls: Vec<String>,
    pub(crate) batch_confirmed: usize,
    pub(crate) batch_selected_ids: Vec<Vec<String>>,
    pub(crate) batch_preview_override: Option<BatchUpdatePreview>,
    pub(crate) sub_mutations: Vec<(String, String, String, bool)>,
    pub(crate) running_visible: Vec<String>,
    pub(crate) running_all: Vec<String>,
    pub(crate) cloud_config: Option<CloudSyncPublicConfig>,
    pub(crate) cloud_ops: Vec<String>,
    pub(crate) store_catalog: Vec<StoreExtensionItem>,
    pub(crate) store_installed: Vec<(String, String)>,
    pub(crate) store_fetch_calls: Vec<bool>,
    pub(crate) store_return_stale_once: bool,
    pub(crate) source_views: HashMap<String, ExtensionSourceView>,
    pub(crate) opened_extension_folders: Vec<String>,
    pub(crate) diag_log_path: Option<std::path::PathBuf>,
    pub(crate) diag_read_count: usize,
    pub(crate) copied_texts: Vec<String>,
    pub(crate) needs_ax_permission: bool,
    pub(crate) grant_ax_on_open: bool,
    pub(crate) ax_settings_opened: usize,
    pub(crate) settings_ui_doc: Option<mioclip_exec::ui::UiDoc>,
    pub(crate) settings_ui_events: Vec<String>,
    pub(crate) ext_data_bytes: HashMap<String, u64>,
    pub(crate) opened_standalone_exts: Vec<(String, isize)>,
}

pub(crate) struct MockBackend {
    pub(crate) state: Arc<Mutex<MockState>>,
}

impl MockBackend {
    pub(crate) fn new(state: Arc<Mutex<MockState>>) -> Rc<Self> {
        Rc::new(Self { state })
    }

    pub(crate) fn with_sample_data() -> Arc<Mutex<MockState>> {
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

pub(crate) fn sample_snapshot() -> AppSnapshot {
    AppSnapshot {
        language: 1,
        language_code: None,
        appearance: 1,
        click_feedback: 1,
        tooltip_speed: 2,
        submenu_layout: 0,
        bar_size: 1,
        tools_bar_size: 1,
        bar_max_items: 0,
        ui_scale: 0,
        cloud_provider: 0,
        offset: 8,
        offset_x: 0,
        hotkey: "Ctrl+Alt+Q".to_owned(),
        tools_hotkey: String::new(),
        tools_shortcut_enabled: false,
        update_priority: "mirror".to_owned(),
        shortcut_enabled: true,
        tools_extra_trigger: 1,
        tools_middle_hold_sensitivity: 1,
        onboarding_version: mioclip_runtime::settings::CURRENT_ONBOARDING_VERSION,
        clipboard_hotkey: String::new(),
        clipboard_shortcut_enabled: false,
        accent: "blue".to_owned(),
        material: "window".to_owned(),
        silent_start: 0,
        check_ext_updates_on_startup: true,
        verbose_diag_log: false,
        command_hotkeys: HashMap::new(),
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
                position_mode: None,
                default_position_mode: None,
                lock_position_mode: false,
                app_filter: None,
                has_settings_ui: false,
                commands: Vec::new(),
                events: Vec::new(),
                entitlements: Vec::new(),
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
                position_mode: None,
                default_position_mode: None,
                lock_position_mode: false,
                app_filter: None,
                has_settings_ui: false,
                commands: Vec::new(),
                events: Vec::new(),
                entitlements: Vec::new(),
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
                position_mode: None,
                default_position_mode: None,
                lock_position_mode: false,
                app_filter: None,
                has_settings_ui: false,
                commands: Vec::new(),
                events: Vec::new(),
                entitlements: Vec::new(),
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
        tools_rules: Vec::new(),
        tools_items: Vec::new(),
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
            "toolsShortcut" => {
                let trimmed = value.trim();
                st.snapshot.tools_hotkey = trimmed.to_owned();
                st.snapshot.tools_shortcut_enabled = enabled && !trimmed.is_empty();
            }
            "clipboardShortcut" => {
                let trimmed = value.trim();
                st.snapshot.clipboard_hotkey = trimmed.to_owned();
                st.snapshot.clipboard_shortcut_enabled = enabled && !trimmed.is_empty();
            }
            "silentStart" => {
                st.snapshot.silent_start = value
                    .parse::<u8>()
                    .ok()
                    .filter(|m| *m <= 2)
                    .unwrap_or_else(|| u8::from(enabled));
            }
            "checkExtUpdatesOnStartup" => st.snapshot.check_ext_updates_on_startup = enabled,
            "verboseDiagLog" => st.snapshot.verbose_diag_log = enabled,
            "clickFeedback" => st.snapshot.click_feedback = value.parse().unwrap_or(1),
            "tooltipSpeed" => st.snapshot.tooltip_speed = value.parse().unwrap_or(3),
            "barSize" => st.snapshot.bar_size = value.parse().unwrap_or(1),
            "toolsBarSize" => st.snapshot.tools_bar_size = value.parse().unwrap_or(1),
            "barMaxItems" => st.snapshot.bar_max_items = value.parse().unwrap_or(0),
            "submenuLayout" => st.snapshot.submenu_layout = value.parse().unwrap_or(0),
            "uiScale" => st.snapshot.ui_scale = value.parse().unwrap_or(0),
            "cloudProvider" => st.snapshot.cloud_provider = value.parse().unwrap_or(0),
            "language" => match value {
                "0" | "1" | "2" => {
                    st.snapshot.language = value.parse().unwrap_or(0);
                    st.snapshot.language_code = None;
                }
                "auto" => {
                    st.snapshot.language = 0;
                    st.snapshot.language_code = None;
                }
                raw => {
                    let lower = raw.to_ascii_lowercase();
                    if lower == "zh-cn" || lower == "zh" {
                        st.snapshot.language = 1;
                        st.snapshot.language_code = Some("zh-CN".to_owned());
                    } else if lower == "en" {
                        st.snapshot.language = 2;
                        st.snapshot.language_code = Some("en".to_owned());
                    } else {
                        st.snapshot.language = 0;
                        st.snapshot.language_code = Some(raw.to_owned());
                    }
                }
            },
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
                if let Ok((id, raw)) = serde_json::from_str::<(String, String)>(value) {
                    if let Some(ext) = st.snapshot.extensions.iter_mut().find(|e| e.id == id) {
                        if raw.is_empty() {
                            ext.custom_icon = None;
                            ext.icon = ext.default_icon.clone();
                        } else {
                            ext.custom_icon = Some(raw.clone());
                            ext.icon = Some(raw.clone());
                        }
                    }
                    if let Some(item) = st.snapshot.tools_items.iter_mut().find(|i| i.id == id) {
                        if raw.is_empty() {
                            item.custom_icon = None;
                            item.icon = item.default_icon.clone();
                        } else {
                            item.custom_icon = Some(raw.clone());
                            item.icon = Some(raw);
                        }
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
                        position_mode: None,
                        default_position_mode: None,
                        lock_position_mode: false,
                        app_filter: None,
                        has_settings_ui: false,
                        commands: Vec::new(),
                        events: Vec::new(),
                        entitlements: Vec::new(),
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
                        position_mode: None,
                        default_position_mode: None,
                        lock_position_mode: false,
                        app_filter: None,
                        has_settings_ui: false,
                        commands: Vec::new(),
                        events: Vec::new(),
                        entitlements: Vec::new(),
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
            "toolsExtraTrigger" => {
                if let Ok(mode) = value.parse::<u8>()
                    && mode <= 1
                {
                    st.snapshot.tools_extra_trigger = mode;
                }
            }
            "toolsMiddleHoldSensitivity" => {
                if let Ok(level) = value.parse::<u8>()
                    && level <= 2
                {
                    st.snapshot.tools_middle_hold_sensitivity = level;
                }
            }
            "onboardingVersion" => {
                if let Ok(ver) = value.parse::<u32>() {
                    st.snapshot.onboarding_version = ver;
                }
            }
            "toolsRule" => {
                if !enabled {
                    st.snapshot
                        .tools_rules
                        .retain(|r| !r.pattern.eq_ignore_ascii_case(value));
                } else if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(value)
                    && let Some(pattern) = parsed.get("pattern").and_then(|v| v.as_str())
                    && let Some(policy) = parsed
                        .get("policy")
                        .and_then(|v| v.as_u64())
                        .and_then(|v| u8::try_from(v).ok())
                {
                    if let Some(existing) = st
                        .snapshot
                        .tools_rules
                        .iter_mut()
                        .find(|r| r.pattern.eq_ignore_ascii_case(pattern))
                    {
                        existing.policy = policy;
                    } else {
                        st.snapshot
                            .tools_rules
                            .push(mioclip_app::backend::ToolsBarRuleItem {
                                pattern: pattern.to_owned(),
                                policy,
                            });
                    }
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
            "toolsFolderCreate" => {
                let id = format!("mioclip.tools.folder.{}", st.snapshot.tools_items.len() + 1);
                let after = serde_json::from_str::<serde_json::Value>(value)
                    .ok()
                    .and_then(|v| v.get("after").and_then(|s| s.as_str()).map(str::to_owned));
                let new_item = mioclip_app::backend::ToolsLayoutItem {
                    id,
                    title: "新建文件夹".into(),
                    extension_id: String::new(),
                    extension_name: String::new(),
                    command_id: String::new(),
                    mode: String::new(),
                    icon: Some("folder".into()),
                    custom_icon: None,
                    default_icon: Some("folder".into()),
                    hotkey: None,
                    enabled: true,
                    folder: true,
                    separator: false,
                    folder_items: Vec::new(),
                    parent_folder: None,
                };
                if let Some(anchor) = after
                    && let Some(pos) = st.snapshot.tools_items.iter().position(|i| i.id == anchor)
                {
                    st.snapshot.tools_items.insert(pos + 1, new_item);
                } else {
                    st.snapshot.tools_items.insert(0, new_item);
                }
            }
            "toolsSeparatorCreate" => {
                let id = format!(
                    "mioclip.tools.separator.{}",
                    st.snapshot.tools_items.len() + 1
                );
                let new_item = mioclip_app::backend::ToolsLayoutItem {
                    id,
                    title: String::new(),
                    extension_id: String::new(),
                    extension_name: String::new(),
                    command_id: String::new(),
                    mode: String::new(),
                    icon: None,
                    custom_icon: None,
                    default_icon: None,
                    hotkey: None,
                    enabled: true,
                    folder: false,
                    separator: true,
                    folder_items: Vec::new(),
                    parent_folder: None,
                };
                if !value.is_empty()
                    && let Some(pos) = st.snapshot.tools_items.iter().position(|i| i.id == value)
                {
                    st.snapshot.tools_items.insert(pos + 1, new_item);
                } else {
                    st.snapshot.tools_items.insert(0, new_item);
                }
            }
            "toolsFolderRename" => {
                if let Ok((id, name)) = serde_json::from_str::<(String, String)>(value)
                    && let Some(item) = st.snapshot.tools_items.iter_mut().find(|i| i.id == id)
                {
                    item.title = name;
                }
            }
            "toolsFolderDelete" => {
                st.snapshot.tools_items.retain(|i| i.id != value);
                for item in &mut st.snapshot.tools_items {
                    item.folder_items.retain(|c| c != value);
                    if item.parent_folder.as_deref() == Some(value) {
                        item.parent_folder = None;
                    }
                }
            }
            "extCommandEnabled" => {
                if let Ok((ext_id, cmd_id)) = serde_json::from_str::<(String, String)>(value) {
                    if let Some(ext) = st.snapshot.extensions.iter_mut().find(|e| e.id == ext_id)
                        && let Some(cmd) = ext.commands.iter_mut().find(|c| c.id == cmd_id)
                    {
                        cmd.enabled = enabled;
                    }
                    let key = mioclip_runtime::settings::command_hotkey_key(&ext_id, &cmd_id);
                    if let Some(item) = st.snapshot.tools_items.iter_mut().find(|i| i.id == key) {
                        item.enabled = enabled;
                    }
                }
            }
            "commandHotkey" => {
                if let Ok((ext_id, cmd_id, spec)) =
                    serde_json::from_str::<(String, String, String)>(value)
                    && !ext_id.is_empty()
                    && !cmd_id.is_empty()
                {
                    let key = mioclip_runtime::settings::command_hotkey_key(&ext_id, &cmd_id);
                    let trimmed = spec.trim();
                    if !enabled || trimmed.is_empty() {
                        st.snapshot.command_hotkeys.remove(&key);
                        if let Some(ext) =
                            st.snapshot.extensions.iter_mut().find(|e| e.id == ext_id)
                            && let Some(cmd) = ext.commands.iter_mut().find(|c| c.id == cmd_id)
                        {
                            cmd.hotkey = None;
                        }
                        if let Some(item) = st
                            .snapshot
                            .tools_items
                            .iter_mut()
                            .find(|i| i.extension_id == ext_id && i.command_id == cmd_id)
                        {
                            item.hotkey = None;
                        }
                    } else {
                        st.snapshot.command_hotkeys.insert(key, trimmed.to_owned());
                        if let Some(ext) =
                            st.snapshot.extensions.iter_mut().find(|e| e.id == ext_id)
                            && let Some(cmd) = ext.commands.iter_mut().find(|c| c.id == cmd_id)
                        {
                            cmd.hotkey = Some(trimmed.to_owned());
                        }
                        if let Some(item) = st
                            .snapshot
                            .tools_items
                            .iter_mut()
                            .find(|i| i.extension_id == ext_id && i.command_id == cmd_id)
                        {
                            item.hotkey = Some(trimmed.to_owned());
                        }
                    }
                }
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
                position_mode: None,
                default_position_mode: None,
                lock_position_mode: false,
                app_filter: None,
                has_settings_ui: false,
                commands: Vec::new(),
                events: Vec::new(),
                entitlements: Vec::new(),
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
                has_commands: false,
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
                position_mode: None,
                default_position_mode: None,
                lock_position_mode: false,
                app_filter: None,
                has_settings_ui: false,
                commands: Vec::new(),
                events: Vec::new(),
                entitlements: Vec::new(),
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
    ) -> async_channel::Receiver<mioclip_app::backend::UiStreamEvent> {
        let (tx, rx) = async_channel::bounded(4);
        let doc_opt = self.state.lock().unwrap().settings_ui_doc.clone();
        if let Some(doc) = doc_opt {
            let _ = tx.try_send(mioclip_app::backend::UiStreamEvent::Envelope(Box::new(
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
        let _ = tx.try_send(mioclip_app::backend::UiStreamEvent::Done);
        rx
    }

    fn dispatch_extension_settings_event(
        &self,
        _ext_id: &str,
        session_id: u64,
        view_id: mioclip_exec::ui::ViewId,
        generation: u64,
        event: mioclip_exec::ui::UiEventPayload,
    ) -> async_channel::Receiver<mioclip_app::backend::UiStreamEvent> {
        self.state
            .lock()
            .unwrap()
            .settings_ui_events
            .push(event.action.unwrap_or_default());
        let (tx, rx) = async_channel::bounded(4);
        let _ = tx.try_send(mioclip_app::backend::UiStreamEvent::Envelope(Box::new(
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
        let _ = tx.try_send(mioclip_app::backend::UiStreamEvent::Done);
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

    fn has_previous_diagnostic_log(&self) -> bool {
        let Some(path) = self.state.lock().unwrap().diag_log_path.clone() else {
            return false;
        };
        let prev = mioclip_core::diag_log::previous_log_path(&path);
        prev.metadata().is_ok_and(|m| m.len() > 0)
    }

    fn read_previous_diagnostic_log(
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
        let prev = mioclip_core::diag_log::previous_log_path(&path);
        mioclip_core::diag_log::read_log_tail(&prev, max_bytes, min_level, scope, query).inspect(
            |_| {
                self.state.lock().unwrap().diag_read_count += 1;
            },
        )
    }

    fn clear_previous_diagnostic_log(&self) -> Result<(), String> {
        if let Some(path) = self.state.lock().unwrap().diag_log_path.clone() {
            let prev = mioclip_core::diag_log::previous_log_path(&path);
            mioclip_core::diag_log::clear_log_file(&prev);
        }
        Ok(())
    }

    fn run_extension_command(&self, ext_id: &str, command_id: &str, target_hwnd: isize) -> bool {
        self.state
            .lock()
            .unwrap()
            .opened_standalone_exts
            .push((format!("{ext_id}#{command_id}"), target_hwnd));
        true
    }
}

pub(crate) struct MockUpdateDriver {
    pub(crate) available: Mutex<Option<AppUpdateInfo>>,
    pub(crate) installed: AtomicBool,
}

impl MockUpdateDriver {
    pub(crate) fn with_update(ver: &str) -> Arc<Self> {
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
            nsh_version: "0.11.1".into(),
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

pub(crate) fn start_app_with(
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
