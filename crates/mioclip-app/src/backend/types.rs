//! Serializable DTO types shared between the MioClip backend and NSH UI.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceItem {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenChoice {
    pub token: String,
    pub label: String,
    #[serde(default)]
    pub hint: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSubField {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub placeholder: Option<String>,
    pub kind: String,
    #[serde(default)]
    pub choices: Option<Vec<ChoiceItem>>,
    #[serde(default)]
    pub filters: Option<Vec<String>>,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub fallback_field: Option<String>,
    #[serde(default)]
    pub integer: bool,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub tokens: Option<Vec<TokenChoice>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionField {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub hint: Option<String>,
    pub kind: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub choices: Option<Vec<ChoiceItem>>,
    #[serde(default)]
    pub filters: Option<Vec<String>>,
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub integer: bool,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub tokens: Option<Vec<TokenChoice>>,
    #[serde(default)]
    pub item_label: Option<String>,
    #[serde(default)]
    pub list_fields: Option<Vec<ListSubField>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionAppFilterView {
    pub mode: String,
    pub apps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionCommandItem {
    pub id: String,
    pub title: String,
    pub mode: String,
    #[serde(default)]
    pub icon: Option<String>,
    pub hotkey: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsLayoutItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub extension_id: String,
    #[serde(default)]
    pub extension_name: String,
    #[serde(default)]
    pub command_id: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub custom_icon: Option<String>,
    #[serde(default)]
    pub default_icon: Option<String>,
    #[serde(default)]
    pub hotkey: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub folder: bool,
    #[serde(default)]
    pub separator: bool,
    #[serde(default)]
    pub folder_items: Vec<String>,
    #[serde(default)]
    pub parent_folder: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionItem {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub online: bool,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub separator: bool,
    #[serde(default)]
    pub folder: bool,
    #[serde(default)]
    pub folder_items: Vec<String>,
    #[serde(default)]
    pub parent_folder: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub custom_icon: Option<String>,
    #[serde(default)]
    pub default_icon: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub fields: Vec<ExtensionField>,
    #[serde(default)]
    pub has_settings_ui: bool,
    #[serde(default)]
    pub commands: Vec<ExtensionCommandItem>,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub entitlements: Vec<String>,
    #[serde(default)]
    pub position_mode: Option<String>,
    #[serde(default)]
    pub default_position_mode: Option<String>,
    #[serde(default)]
    pub lock_position_mode: bool,
    #[serde(default)]
    pub app_filter: Option<ExtensionAppFilterView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuEntry {
    pub id: u32,
    pub title: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub separator: bool,
    #[serde(default)]
    pub deferred_wait: bool,
    #[serde(default)]
    pub primary_action: bool,
    #[serde(default)]
    pub children: Vec<MenuEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionOffer {
    pub title: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub separator: bool,
    #[serde(default)]
    pub deferred_wait: bool,
    #[serde(default)]
    pub has_submenu: bool,
    #[serde(default)]
    pub primary_action: bool,
    #[serde(default)]
    pub submenu: Vec<MenuEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRuleItem {
    pub pattern: String,
    pub mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsBarRuleItem {
    pub pattern: String,
    pub policy: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleItemView {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub kind: String,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    pub status: String,
    #[serde(default)]
    pub compat_reason: Option<String>,
    #[serde(default)]
    pub required_version: Option<String>,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleSubscriptionView {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub is_local: bool,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub last_synced_ms: Option<u64>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_error_code: Option<String>,
    #[serde(default)]
    pub active_count: usize,
    #[serde(default)]
    pub total_count: usize,
    #[serde(default)]
    pub incompatible_count: usize,
    #[serde(default)]
    pub rules: Vec<RuleItemView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayStats {
    #[serde(default)]
    pub popups: u64,
    #[serde(default)]
    pub runs: u64,
    #[serde(default)]
    pub extensions: HashMap<String, u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageBucket {
    pub label: String,
    pub tooltip: String,
    #[serde(default)]
    pub popups: u64,
    #[serde(default)]
    pub runs: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTriggers {
    #[serde(default)]
    pub sel: u64,
    #[serde(default)]
    pub hold: u64,
    #[serde(default)]
    pub key: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReport {
    #[serde(default)]
    pub range: String,
    #[serde(default)]
    pub days_span: u64,
    #[serde(default)]
    pub active_days: u64,
    #[serde(default)]
    pub stored_days: usize,
    #[serde(default)]
    pub popups: u64,
    #[serde(default)]
    pub runs: u64,
    #[serde(default)]
    pub triggers: UsageTriggers,
    #[serde(default)]
    pub buckets: Vec<UsageBucket>,
    #[serde(default)]
    pub extensions: HashMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    #[serde(default)]
    pub language: u8,
    #[serde(default)]
    pub language_code: Option<String>,
    #[serde(default)]
    pub appearance: u8,
    #[serde(default = "default_click_feedback")]
    pub click_feedback: u8,
    #[serde(default = "default_tooltip_speed")]
    pub tooltip_speed: u8,
    #[serde(default)]
    pub submenu_layout: u8,
    #[serde(default = "default_bar_size")]
    pub bar_size: u8,
    #[serde(default = "default_bar_size")]
    pub tools_bar_size: u8,
    #[serde(default)]
    pub bar_max_items: u32,
    #[serde(default)]
    pub ui_scale: u8,
    #[serde(default)]
    pub cloud_provider: u8,
    #[serde(default)]
    pub offset: i32,
    #[serde(default)]
    pub offset_x: i32,
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
    #[serde(default = "default_update_priority")]
    pub update_priority: String,
    #[serde(default)]
    pub shortcut_enabled: bool,
    #[serde(default)]
    pub tools_hotkey: String,
    #[serde(default)]
    pub tools_shortcut_enabled: bool,
    #[serde(default = "default_tools_extra_trigger")]
    pub tools_extra_trigger: u8,
    #[serde(default = "default_tools_middle_hold_sensitivity")]
    pub tools_middle_hold_sensitivity: u8,
    #[serde(default)]
    pub onboarding_version: u32,
    #[serde(default)]
    pub clipboard_hotkey: String,
    #[serde(default)]
    pub clipboard_shortcut_enabled: bool,
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default = "default_material")]
    pub material: String,
    #[serde(default)]
    pub silent_start: bool,
    #[serde(default)]
    pub hide_tray_icon: bool,
    #[serde(default = "default_true")]
    pub check_ext_updates_on_startup: bool,
    #[serde(default)]
    pub verbose_diag_log: bool,
    #[serde(default)]
    pub command_hotkeys: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub hold: bool,
    #[serde(default)]
    pub fallback: bool,
    #[serde(default = "default_delay")]
    pub delay: u32,
    #[serde(default)]
    pub extensions: Vec<ExtensionItem>,
    #[serde(default)]
    pub tools_items: Vec<ToolsLayoutItem>,
    #[serde(default)]
    pub preview: Option<Vec<ActionOffer>>,
    #[serde(default)]
    pub apps: Vec<AppRuleItem>,
    #[serde(default)]
    pub tools_rules: Vec<ToolsBarRuleItem>,
    #[serde(default)]
    pub sites: Vec<String>,
    #[serde(default)]
    pub subscriptions: Vec<RuleSubscriptionView>,
    #[serde(default)]
    pub active_rule_count: Option<usize>,
    #[serde(default)]
    pub today_stats: Option<TodayStats>,
    #[serde(default)]
    pub can_undo_layout: bool,
    #[serde(default)]
    pub can_redo_layout: bool,
    #[serde(default)]
    pub store_sources: Vec<mioclip_runtime::settings::StoreSourceConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionSourceFile {
    pub name: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionSourceView {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub snippet: Option<String>,
    #[serde(default)]
    pub files: Vec<ExtensionSourceFile>,
}

fn default_click_feedback() -> u8 {
    1
}
fn default_tooltip_speed() -> u8 {
    3
}
fn default_bar_size() -> u8 {
    1
}
fn default_hotkey() -> String {
    "Ctrl+Alt+Q".to_owned()
}
fn default_tools_extra_trigger() -> u8 {
    1
}
fn default_tools_middle_hold_sensitivity() -> u8 {
    1
}
fn default_update_priority() -> String {
    "mirror".to_owned()
}
fn default_accent() -> String {
    "blue".to_owned()
}
fn default_material() -> String {
    "window".to_owned()
}
fn default_delay() -> u32 {
    500
}

impl Default for AppSnapshot {
    fn default() -> Self {
        Self {
            language: 0,
            language_code: None,
            appearance: 0,
            click_feedback: 1,
            tooltip_speed: 3,
            submenu_layout: 0,
            bar_size: 1,
            tools_bar_size: 1,
            bar_max_items: 0,
            ui_scale: 0,
            cloud_provider: 0,
            offset: 0,
            offset_x: 0,
            hotkey: default_hotkey(),
            update_priority: default_update_priority(),
            shortcut_enabled: false,
            tools_hotkey: String::new(),
            tools_shortcut_enabled: false,
            tools_extra_trigger: default_tools_extra_trigger(),
            tools_middle_hold_sensitivity: default_tools_middle_hold_sensitivity(),
            onboarding_version: 0,
            clipboard_hotkey: String::new(),
            clipboard_shortcut_enabled: false,
            accent: default_accent(),
            material: default_material(),
            silent_start: false,
            hide_tray_icon: false,
            check_ext_updates_on_startup: true,
            verbose_diag_log: false,
            command_hotkeys: std::collections::HashMap::new(),
            auto: false,
            hold: false,
            fallback: true,
            delay: 500,
            extensions: Vec::new(),
            tools_items: Vec::new(),
            preview: None,
            apps: Vec::new(),
            tools_rules: Vec::new(),
            sites: Vec::new(),
            subscriptions: Vec::new(),
            active_rule_count: Some(0),
            today_stats: Some(TodayStats::default()),
            can_undo_layout: false,
            can_redo_layout: false,
            store_sources: Vec::new(),
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BarPayload {
    pub x: f64,
    pub y: f64,
    pub rev: u32,
    #[serde(default)]
    pub place: Option<String>,
    #[serde(default)]
    pub labels: Vec<ActionOffer>,
    #[serde(default)]
    pub is_tools_bar: bool,
    #[serde(default)]
    pub work_area: Option<[f32; 4]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultPayload {
    pub x: f64,
    pub y: f64,
    pub rev: u32,
    #[serde(default)]
    pub place: Option<String>,
    pub text: String,
    #[serde(default = "default_true")]
    pub ok: bool,
    #[serde(default)]
    pub pastable: bool,
    #[serde(default)]
    pub large: bool,
    #[serde(default)]
    pub preview: bool,
    #[serde(default)]
    pub image_svg: Option<String>,
    #[serde(default)]
    pub image_data_uri: Option<String>,
    #[serde(default)]
    pub image_file_path: Option<String>,
    #[serde(default)]
    pub image_width: Option<u16>,
    #[serde(default)]
    pub image_height: Option<u16>,
    #[serde(default)]
    pub bubble_id: u64,
    #[serde(default)]
    pub window: mioclip_exec::BubbleWindowOpts,
    #[serde(default, alias = "card")]
    pub ui_doc: Option<mioclip_exec::ui::UiDoc>,
    #[serde(default)]
    pub work_area: Option<[f32; 4]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPreview {
    pub ticket: String,
    pub name: String,
    pub id: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub previous: Option<String>,
    #[serde(default)]
    pub existing: bool,
    #[serde(default)]
    pub actions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchUpdateItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub previous: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFailedItem {
    pub id: String,
    pub name: String,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchUpdatePreview {
    pub ticket: String,
    #[serde(default)]
    pub checked: usize,
    #[serde(default)]
    pub up_to_date: usize,
    #[serde(default)]
    pub updates: Vec<BatchUpdateItem>,
    #[serde(default)]
    pub failed: Vec<BatchFailedItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchUpdateResult {
    #[serde(default)]
    pub updated: usize,
    #[serde(default)]
    pub failed: Vec<BatchFailedItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubProbePreview {
    #[serde(flatten)]
    pub subscription: RuleSubscriptionView,
    pub ticket: String,
    #[serde(default)]
    pub existing: bool,
    #[serde(default)]
    pub previous_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    #[serde(default)]
    pub changed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
    pub bytes: u64,
    pub created_at: String,
    pub includes_secrets: bool,
    pub extension_count: usize,
    pub rule_count: usize,
    pub subscription_count: usize,
    #[serde(default)]
    pub saved_path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPreview {
    pub source: String,
    pub app_version: String,
    pub created_at: String,
    #[serde(default)]
    pub device_name: String,
    pub includes_secrets: bool,
    pub extension_count: usize,
    pub rule_count: usize,
    pub subscription_count: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupRestoreReport {
    pub extension_count: usize,
    pub rule_count: usize,
    pub subscription_count: usize,
    pub includes_secrets: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebDavPublicConfig {
    pub server_url: String,
    pub remote_dir: String,
    pub username: String,
    pub has_password: bool,
    pub include_secrets: bool,
    pub last_synced_at_ms: u64,
    #[serde(default)]
    pub last_remote_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct S3PublicConfig {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key_id: String,
    pub has_secret_key: bool,
    pub path_style: bool,
    pub include_secrets: bool,
    pub last_synced_at_ms: u64,
    #[serde(default)]
    pub last_remote_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSyncPublicConfig {
    pub active_provider: String,
    pub webdav: WebDavPublicConfig,
    pub s3: S3PublicConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCloudSyncInput {
    pub active_provider: String,
    pub webdav_server_url: String,
    pub webdav_remote_dir: String,
    pub webdav_username: String,
    pub webdav_password: String,
    pub webdav_include_secrets: bool,
    pub s3_endpoint: String,
    pub s3_region: String,
    pub s3_bucket: String,
    pub s3_prefix: String,
    pub s3_access_key_id: String,
    pub s3_secret_access_key: String,
    pub s3_path_style: bool,
    pub s3_include_secrets: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudTestReport {
    pub ok: bool,
    pub provider: String,
    pub remote_exists: bool,
    #[serde(default)]
    pub remote_bytes: Option<u64>,
    pub target_url: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudUploadReport {
    pub provider: String,
    pub remote_url: String,
    pub summary: BackupSummary,
    pub synced_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreExtensionItem {
    pub id: String,
    #[serde(default)]
    pub folder_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub name_zh: String,
    #[serde(default)]
    pub name_en: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub description_zh: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub min_app_version: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub author_url: Option<String>,
    #[serde(default)]
    pub featured: bool,
    #[serde(default)]
    pub featured_order: Option<usize>,
    #[serde(default)]
    pub r#type: String,
    #[serde(default)]
    pub has_options: bool,
    #[serde(default)]
    pub has_commands: bool,
    pub download_url: String,
    #[serde(default)]
    pub source_id: String,
    #[serde(default)]
    pub source_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreSourceStatus {
    pub id: String,
    pub name: String,
    pub url: String,
    pub enabled: bool,
    pub builtin: bool,
    pub item_count: usize,
    pub from_cache: bool,
    pub stale: bool,
    pub fetched_at_unix: u64,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreCatalog {
    pub extensions: Vec<StoreExtensionItem>,
    #[serde(default)]
    pub sources: Vec<StoreSourceStatus>,
    pub from_cache: bool,
    #[serde(default)]
    pub stale: bool,
    pub fetched_at_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreSourceProbeResult {
    pub item_count: usize,
    #[serde(default)]
    pub suggested_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreInstallResult {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    pub updated: bool,
}
