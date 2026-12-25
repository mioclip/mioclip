//! Pure Rust backend owning selection capture, action execution, settings, stats, and subscriptions.

pub mod backup;
pub mod extensions;
pub mod iconify;
pub mod install;
pub mod protocol;
pub mod stats;
pub mod store;
pub mod sub_bridge;

#[cfg(any(windows, test))]
mod screens;
mod types;

pub use types::*;

use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    future::Future,
    io::{self, Write},
    path::PathBuf,
    pin::Pin,
    sync::{Arc, LazyLock, Mutex, Once, atomic::Ordering},
};

use mioclip_core::{AppCaptureMode, AppRule, Place, manifest::CompiledRules, win};
use mioclip_runtime::{
    action_runner,
    capture::{self, Message, Shared},
    catalog,
    settings::{self, Settings},
    subscriptions::SubscriptionManager,
    types::*,
};
use nsh_core::prelude::blocking;
use serde_json::json;
#[cfg(windows)]
use windows::Win32::UI::{
    HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
    WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId},
};

pub type LocalBoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// Abstract controller interface separating UI logic from Win32 hooks and filesystem/network state.
pub trait AppBackend: Send + Sync + 'static {
    fn snapshot(&self) -> AppSnapshot;
    fn change(&self, key: &str, value: &str, enabled: bool) -> String;
    fn trigger(&self) -> bool;
    fn poll(&self) -> String;
    fn dismiss(&self);
    /// Close the transient selection bar without cancelling an active streaming result/card.
    fn dismiss_bar_keep_stream(&self, bubble_id: u64) {
        let _ = bubble_id;
        self.dismiss();
    }
    /// Cancel an active card/panel stream and discard its queued patches.
    fn cancel_card_stream(&self, _bubble_id: u64) {}
    /// Abort the currently running async action, if any.
    fn cancel_running(&self) {}
    /// Current mouse cursor position in the active toolbar's logical DIP space.
    /// Returns `None` in headless tests or unsupported platforms.
    fn cursor_pos_dip(&self) -> Option<(f32, f32)> {
        None
    }
    /// Position the native floating action bar window (used on Linux X11 where GTK 4 lacks window positioning).
    fn position_overlay(&self, _x: f32, _y: f32, _w: f32, _h: f32) {}
    /// Publish the visible bounding box `[left, top, right, bottom]` (in DIP) of the floating
    /// overlay window so clicks in transparent padding pass through and dismiss the bar.
    fn set_overlay_visual_rect(&self, _rect: Option<[f32; 4]>) {}
    /// Whether macOS Accessibility permission is currently missing (always `false` off macOS).
    fn needs_accessibility_permission(&self) -> bool {
        false
    }
    /// Open OS Accessibility settings (and prompt the system trust dialog on macOS).
    fn open_accessibility_settings(&self) -> bool {
        false
    }
    /// Read manifest and text script files for an extension bundle.
    fn extension_source(&self, _id: &str) -> Result<ExtensionSourceView, String> {
        Err("不支持查看源码".into())
    }
    /// Open a specific non-builtin extension's directory in the OS file manager.
    fn open_extension_folder(&self, _id: &str) -> Result<(), String> {
        Err("不支持打开扩展目录".into())
    }
    /// Path to the active bounded diagnostic log file.
    fn diagnostic_log_path(&self) -> String {
        String::new()
    }
    /// Read a filtered tail window of the diagnostic log file.
    fn read_diagnostic_log(
        &self,
        _max_bytes: usize,
        _min_level: Option<&str>,
        _scope: Option<&str>,
        _query: Option<&str>,
    ) -> Result<mioclip_core::diag_log::DiagnosticLogPage, String> {
        Ok(mioclip_core::diag_log::DiagnosticLogPage {
            path: String::new(),
            total_bytes: 0,
            loaded_bytes: 0,
            start_offset: 0,
            has_more: false,
            truncated_by_line_cap: false,
            lines: Vec::new(),
        })
    }
    /// Clear the diagnostic log file cleanly (closing open handles first).
    fn clear_diagnostic_log(&self) -> Result<(), String> {
        Ok(())
    }
    /// Monotonic revision counter bumped whenever the diagnostic log changes.
    fn diagnostic_log_revision(&self) -> u64 {
        mioclip_core::diag_log::log_revision()
    }
    /// Open the diagnostic log file (or its parent folder) with the system handler.
    fn open_diagnostic_log(&self) -> Result<(), String> {
        Ok(())
    }
    /// Statelessly dispatches a declarative card UI event back into its owning extension.
    fn dispatch_card_event(
        &self,
        _bubble_id: u64,
        _view_id: mioclip_exec::ui::ViewId,
        _generation: u64,
        _source_key: Option<String>,
        _event: mioclip_exec::card::CardEventPayload,
    ) -> async_channel::Receiver<CardStreamEvent> {
        let (_tx, rx) = async_channel::bounded(1);
        rx
    }
    /// Statelessly opens an extension's custom declarative settings UI (`exports.settingsUI`).
    fn open_extension_settings_ui(
        &self,
        _ext_id: &str,
        _session_id: u64,
    ) -> async_channel::Receiver<CardStreamEvent> {
        let (_tx, rx) = async_channel::bounded(1);
        rx
    }
    /// Statelessly dispatches an interaction event to an extension's custom settings UI.
    fn dispatch_extension_settings_event(
        &self,
        _ext_id: &str,
        _session_id: u64,
        _view_id: mioclip_exec::ui::ViewId,
        _generation: u64,
        _event: mioclip_exec::card::CardEventPayload,
    ) -> async_channel::Receiver<CardStreamEvent> {
        let (_tx, rx) = async_channel::bounded(1);
        rx
    }
    /// Drains one queued typed `UiEnvelope` from the bounded live channel (non-blocking).
    fn take_next_ui_envelope(&self) -> Option<mioclip_exec::ui::UiEnvelope> {
        None
    }
    /// Speaks `text` via the OS native TTS engine (toggle off if already playing same clip).
    fn speak_text(&self, _text: &str, _lang: Option<&str>) -> Result<(), String> {
        Ok(())
    }
    /// Downloads and plays an online audio clip (`http`/`https`).
    fn play_audio_url(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }
    /// Opens an external URL in the default browser.
    fn open_external_url(&self, _url: &str) -> bool {
        true
    }
    /// Marks a detached/pinned card bubble as alive or closed so live windows are never LRU-evicted.
    fn set_card_pinned_alive(&self, _bubble_id: u64, _alive: bool) {}
    /// Returns the owning extension ID for an active declarative card bubble.
    fn card_extension_id(&self, _bubble_id: u64) -> Option<String> {
        None
    }
    /// Returns the last saved visual `(x, y, w?, h?)` DIP bounds for a remembered panel window.
    fn remembered_window_bounds(
        &self,
        _bubble_id: u64,
        _slot_key: &str,
    ) -> Option<RememberedWindowBounds> {
        None
    }
    /// Persists the visual `(x, y, w?, h?)` DIP bounds for a remembered panel window locally.
    fn save_remembered_window_bounds(
        &self,
        _bubble_id: u64,
        _slot_key: &str,
        _bounds: RememberedWindowBounds,
    ) {
    }
    /// Returns the last saved visual top-left `(x, y)` DIP coordinates for a remembered panel window.
    fn remembered_window_pos(&self, bubble_id: u64, slot_key: &str) -> Option<(f32, f32)> {
        self.remembered_window_bounds(bubble_id, slot_key)
            .map(|b| (b.x, b.y))
    }
    /// Persists the visual top-left `(x, y)` DIP coordinates for a remembered panel window locally.
    fn save_remembered_window_pos(&self, bubble_id: u64, slot_key: &str, x: f32, y: f32) {
        self.save_remembered_window_bounds(
            bubble_id,
            slot_key,
            RememberedWindowBounds {
                x,
                y,
                w: None,
                h: None,
            },
        );
    }
    /// Duplicate a non-builtin extension bundle with a new identifier.
    fn duplicate_extension(&self, _id: &str) -> Result<String, String> {
        Err("不支持复制扩展".into())
    }
    fn copy_text(&self, text: &str) -> bool {
        let _ = text;
        true
    }
    fn copy_image(
        &self,
        svg: Option<&str>,
        data_uri: Option<&str>,
        file_path: Option<&str>,
        size: Option<(f32, f32)>,
    ) -> bool {
        let _ = (svg, data_uri, file_path, size);
        false
    }
    fn paste_text(&self, text: &str) -> bool {
        let _ = text;
        true
    }
    fn run(&self, revision: u32, index: u32) -> String;
    fn run_async(&self, revision: u32, index: u32) -> LocalBoxFuture<'static, String> {
        let outcome = self.run(revision, index);
        Box::pin(async move { outcome })
    }
    fn wait_event(&self) -> LocalBoxFuture<'static, Result<String, String>>;
    fn open_folder(&self) -> bool;
    fn running_apps(&self, all: bool) -> Vec<String>;
    fn take_launch_args(&self) -> Vec<String>;
    fn trim_memory(&self);
    fn usage_stats(&self, range: &str) -> UsageReport;
    fn pick_file_path(&self, filters: String) -> LocalBoxFuture<'static, String>;
    fn prepare_install(
        &self,
        kind: String,
        value: String,
    ) -> LocalBoxFuture<'static, Result<InstallPreview, String>>;
    fn finish_install(
        &self,
        ticket: String,
        confirm: bool,
    ) -> LocalBoxFuture<'static, Result<(), String>>;
    fn prepare_update_all(&self) -> LocalBoxFuture<'static, Result<BatchUpdatePreview, String>>;
    fn finish_update_all(
        &self,
        ticket: String,
        confirm: bool,
        selected_ids: Vec<String>,
    ) -> LocalBoxFuture<'static, Result<BatchUpdateResult, String>>;
    fn uninstall_extension(&self, id: String) -> LocalBoxFuture<'static, Result<(), String>>;
    fn fetch_store_catalog(
        &self,
        force: bool,
    ) -> LocalBoxFuture<'static, Result<StoreCatalog, String>> {
        let _ = force;
        Box::pin(async { Ok(StoreCatalog::default()) })
    }
    fn save_store_source(
        &self,
        _id: Option<String>,
        _name: String,
        _url: String,
        _enabled: Option<bool>,
    ) -> Result<String, String> {
        Err("不支持管理商店源".into())
    }
    fn toggle_store_source(&self, _id: String, _enabled: bool) -> Result<(), String> {
        Ok(())
    }
    fn delete_store_source(&self, _id: String) -> Result<(), String> {
        Ok(())
    }
    fn probe_store_source(
        &self,
        _url: String,
    ) -> LocalBoxFuture<'static, Result<StoreSourceProbeResult, String>> {
        Box::pin(async {
            Ok(StoreSourceProbeResult {
                item_count: 0,
                suggested_name: None,
            })
        })
    }
    fn install_store_extension(
        &self,
        download_url: String,
        expected_id: String,
    ) -> LocalBoxFuture<'static, Result<StoreInstallResult, String>> {
        let _ = (download_url, expected_id);
        Box::pin(async { Err("Not supported".into()) })
    }
    fn probe_subscription(
        &self,
        kind: String,
        value: String,
    ) -> LocalBoxFuture<'static, Result<SubProbePreview, String>>;
    fn confirm_subscription(&self, ticket: String, selected_json: String, confirm: bool) -> String;
    fn sync_subscriptions(
        &self,
        id: String,
        force: bool,
    ) -> LocalBoxFuture<'static, Result<SyncResult, String>>;
    fn mutate_subscription(
        &self,
        action: String,
        id: String,
        value: String,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<(), String>>;
    fn pick_save_backup_path(&self, default_name: String) -> LocalBoxFuture<'static, String> {
        let _ = default_name;
        Box::pin(async { String::new() })
    }
    fn export_local_backup(
        &self,
        path: String,
        include_secrets: bool,
    ) -> LocalBoxFuture<'static, Result<BackupSummary, String>> {
        let _ = (path, include_secrets);
        Box::pin(async { Err("Not supported".into()) })
    }
    fn inspect_local_backup(
        &self,
        path: String,
    ) -> LocalBoxFuture<'static, Result<BackupPreview, String>> {
        let _ = path;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn restore_local_backup(
        &self,
        path: String,
    ) -> LocalBoxFuture<'static, Result<BackupRestoreReport, String>> {
        let _ = path;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn load_cloud_sync_config(&self) -> CloudSyncPublicConfig {
        CloudSyncPublicConfig {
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
        }
    }
    fn save_cloud_sync_config(
        &self,
        input: SaveCloudSyncInput,
    ) -> LocalBoxFuture<'static, Result<CloudSyncPublicConfig, String>> {
        let _ = input;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn test_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<CloudTestReport, String>> {
        let _ = provider;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn upload_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<CloudUploadReport, String>> {
        let _ = provider;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn inspect_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<BackupPreview, String>> {
        let _ = provider;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn restore_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<BackupRestoreReport, String>> {
        let _ = provider;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn clear_cloud_sync(&self, provider: String) -> LocalBoxFuture<'static, Result<(), String>> {
        let _ = provider;
        Box::pin(async { Err("Not supported".into()) })
    }
    fn open_data_dir(&self) -> Result<(), String> {
        Ok(())
    }
    fn extension_data_bytes(&self, id: &str) -> u64 {
        let _ = id;
        0
    }
    fn clear_extension_data(&self, id: &str) -> Result<u64, String> {
        let _ = id;
        Ok(0)
    }
}

pub(crate) type PopupAnchor = (f64, f64, &'static str, isize, Option<[f32; 4]>);
pub(crate) type BarFrame = (Vec<LiveButton>, Vec<serde_json::Value>);

pub(crate) enum PreparedAction {
    RunJob {
        job: mioclip_runtime::types::Job,
        modifiers: mioclip_ext::keycombo::Modifiers,
        stay: bool,
        needs_deferred_wait: bool,
        anchor: Option<PopupAnchor>,
        prev_view: BarFrame,
        parent_index: usize,
    },
    RunModule {
        target: Box<mioclip_runtime::types::ModuleLiveTarget>,
        full_text: String,
        matched: String,
        html: Option<String>,
        can_paste: bool,
        can_cut: bool,
        process: String,
        policy: mioclip_core::manifest::ProcessActionPolicy,
        modifiers: mioclip_ext::keycombo::Modifiers,
        stay: bool,
        anchor: Option<PopupAnchor>,
        prev_view: BarFrame,
        parent_index: usize,
    },
    InstallSnippet,
}

#[derive(Clone)]
pub(crate) struct LayoutSnapshot {
    order: Vec<String>,
    folders: Vec<settings::ExtensionFolder>,
    disabled: Vec<String>,
}

impl LayoutSnapshot {
    fn from_prefs(prefs: &Settings) -> Self {
        Self {
            order: prefs.extension_order.clone(),
            folders: prefs.extension_folders.clone(),
            disabled: prefs.disabled_extensions.clone(),
        }
    }

    fn apply_to(&self, prefs: &mut Settings) {
        prefs.extension_order = self.order.clone();
        prefs.extension_folders = self.folders.clone();
        prefs.disabled_extensions = self.disabled.clone();
    }
}

/// Persisted position and optional size for movable/resizable panel windows.
/// Backward-compatible with legacy `[x, y]` JSON arrays in `window_positions.json`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct RememberedWindowBounds {
    pub x: f32,
    pub y: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f32>,
}

impl<'de> serde::Deserialize<'de> for RememberedWindowBounds {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Pair(f32, f32),
            Obj {
                x: f32,
                y: f32,
                #[serde(default)]
                w: Option<f32>,
                #[serde(default)]
                h: Option<f32>,
            },
        }
        match Repr::deserialize(deserializer)? {
            Repr::Pair(x, y) => Ok(Self {
                x,
                y,
                w: None,
                h: None,
            }),
            Repr::Obj { x, y, w, h } => Ok(Self { x, y, w, h }),
        }
    }
}

/// Streamed update emitted while handling a declarative UI event (`onUIAction`).
#[derive(Debug, Clone)]
pub enum CardStreamEvent {
    Envelope(Box<mioclip_exec::ui::UiEnvelope>),
    Error(String),
    Done,
}

const MAX_PENDING_UI_ENVELOPES: usize = 256;
const MAX_PENDING_UI_BYTES: usize = 4 * 1024 * 1024;
static UI_QUEUE_CV: std::sync::LazyLock<std::sync::Condvar> =
    std::sync::LazyLock::new(std::sync::Condvar::new);

pub(crate) struct Model {
    pub(crate) prefs: Settings,
    pub(crate) subs: SubscriptionManager,
    pub(crate) compiled_rules: Arc<CompiledRules>,
    pub(crate) shared: Arc<Shared>,
    pub(crate) stats: stats::UsageStats,
    pub(crate) entries: Vec<mioclip_ext::registry::ExtensionEntry>,
    pub(crate) actions: Arc<Vec<Offer>>,
    pub(crate) options: Arc<HashMap<String, String>>,
    pub(crate) buttons: Vec<LiveButton>,
    pub(crate) button_roots: Vec<usize>,
    pub(crate) current_labels: Vec<serde_json::Value>,
    pub(crate) source: isize,
    pub(crate) last_anchor: Option<PopupAnchor>,
    pub(crate) last_scale: f64,
    pub(crate) active_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub(crate) next_bubble_id: u64,
    pub(crate) next_exec_id: u64,
    pub(crate) card_contexts: Vec<(u64, action_runner::CardExecContext)>,
    pub(crate) card_cancels: HashMap<u64, Arc<std::sync::atomic::AtomicBool>>,
    pub(crate) settings_sessions: HashMap<u64, String>,
    pub(crate) pinned_card_ids: std::collections::HashSet<u64>,
    pub(crate) window_positions: HashMap<String, RememberedWindowBounds>,
    pub(crate) undo_stack: Vec<LayoutSnapshot>,
    pub(crate) redo_stack: Vec<LayoutSnapshot>,
    pub(crate) event: String,
    pub(crate) pending_ui_envelopes:
        std::collections::VecDeque<(u64, usize, mioclip_exec::ui::UiEnvelope)>,
    pub(crate) pending_ui_bytes: usize,
    pub(crate) revision: u32,
    pub(crate) started: bool,
}

const DEFAULT_DEBUG_FILTER: &str = "mioclip_app=debug,mioclip_runtime=debug,mioclip_core=debug,mioclip_exec=debug,mioclip_ext=info";

struct TeeWriter(Option<Arc<Mutex<File>>>);

impl Write for TeeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = io::stderr().write_all(buf);
        if let Some(file) = &self.0
            && let Ok(mut guard) = file.lock()
        {
            let _ = guard.write_all(buf);
            let _ = guard.flush();
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let _ = io::stderr().flush();
        if let Some(file) = &self.0
            && let Ok(mut guard) = file.lock()
        {
            let _ = guard.flush();
        }
        Ok(())
    }
}

static TRACING_INIT: Once = Once::new();

pub(crate) fn init_tracing() {
    TRACING_INIT.call_once(|| {
        let rust_log = std::env::var("RUST_LOG")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let debug_flag = std::env::var("MIOCLIP_DEBUG")
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
            .is_some_and(|s| !s.is_empty() && s != "0" && s != "false");

        let filter = match rust_log {
            Some(spec) => tracing_subscriber::EnvFilter::try_new(&spec)
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(DEFAULT_DEBUG_FILTER)),
            None if debug_flag => tracing_subscriber::EnvFilter::new(DEFAULT_DEBUG_FILTER),
            None => return,
        };

        let log_path: Option<PathBuf> = settings::local_dir().map(|dir| dir.join("mioclip.log"));
        let file = log_path.as_ref().and_then(|path| {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(path)
                .ok()
                .map(|f| Arc::new(Mutex::new(f)))
        });

        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(move || TeeWriter(file.clone()))
            .try_init();

        tracing::info!(log_file = ?log_path, "MioClip debug tracing initialized");
    });
}

fn sync_extension_language(lang_mode: u8) {
    let code = match lang_mode {
        1 => "zh-cn",
        2 => "en",
        _ if mioclip_core::system_is_chinese() => "zh-cn",
        _ => "en",
    };
    mioclip_ext::set_preferred_language(code);
}

pub(crate) static MODEL: LazyLock<Mutex<Model>> = LazyLock::new(|| {
    init_tracing();
    if let Some(dir) = settings::local_dir() {
        mioclip_core::diag_log::init_for_local_dir(&dir);
    }
    protocol::register_if_packaged();
    let mut prefs = settings::config_path()
        .map(|path| Settings::load(&path).0)
        .unwrap_or_default();
    mioclip_core::diag_log::set_verbose(prefs.verbose_diagnostic_log);
    sync_extension_language(prefs.language);
    let subs = SubscriptionManager::load();
    let compiled_rules = Arc::new(subs.compile(&prefs));
    let shared = Shared::new(
        prefs.auto_trigger,
        prefs.clipboard_fallback,
        prefs.hold_trigger,
        prefs.hold_trigger_ms,
        prefs.app_rules.clone(),
    );
    shared.update_compiled_rules(Arc::clone(&compiled_rules));
    let (entries, actions) = catalog::load_all(&prefs);
    let options = catalog::flatten_options(&entries, &prefs.merged_extension_options());
    let want_hook = prefs.auto_trigger || prefs.hold_trigger;
    let started = want_hook && capture::spawn(shared.clone(), deliver).is_ok();
    if want_hook && !started {
        prefs.auto_trigger = false;
        prefs.hold_trigger = false;
        shared.auto_trigger.store(false, Ordering::Release);
        shared.hold_trigger.store(false, Ordering::Release);
    }
    let stats = stats::UsageStats::load();
    let window_positions = settings::local_dir()
        .map(|d| load_window_positions(&d.join("window_positions.json")))
        .unwrap_or_default();
    Mutex::new(Model {
        prefs,
        subs,
        compiled_rules,
        shared,
        stats,
        entries,
        actions: Arc::new(actions),
        options: Arc::new(options),
        buttons: vec![],
        button_roots: vec![],
        current_labels: vec![],
        source: 0,
        last_anchor: None,
        last_scale: 1.0,
        active_cancel: None,
        next_bubble_id: 0,
        next_exec_id: 1,
        card_contexts: Vec::new(),
        card_cancels: HashMap::new(),
        settings_sessions: HashMap::new(),
        pinned_card_ids: std::collections::HashSet::new(),
        window_positions,
        undo_stack: Vec::new(),
        redo_stack: Vec::new(),
        event: String::new(),
        pending_ui_envelopes: std::collections::VecDeque::new(),
        pending_ui_bytes: 0,
        revision: 0,
        started,
    })
});

fn clear_and_cancel(slot: &mut Option<Arc<std::sync::atomic::AtomicBool>>) {
    if let Some(flag) = slot.take() {
        flag.store(true, Ordering::Release);
    }
}

const MAX_WINDOW_POSITIONS: usize = 128;

fn load_window_positions(path: &std::path::Path) -> HashMap<String, RememberedWindowBounds> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<HashMap<String, RememberedWindowBounds>>(&raw) else {
        return HashMap::new();
    };
    parsed
        .into_iter()
        .filter(|(k, b)| {
            !k.trim().is_empty()
                && b.x.is_finite()
                && b.y.is_finite()
                && b.w.is_none_or(f32::is_finite)
                && b.h.is_none_or(f32::is_finite)
        })
        .take(MAX_WINDOW_POSITIONS)
        .collect()
}

fn save_window_positions(path: &std::path::Path, map: &HashMap<String, RememberedWindowBounds>) {
    let Ok(bytes) = serde_json::to_vec(map) else {
        return;
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_file_name(format!(".window_positions.tmp-{}", std::process::id()));
    if std::fs::write(&tmp, &bytes).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::write(path, &bytes);
    }
}

impl Model {
    pub(crate) fn is_english(&self) -> bool {
        self.prefs.language == 2 || (self.prefs.language == 0 && !mioclip_core::system_is_chinese())
    }

    pub(crate) fn refresh_rules(&mut self) {
        let compiled = Arc::new(self.subs.compile(&self.prefs));
        self.compiled_rules = Arc::clone(&compiled);
        self.shared.update_compiled_rules(compiled);
    }

    pub(crate) fn reload_after_restore(&mut self) {
        let prefs = settings::config_path()
            .map(|path| Settings::load(&path).0)
            .unwrap_or_default();
        sync_extension_language(prefs.language);
        self.subs = SubscriptionManager::load();
        self.shared
            .auto_trigger
            .store(prefs.auto_trigger, Ordering::Release);
        self.shared
            .hold_trigger
            .store(prefs.hold_trigger, Ordering::Release);
        self.shared
            .clipboard_fallback
            .store(prefs.clipboard_fallback, Ordering::Release);
        self.shared
            .hold_ms
            .store(prefs.hold_trigger_ms, Ordering::Release);
        let want_hook = prefs.auto_trigger || prefs.hold_trigger;
        if want_hook && !self.started && capture::spawn(self.shared.clone(), deliver).is_ok() {
            self.started = true;
        }
        if let Ok(mut lock) = self.shared.app_rules.write() {
            *lock = prefs.app_rules.clone();
        }
        let (entries, actions) = catalog::load_all(&prefs);
        self.options = Arc::new(catalog::flatten_options(
            &entries,
            &prefs.merged_extension_options(),
        ));
        self.actions = Arc::new(actions);
        self.entries = entries;
        self.prefs = prefs;
        self.refresh_rules();
        self.dismiss();
        mioclip_core::hook::MouseHook::wake();
    }

    fn dismiss(&mut self) {
        let was_active = self.source != 0 || !self.buttons.is_empty();
        let had_running = self.active_cancel.is_some();
        self.buttons.clear();
        self.button_roots.clear();
        self.current_labels.clear();
        self.source = 0;
        clear_and_cancel(&mut self.active_cancel);
        self.pending_ui_envelopes
            .retain(|(bid, _, _)| *bid != 0 && self.card_cancels.contains_key(bid));
        self.pending_ui_bytes = self.pending_ui_envelopes.iter().map(|(_, b, _)| *b).sum();
        UI_QUEUE_CV.notify_all();
        self.shared.set_bar_hwnd(0);
        #[cfg(target_os = "macos")]
        win::set_overlay_visual_rect(None);
        mioclip_core::hook::MouseHook::set_bar_active(false);
        if was_active || had_running {
            self.event = "hide".into();
            EVENT_WAITER.notify();
        } else {
            self.event.clear();
        }
    }

    fn dismiss_bar_keep_stream(&mut self, bubble_id: u64) {
        self.buttons.clear();
        self.button_roots.clear();
        self.current_labels.clear();
        self.source = 0;
        if bubble_id != 0
            && let Some(flag) = self.active_cancel.take()
        {
            self.card_cancels.entry(bubble_id).or_insert(flag);
        }
        self.shared.set_bar_hwnd(0);
        #[cfg(target_os = "macos")]
        win::set_overlay_visual_rect(None);
        mioclip_core::hook::MouseHook::set_bar_active(false);
    }

    fn cancel_card_stream(&mut self, bubble_id: u64) {
        if bubble_id == 0 {
            return;
        }
        self.settings_sessions.remove(&bubble_id);
        if let Some(flag) = self.card_cancels.remove(&bubble_id) {
            flag.store(true, Ordering::Release);
        }
        self.pending_ui_envelopes
            .retain(|(bid, _, _)| *bid != bubble_id);
        self.pending_ui_bytes = self.pending_ui_envelopes.iter().map(|(_, b, _)| *b).sum();
        UI_QUEUE_CV.notify_all();
    }

    fn take_next_event(&mut self) -> String {
        if !self.event.is_empty() {
            std::mem::take(&mut self.event)
        } else {
            String::new()
        }
    }

    fn pop_next_ui_envelope(&mut self) -> Option<mioclip_exec::ui::UiEnvelope> {
        let (_, bytes, env) = self.pending_ui_envelopes.pop_front()?;
        self.pending_ui_bytes = self.pending_ui_bytes.saturating_sub(bytes);
        UI_QUEUE_CV.notify_all();
        Some(env)
    }

    fn snapshot(&mut self) -> AppSnapshot {
        for raw in self.prefs.extension_icons.values() {
            if let Some((prefix, name)) = iconify::parse_iconify_id(Some(raw)) {
                iconify::prefetch_iconify_icon(&prefix, &name);
            }
        }
        for folder in &self.prefs.extension_folders {
            if let Some((prefix, name)) = iconify::parse_iconify_id(folder.icon.as_deref()) {
                iconify::prefetch_iconify_icon(&prefix, &name);
            }
        }
        for entry in &self.entries {
            if let Some(ext) = &entry.extension {
                if let Some((prefix, name)) = iconify::parse_iconify_id(ext.icon.as_deref()) {
                    iconify::prefetch_iconify_icon(&prefix, &name);
                }
                for action in &ext.actions {
                    if let Some((prefix, name)) = iconify::parse_iconify_id(action.icon.as_deref())
                    {
                        iconify::prefetch_iconify_icon(&prefix, &name);
                    }
                }
            }
        }
        let entries: Vec<ExtensionItem> = self
            .entries
            .iter()
            .map(|e| extensions::describe_item(e, &self.prefs))
            .collect();
        let rules: Vec<AppRuleItem> = self
            .prefs
            .app_rules
            .iter()
            .map(|r| AppRuleItem {
                pattern: r.pattern.clone(),
                mode: r.mode.as_str().to_owned(),
            })
            .collect();
        let subscriptions: Vec<RuleSubscriptionView> = self
            .subs
            .describe_summaries(self.is_english())
            .into_iter()
            .map(|sub| RuleSubscriptionView {
                id: sub.id,
                name: sub.name,
                description: sub.description,
                author: sub.author,
                homepage: sub.homepage,
                version: sub.version,
                url: sub.url,
                is_local: sub.is_local,
                enabled: sub.enabled,
                last_synced_ms: sub.last_synced_ms,
                last_error: sub.last_error,
                last_error_code: sub.last_error_code,
                active_count: sub.active_count,
                total_count: sub.total_count,
                incompatible_count: sub.incompatible_count,
                rules: sub
                    .rules
                    .into_iter()
                    .map(|r| RuleItemView {
                        id: r.id,
                        name: r.name,
                        description: r.description,
                        kind: r.kind,
                        mode: r.mode,
                        enabled: r.enabled,
                        status: r.status,
                        compat_reason: r.compat_reason,
                        required_version: r.required_version,
                        summary: r.summary,
                    })
                    .collect(),
            })
            .collect();
        let mut preview: Vec<ActionOffer> = Vec::new();
        let mut separator = false;
        let mut next_preview_id = 1_u32;
        for offer in self.actions.iter() {
            if offer.is_separator {
                separator = !preview.is_empty();
                continue;
            }
            for (resolved, submenu) in preview_resolve_offers(offer, &mut next_preview_id, 0) {
                preview.push(offer_action(&resolved, separator, false, submenu));
                separator = false;
            }
        }
        let today_stats = self.stats.today_summary_typed(stats::LocalNow::now());
        AppSnapshot {
            language: self.prefs.language,
            appearance: self.prefs.theme,
            click_feedback: self.prefs.click_feedback.as_u8(),
            tooltip_speed: self.prefs.tooltip_speed.as_u8(),
            bar_size: self.prefs.bar_size.as_u8(),
            bar_max_items: self.prefs.bar_max_items,
            ui_scale: self.prefs.ui_scale.as_u8(),
            cloud_provider: self.prefs.cloud_provider.as_u8(),
            verbose_diag_log: self.prefs.verbose_diagnostic_log,
            offset: self.prefs.bar_offset,
            offset_x: self.prefs.bar_offset_x,
            hotkey: self.prefs.hotkey.clone(),
            update_priority: self
                .prefs
                .extra
                .get("update priority")
                .and_then(|v| v.as_str())
                .filter(|s| *s == "official")
                .unwrap_or("mirror")
                .to_owned(),
            shortcut_enabled: self
                .prefs
                .extra
                .get("shortcut enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            accent: self
                .prefs
                .extra
                .get("accent")
                .and_then(|v| v.as_str())
                .unwrap_or("blue")
                .to_owned(),
            material: self
                .prefs
                .extra
                .get("window material")
                .and_then(|v| v.as_str())
                .unwrap_or("window")
                .to_owned(),
            silent_start: self
                .prefs
                .extra
                .get("silent start")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            check_ext_updates_on_startup: self
                .prefs
                .extra
                .get("check extension updates on startup")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            auto: self.prefs.auto_trigger,
            hold: self.prefs.hold_trigger,
            fallback: self.prefs.clipboard_fallback,
            delay: self.prefs.hold_trigger_ms,
            extensions: entries,
            preview: Some(preview),
            apps: rules,
            sites: self.prefs.excluded_urls.clone(),
            subscriptions,
            active_rule_count: Some(self.compiled_rules.active_rule_count()),
            today_stats: Some(today_stats),
            can_undo_layout: !self.undo_stack.is_empty(),
            can_redo_layout: !self.redo_stack.is_empty(),
            store_sources: self.prefs.store_sources.clone(),
        }
    }

    pub(crate) fn change(&mut self, key: &str, value: &str, enabled: bool) -> Result<(), String> {
        let mut next = self.prefs.clone();
        let value = value.trim();
        let is_layout_mutation = matches!(
            key,
            "separator"
                | "reorder"
                | "folderCreate"
                | "folderRename"
                | "folderDelete"
                | "folderItems"
                | "treeMove"
                | "extension"
        );
        let before_layout = is_layout_mutation.then(|| LayoutSnapshot::from_prefs(&self.prefs));
        match key {
            "refresh" => {}
            "undoLayout" => {
                if let Some(prev) = self.undo_stack.pop() {
                    self.redo_stack
                        .push(LayoutSnapshot::from_prefs(&self.prefs));
                    prev.apply_to(&mut next);
                } else {
                    return Ok(());
                }
            }
            "redoLayout" => {
                if let Some(fwd) = self.redo_stack.pop() {
                    self.undo_stack
                        .push(LayoutSnapshot::from_prefs(&self.prefs));
                    fwd.apply_to(&mut next);
                } else {
                    return Ok(());
                }
            }
            "silentStart" => {
                next.extra.insert("silent start".into(), json!(enabled));
            }
            "checkExtUpdatesOnStartup" => {
                next.extra
                    .insert("check extension updates on startup".into(), json!(enabled));
            }
            "verboseDiagLog" => {
                next.verbose_diagnostic_log = enabled;
            }
            "separator" => {
                if enabled {
                    let after = (!value.is_empty()).then_some(value);
                    extensions::create_separator_after(&self.entries, &mut next, after)?;
                } else if self
                    .entries
                    .iter()
                    .any(|e| is_separator(e) && entry_id(e) == value)
                {
                    next.extension_order.retain(|id| id != value);
                    for folder in &mut next.extension_folders {
                        folder.items.retain(|id| id != value);
                    }
                } else {
                    return Err("Unknown separator".into());
                }
            }
            "mode" => {
                let (name, mode): (String, String) =
                    serde_json::from_str(value).map_err(|_| "Invalid rule")?;
                let rule = next
                    .app_rules
                    .iter_mut()
                    .find(|r| r.pattern == name)
                    .ok_or("Unknown application")?;
                rule.mode = match mode.as_str() {
                    "disabled" => AppCaptureMode::Disabled,
                    "pure_uia" => AppCaptureMode::PureUia,
                    "aggressive" => AppCaptureMode::Aggressive,
                    _ => return Err("Unknown capture mode".into()),
                };
            }
            "reorder" => {
                let (id, target): (String, usize) =
                    serde_json::from_str(value).map_err(|_| "Invalid order")?;
                extensions::move_to(&self.entries, &mut next, &id, target)?;
            }
            "options" => extensions::edit(&self.entries, &mut next, value)?,
            "icon" => extensions::set_icon(&self.entries, &mut next, value)?,
            "extAppFilter" => {
                let (id, mode_raw, apps): (String, String, Vec<String>) =
                    serde_json::from_str(value).map_err(|_| "Invalid app filter payload")?;
                let mode = match mode_raw.as_str() {
                    "only" => mioclip_runtime::settings::ExtensionAppFilterMode::Only,
                    "exclude" => mioclip_runtime::settings::ExtensionAppFilterMode::Exclude,
                    _ => mioclip_runtime::settings::ExtensionAppFilterMode::All,
                };
                let mut filter = mioclip_runtime::settings::ExtensionAppFilter { mode, apps };
                filter.normalize();
                if filter.is_active() {
                    next.extension_app_filters.insert(id, filter);
                } else {
                    next.extension_app_filters.remove(&id);
                }
            }
            "folderCreate" => {
                let default_name = if self.is_english() {
                    "New Folder"
                } else {
                    "新建文件夹"
                };
                if value.trim_start().starts_with('{') {
                    let parsed: serde_json::Value =
                        serde_json::from_str(value).map_err(|_| "Invalid folder payload")?;
                    let after = parsed.get("after").and_then(|v| v.as_str());
                    extensions::create_folder_after(&self.entries, &mut next, default_name, after)?;
                } else {
                    let parent = (!value.is_empty()).then_some(value);
                    extensions::create_folder(&self.entries, &mut next, default_name, parent)?;
                }
            }
            "folderRename" => extensions::rename_folder(&mut next, value)?,
            "folderDelete" => extensions::delete_folder(&mut next, value)?,
            "folderItems" => extensions::set_folder_items(&self.entries, &mut next, value)?,
            "treeMove" => extensions::tree_move(&self.entries, &mut next, value)?,
            "auto" => {
                if enabled && !self.started {
                    capture::spawn(self.shared.clone(), deliver).map_err(|e| e.to_string())?;
                    self.started = true;
                }
                next.auto_trigger = enabled;
            }
            "appearance" | "language" => {
                let mode = value
                    .parse::<u8>()
                    .ok()
                    .filter(|m| *m <= 2)
                    .ok_or("Invalid preference")?;
                if key == "appearance" {
                    next.theme = mode;
                } else {
                    next.language = mode;
                    sync_extension_language(next.language);
                }
            }
            "clickFeedback" => {
                let mode = value
                    .parse::<u8>()
                    .ok()
                    .and_then(mioclip_runtime::settings::ClickFeedback::from_u8)
                    .ok_or("Invalid preference")?;
                next.click_feedback = mode;
            }
            "tooltipSpeed" => {
                let speed = value
                    .parse::<u8>()
                    .ok()
                    .and_then(mioclip_runtime::settings::TooltipSpeed::from_u8)
                    .ok_or("Invalid preference")?;
                next.tooltip_speed = speed;
            }
            "barSize" => {
                let size = value
                    .parse::<u8>()
                    .ok()
                    .and_then(mioclip_runtime::settings::BarSize::from_u8)
                    .ok_or("Invalid preference")?;
                next.bar_size = size;
            }
            "barMaxItems" => {
                let limit = value.parse::<u32>().map_err(|_| "Invalid preference")?;
                if !mioclip_runtime::settings::is_valid_bar_max_items(limit) {
                    return Err("Invalid preference".into());
                }
                next.bar_max_items = limit;
            }
            "uiScale" => {
                let scale = value
                    .parse::<u8>()
                    .ok()
                    .and_then(mioclip_runtime::settings::UiScale::from_u8)
                    .ok_or("Invalid preference")?;
                next.ui_scale = scale;
            }
            "cloudProvider" => {
                let mode = mioclip_runtime::settings::CloudProvider::parse_str(value)
                    .ok_or("Invalid cloud provider")?;
                next.cloud_provider = mode;
            }
            "updatePriority" if matches!(value, "mirror" | "official") => {
                next.extra.insert("update priority".into(), json!(value));
            }
            "accent" if matches!(value, "blue" | "graphite" | "purple" | "orange" | "green") => {
                next.extra.insert("accent".into(), json!(value));
            }
            "material" if matches!(value, "window" | "hud" | "none") => {
                next.extra.insert("window material".into(), json!(value));
            }
            "offset" => {
                next.bar_offset = value
                    .parse::<i32>()
                    .ok()
                    .filter(|i| (-200..=200).contains(i))
                    .ok_or("Invalid offset")?;
            }
            "offsetX" => {
                next.bar_offset_x = value
                    .parse::<i32>()
                    .ok()
                    .filter(|i| (-200..=200).contains(i))
                    .ok_or("Invalid offset")?;
            }
            "shortcut" if !value.is_empty() || !enabled => {
                next.hotkey = value.trim().to_string();
                next.extra.insert(
                    "shortcut enabled".into(),
                    json!(enabled && !next.hotkey.is_empty()),
                );
            }
            "hold" => {
                if enabled && !self.started {
                    capture::spawn(self.shared.clone(), deliver).map_err(|e| e.to_string())?;
                    self.started = true;
                }
                next.hold_trigger = enabled;
            }
            "fallback" => next.clipboard_fallback = enabled,
            "delay" => {
                next.hold_trigger_ms = value
                    .parse()
                    .ok()
                    .filter(|v| (200..=2000).contains(v))
                    .ok_or("长按时长应为 200 到 2000 毫秒")?;
            }
            "extension"
                if self
                    .entries
                    .iter()
                    .any(|e| entry_id(e) == value && e.error.is_none()) =>
            {
                next.disabled_extensions.retain(|id| id != value);
                if !enabled {
                    next.disabled_extensions.push(value.into());
                }
            }
            "site" if !value.is_empty() => {
                next.excluded_urls.retain(|v| v != value);
                if enabled {
                    next.excluded_urls.push(value.into());
                }
            }
            "app" if !value.is_empty() => {
                if !enabled {
                    next.app_rules.retain(|r| r.pattern != value);
                } else if let Some(rule) = next
                    .app_rules
                    .iter_mut()
                    .find(|r| r.pattern.eq_ignore_ascii_case(value))
                {
                    rule.mode = match rule.mode {
                        AppCaptureMode::Disabled => AppCaptureMode::PureUia,
                        AppCaptureMode::PureUia => AppCaptureMode::Aggressive,
                        AppCaptureMode::Aggressive => AppCaptureMode::Disabled,
                    };
                } else {
                    next.app_rules.push(AppRule::disabled(value));
                }
            }
            _ => return Err("无法应用该设置".into()),
        }
        next.save(&settings::config_path().ok_or("找不到配置目录")?)
            .map_err(|e| e.to_string())?;
        mioclip_core::diag_log::set_verbose(next.verbose_diagnostic_log);
        if let Some(prev) = before_layout {
            self.undo_stack.push(prev);
            if self.undo_stack.len() > 30 {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
        }
        self.dismiss();
        self.shared
            .auto_trigger
            .store(next.auto_trigger, Ordering::Release);
        self.shared
            .hold_trigger
            .store(next.hold_trigger, Ordering::Release);
        self.shared
            .clipboard_fallback
            .store(next.clipboard_fallback, Ordering::Release);
        self.shared
            .hold_ms
            .store(next.hold_trigger_ms, Ordering::Release);
        mioclip_core::hook::MouseHook::wake();
        let update_rules = matches!(key, "app" | "mode" | "site");
        if matches!(
            key,
            "language"
                | "extension"
                | "reorder"
                | "options"
                | "icon"
                | "extAppFilter"
                | "separator"
                | "refresh"
                | "folderCreate"
                | "folderRename"
                | "folderDelete"
                | "folderItems"
                | "treeMove"
        ) {
            let (entries, actions) = catalog::load_all(&next);
            self.options = Arc::new(catalog::flatten_options(
                &entries,
                &next.merged_extension_options(),
            ));
            self.actions = Arc::new(actions);
            self.entries = entries;
        }
        self.prefs = next;
        if update_rules {
            self.refresh_rules();
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn build_dynamic_module_entries(
        items: &[mioclip_exec::module_rt::DynamicModuleAction],
        parent: &mioclip_runtime::types::ModuleLiveTarget,
        template_btn: &LiveButton,
        extra_buttons: &mut Vec<LiveButton>,
        extra_roots: &mut Vec<usize>,
        top_count: usize,
        root_idx: usize,
    ) -> Vec<serde_json::Value> {
        let mut entries = Vec::with_capacity(items.len());
        for d in items {
            let child_target = mioclip_runtime::types::ModuleLiveTarget {
                extension_id: parent.extension_id.clone(),
                source: parent.source.clone(),
                base: parent.base.clone(),
                action_path: d.path.clone(),
                offer: Arc::clone(&parent.offer),
                title: d.title.clone(),
                icon: d.icon.clone(),
                stay_visible: d.stay_visible || parent.stay_visible,
                after: d
                    .after
                    .as_deref()
                    .and_then(mioclip_ext::Step::parse)
                    .or(parent.after),
                has_primary: d.has_primary,
                dynamic_submenu: d.submenu.clone(),
            };
            let nested = if !d.submenu.is_empty() {
                Self::build_dynamic_module_entries(
                    &d.submenu,
                    &child_target,
                    template_btn,
                    extra_buttons,
                    extra_roots,
                    top_count,
                    root_idx,
                )
            } else {
                Vec::new()
            };
            let id = (top_count + extra_buttons.len()) as u32;
            extra_buttons.push(LiveButton {
                target: mioclip_runtime::types::LiveAction::ModuleAction(Box::new(child_target)),
                text: template_btn.text.clone(),
                full_text: template_btn.full_text.clone(),
                html: template_btn.html.clone(),
                process: template_btn.process.clone(),
                deferred: None,
                can_paste: template_btn.can_paste,
                can_cut: template_btn.can_cut,
            });
            extra_roots.push(root_idx);
            entries.push(json!({
                "id": id,
                "title": d.title,
                "icon": d.icon,
                "separator": d.separator,
                "deferredWait": d.has_primary,
                "primaryAction": d.has_primary && !nested.is_empty(),
                "children": nested,
            }));
        }
        entries
    }

    #[allow(clippy::too_many_arguments)]
    fn build_menu_entries(
        selection: &mioclip_core::Selection,
        parent_offer: &Offer,
        actions: &[Offer],
        options: &HashMap<String, String>,
        deferred_policy: Option<&mioclip_core::manifest::ProcessActionPolicy>,
        extra_buttons: &mut Vec<LiveButton>,
        extra_roots: &mut Vec<usize>,
        top_count: usize,
        root_idx: usize,
        depth: usize,
    ) -> Vec<serde_json::Value> {
        if depth >= 4 {
            return Vec::new();
        }
        let raw_children = catalog::match_offer_children(selection, parent_offer, options);
        let mut entries = Vec::new();
        let mut pending_sep = false;
        for entry in raw_children {
            let Some(btn) = entry else {
                pending_sep = !entries.is_empty();
                continue;
            };
            if let mioclip_runtime::types::LiveAction::ModuleAction(ref mod_t) = btn.target {
                let nested = if !mod_t.dynamic_submenu.is_empty() {
                    Self::build_dynamic_module_entries(
                        &mod_t.dynamic_submenu,
                        mod_t,
                        &btn,
                        extra_buttons,
                        extra_roots,
                        top_count,
                        root_idx,
                    )
                } else {
                    Vec::new()
                };
                if !mod_t.has_primary && nested.is_empty() {
                    continue;
                }
                let id = (top_count + extra_buttons.len()) as u32;
                let title = mod_t.title.clone();
                let icon = mod_t.icon.clone();
                let has_primary = mod_t.has_primary && !nested.is_empty();
                let deferred_wait = mod_t.has_primary;
                extra_buttons.push(btn);
                extra_roots.push(root_idx);
                entries.push(json!({
                    "id": id,
                    "title": title,
                    "icon": icon,
                    "separator": pending_sep,
                    "deferredWait": deferred_wait,
                    "primaryAction": has_primary,
                    "children": nested,
                }));
                pending_sep = false;
                continue;
            }
            let Some(offer) = btn.offer(actions).cloned() else {
                continue;
            };
            let is_pure_sub = offer.folder_children.is_some()
                || matches!(
                    offer.action.kind,
                    mioclip_ext::runtime::CompiledKind::Submenu { .. }
                );
            let has_attached_sub = !offer.action.submenu.is_empty();
            let nested = if is_pure_sub || has_attached_sub {
                Self::build_menu_entries(
                    selection,
                    &offer,
                    actions,
                    options,
                    deferred_policy,
                    extra_buttons,
                    extra_roots,
                    top_count,
                    root_idx,
                    depth + 1,
                )
            } else {
                Vec::new()
            };
            if is_pure_sub && nested.is_empty() {
                continue;
            }
            let id = (top_count + extra_buttons.len()) as u32;
            let deferred_wait = !is_pure_sub
                && (is_async_script_action(&offer.action)
                    || (btn.deferred.is_some()
                        && deferred_policy.is_some_and(|p| {
                            !action_runner::is_direct_keystroke_builtin(&offer.action, p)
                        })));
            extra_buttons.push(btn);
            extra_roots.push(root_idx);
            entries.push(json!({
                "id": id,
                "title": offer.action.title,
                "icon": offer.custom_icon.as_ref().or(offer.action.icon.as_ref()),
                "separator": pending_sep,
                "deferredWait": deferred_wait,
                "primaryAction": !is_pure_sub && !nested.is_empty(),
                "children": nested,
            }));
            pending_sep = false;
        }
        entries
    }

    fn prepare_action(&mut self, revision: u32, index: u32) -> Option<PreparedAction> {
        let fg = win::foreground_window();
        if self.revision != revision || fg != Some(win::to_hwnd(self.source)) {
            return None;
        }
        let idx = index as usize;
        let button = self.buttons.get(idx)?.clone();
        let parent_index = self.button_roots.get(idx).copied().unwrap_or(idx);
        let prev_view = (self.buttons.clone(), self.current_labels.clone());
        let source_snap = win::window_snapshot(win::to_hwnd(self.source), Some(&button.process));
        let policy = self.compiled_rules.action_policy_for_window(&source_snap);
        let modifiers = mioclip_exec::current_modifiers();
        let anchor = self.last_anchor;

        match &button.target {
            mioclip_runtime::types::LiveAction::InstallSnippet { raw, .. } => {
                let raw_clone = raw.clone();
                self.buttons.clear();
                self.button_roots.clear();
                self.current_labels.clear();
                self.source = 0;
                self.shared.set_bar_hwnd(0);
                mioclip_core::hook::MouseHook::set_bar_active(false);
                self.event = json!({
                    "kind": "installSnippet",
                    "snippet": raw_clone,
                })
                .to_string();
                EVENT_WAITER.notify();
                return Some(PreparedAction::InstallSnippet);
            }
            mioclip_runtime::types::LiveAction::ModuleAction(mod_t) => {
                if !mod_t.has_primary {
                    return None;
                }
                let target_box = mod_t.clone();
                let stay = target_box.stay_visible;
                self.stats
                    .record_extension(&target_box.extension_id, stats::LocalNow::now());
                #[cfg(windows)]
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::{
                        ASFW_ANY, AllowSetForegroundWindow,
                    };
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                }
                if !stay {
                    self.buttons.clear();
                    self.button_roots.clear();
                    self.current_labels.clear();
                    self.source = 0;
                    // Keep bar_hwnd & BAR_ACTIVE while this async module runs so Esc / outside
                    // clicks cancel the loading pill while clicks on its `x` stay on_bar.
                    if self.event == "hide" {
                        self.event.clear();
                    }
                }
                return Some(PreparedAction::RunModule {
                    target: target_box,
                    full_text: button.full_text,
                    matched: button.text,
                    html: button.html,
                    can_paste: button.can_paste,
                    can_cut: button.can_cut,
                    process: button.process,
                    policy,
                    modifiers,
                    stay,
                    anchor,
                    prev_view,
                    parent_index,
                });
            }
            mioclip_runtime::types::LiveAction::Top(_)
            | mioclip_runtime::types::LiveAction::Inline(_) => {}
        }

        let offer = button.offer(&self.actions)?.clone();
        if offer.folder_children.is_some()
            || matches!(
                offer.action.kind,
                mioclip_ext::runtime::CompiledKind::Submenu { .. }
            )
        {
            return None;
        }

        let job = button.job_with_action_policy(&self.actions, &self.options, policy);
        self.stats
            .record_extension(&offer.extension_id, stats::LocalNow::now());
        let stay = offer.action.stay_visible;
        let needs_deferred_wait = job.deferred.is_some()
            && !action_runner::is_direct_keystroke_builtin(&offer.action, &job.policy);
        #[cfg(windows)]
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
        if !stay {
            self.buttons.clear();
            self.button_roots.clear();
            self.current_labels.clear();
            self.source = 0;
            let is_async_job = job
                .inline_offer
                .as_deref()
                .or_else(|| job.actions.get(job.index))
                .is_some_and(|o| is_async_script_action(&o.action));
            if !(needs_deferred_wait || is_async_job) {
                self.shared.set_bar_hwnd(0);
                mioclip_core::hook::MouseHook::set_bar_active(false);
            }
            if self.event == "hide" {
                self.event.clear();
            }
        }
        Some(PreparedAction::RunJob {
            job,
            modifiers,
            stay,
            needs_deferred_wait,
            anchor,
            prev_view,
            parent_index,
        })
    }
}

fn is_async_script_action(action: &mioclip_ext::CompiledAction) -> bool {
    matches!(
        action.kind,
        mioclip_ext::runtime::CompiledKind::JavaScript { .. }
            | mioclip_ext::runtime::CompiledKind::Module { .. }
            | mioclip_ext::runtime::CompiledKind::Shell { .. }
    )
}

/// Estimates serialized byte size of a `UiEnvelope` for bounded queue accounting.
fn approx_envelope_bytes(env: &mioclip_exec::ui::UiEnvelope) -> usize {
    serde_json::to_vec(&env.update).map_or(256, |v| v.len().saturating_add(64))
}

/// Delivers a typed `UiEnvelope` with bounded, cancelable worker-thread backpressure.
///
/// Never drops queued `appendText` updates while active, and never blocks the UI thread:
/// producers wait briefly on `UI_QUEUE_CV` until space opens or `cancel` flips `true`.
fn deliver_ui_envelope(
    bubble_id: u64,
    env: mioclip_exec::ui::UiEnvelope,
    cancel: &std::sync::atomic::AtomicBool,
) -> bool {
    let bytes = approx_envelope_bytes(&env).min(MAX_PENDING_UI_BYTES);
    let mut m = MODEL.lock().unwrap();
    loop {
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        let has_room = m.pending_ui_envelopes.len() < MAX_PENDING_UI_ENVELOPES
            && m.pending_ui_bytes.saturating_add(bytes) <= MAX_PENDING_UI_BYTES;
        if has_room || m.pending_ui_envelopes.is_empty() {
            m.pending_ui_bytes = m.pending_ui_bytes.saturating_add(bytes);
            m.pending_ui_envelopes.push_back((bubble_id, bytes, env));
            EVENT_WAITER.notify();
            return true;
        }
        let (guard, _) = UI_QUEUE_CV
            .wait_timeout(m, std::time::Duration::from_millis(15))
            .unwrap();
        m = guard;
    }
}

fn send_card_stream_cancelable(
    tx: &async_channel::Sender<CardStreamEvent>,
    ev: CardStreamEvent,
    cancel: &std::sync::atomic::AtomicBool,
) -> bool {
    let mut pending = ev;
    loop {
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        match tx.try_send(pending) {
            Ok(()) => return true,
            Err(async_channel::TrySendError::Full(returned)) => {
                pending = returned;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(async_channel::TrySendError::Closed(_)) => return false,
        }
    }
}

fn find_module_script_source(
    actions: &[mioclip_ext::model::Action],
) -> Option<mioclip_ext::model::ScriptSource> {
    for action in actions {
        match &action.kind {
            mioclip_ext::model::ActionKind::Module { source } => return Some(source.clone()),
            mioclip_ext::model::ActionKind::Submenu { items } => {
                if let Some(found) = find_module_script_source(items) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn build_settings_exec_context(ext_id: &str) -> Option<action_runner::CardExecContext> {
    let m = MODEL.lock().unwrap();
    let entry = m
        .entries
        .iter()
        .find(|e| mioclip_runtime::types::entry_id(e) == ext_id)?;
    let ext = entry.extension.as_ref()?;
    if !ext.settings_ui {
        return None;
    }
    let script_source = find_module_script_source(&ext.actions)?;
    let stored = m.prefs.merged_extension_options_for(ext_id);
    let options = mioclip_runtime::catalog::resolve_extension_options(ext, stored.as_ref());
    let boolean_options = mioclip_runtime::catalog::resolve_boolean_options(ext);
    let number_options = mioclip_runtime::catalog::resolve_number_options(ext);
    let secret_options = mioclip_runtime::catalog::resolve_secret_options(ext);
    Some(action_runner::CardExecContext {
        extension_id: ext_id.to_owned(),
        base_dir: Some(entry.path.clone()),
        script_source,
        is_module: true,
        options,
        boolean_options,
        number_options,
        secret_options,
        item: None,
        full_text: String::new(),
        matched: String::new(),
        can_paste: false,
        can_cut: false,
        process: String::new(),
        policy: mioclip_core::manifest::ProcessActionPolicy::default(),
    })
}

fn run_settings_ui_channel(
    ext_id: &str,
    session_id: u64,
    view_id: mioclip_exec::ui::ViewId,
    generation: u64,
    event: Option<mioclip_exec::card::CardEventPayload>,
) -> async_channel::Receiver<CardStreamEvent> {
    let (tx, rx) = async_channel::bounded(64);
    let Some(ctx) = build_settings_exec_context(ext_id) else {
        return rx;
    };
    let (cancel, exec_id) = {
        let mut m = MODEL.lock().unwrap();
        if let Some(prev) = m.card_cancels.remove(&session_id) {
            prev.store(true, Ordering::Release);
        }
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        m.card_cancels.insert(session_id, Arc::clone(&cancel));
        m.settings_sessions.insert(session_id, ext_id.to_owned());
        let exec_id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
        m.next_exec_id = m.next_exec_id.saturating_add(1);
        (cancel, exec_id)
    };
    std::thread::spawn(move || {
        let tx_live = tx.clone();
        let c_live = Arc::clone(&cancel);
        let seq = std::sync::atomic::AtomicU64::new(1);
        let live_cb: mioclip_exec::LiveCardCallback = Arc::new(move |upd, ign| {
            let s = seq.fetch_add(1, Ordering::AcqRel);
            let env = mioclip_exec::ui::UiEnvelope {
                window_id: mioclip_exec::ui::WindowId(session_id),
                view_id,
                generation,
                execution_id: exec_id,
                sequence: s,
                update: upd,
                single_entry_ignore_missing: ign,
            };
            let _ = send_card_stream_cancelable(
                &tx_live,
                CardStreamEvent::Envelope(Box::new(env)),
                &c_live,
            );
        });
        let tx_fb = tx.clone();
        let c_fb = Arc::clone(&cancel);
        let fb_seq = std::sync::atomic::AtomicU64::new(1_000_000);
        mioclip_exec::with_cancel(Arc::clone(&cancel), || {
            mioclip_exec::with_live_card(live_cb, || {
                action_runner::run_settings_ui_with_callbacks(&ctx, event.as_ref(), move |fb| {
                    if c_fb.load(Ordering::Acquire) {
                        return;
                    }
                    match fb {
                        action_runner::ActionFeedback::Card { doc } => {
                            let s = fb_seq.fetch_add(1, Ordering::AcqRel);
                            let env = mioclip_exec::ui::UiEnvelope {
                                window_id: mioclip_exec::ui::WindowId(session_id),
                                view_id,
                                generation,
                                execution_id: exec_id,
                                sequence: s,
                                update: mioclip_exec::ui::UiUpdate::Replace { doc },
                                single_entry_ignore_missing: false,
                            };
                            let _ = send_card_stream_cancelable(
                                &tx_fb,
                                CardStreamEvent::Envelope(Box::new(env)),
                                &c_fb,
                            );
                        }
                        action_runner::ActionFeedback::Error { message } => {
                            let _ = send_card_stream_cancelable(
                                &tx_fb,
                                CardStreamEvent::Error(message),
                                &c_fb,
                            );
                        }
                        _ => {}
                    }
                });
            });
        });
        {
            let mut m = MODEL.lock().unwrap();
            if m.card_cancels
                .get(&session_id)
                .is_some_and(|cur| Arc::ptr_eq(cur, &cancel))
            {
                m.card_cancels.remove(&session_id);
                m.settings_sessions.remove(&session_id);
            }
        }
        let _ = tx.try_send(CardStreamEvent::Done);
    });
    rx
}

fn deliver_feedback(
    anchor: Option<PopupAnchor>,
    _prev_view: Option<BarFrame>,
    _parent_index: usize,
    cancel: &std::sync::atomic::AtomicBool,
    feedback: action_runner::ActionFeedback,
) -> bool {
    deliver_feedback_with_bubble(anchor, _prev_view, _parent_index, 0, cancel, feedback)
}

fn deliver_feedback_with_bubble(
    anchor: Option<PopupAnchor>,
    _prev_view: Option<BarFrame>,
    _parent_index: usize,
    bubble_id: u64,
    cancel: &std::sync::atomic::AtomicBool,
    feedback: action_runner::ActionFeedback,
) -> bool {
    if cancel.load(Ordering::Acquire) {
        return false;
    }
    let Some((x, y, place, source_hwnd, work_area)) = anchor else {
        return false;
    };
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    if win::foreground_window() != Some(win::to_hwnd(source_hwnd))
        && !(bubble_id != 0 && win::foreground_window().is_some_and(win::is_current_process_window))
    {
        return false;
    }
    match feedback {
        action_runner::ActionFeedback::Result {
            text,
            pastable,
            large,
            preview,
            window,
        } => {
            let mut m = MODEL.lock().unwrap();
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            let rev = m.revision.wrapping_add(1);
            m.revision = rev;
            m.buttons.clear();
            m.button_roots.clear();
            m.current_labels.clear();
            let is_detached_stream = bubble_id != 0 && m.card_cancels.contains_key(&bubble_id);
            if !is_detached_stream {
                if m.source != source_hwnd {
                    m.shared.set_bar_hwnd(0);
                }
                m.source = source_hwnd;
                mioclip_core::hook::MouseHook::set_bar_active(true);
            }
            m.event = json!({
                "kind": "result",
                "x": x,
                "y": y,
                "place": place,
                "rev": rev,
                "text": text,
                "ok": true,
                "pastable": pastable,
                "large": large,
                "preview": preview,
                "bubbleId": bubble_id,
                "window": window,
                "workArea": work_area,
            })
            .to_string();
            EVENT_WAITER.notify();
            true
        }
        action_runner::ActionFeedback::Card { doc } => {
            let mut m = MODEL.lock().unwrap();
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            let rev = m.revision.wrapping_add(1);
            m.revision = rev;
            m.buttons.clear();
            m.button_roots.clear();
            m.current_labels.clear();
            let is_detached_stream = bubble_id != 0 && m.card_cancels.contains_key(&bubble_id);
            if !is_detached_stream {
                if m.source != source_hwnd {
                    m.shared.set_bar_hwnd(0);
                }
                m.source = source_hwnd;
                mioclip_core::hook::MouseHook::set_bar_active(true);
            }
            let fallback_txt = doc
                .copy_text
                .clone()
                .or_else(|| doc.source.clone())
                .unwrap_or_default();
            m.event = json!({
                "kind": "result",
                "x": x,
                "y": y,
                "place": place,
                "rev": rev,
                "text": fallback_txt,
                "ok": true,
                "pastable": false,
                "large": false,
                "preview": true,
                "bubbleId": bubble_id,
                "window": doc.window,
                "card": doc,
                "workArea": work_area,
            })
            .to_string();
            EVENT_WAITER.notify();
            true
        }
        action_runner::ActionFeedback::Image {
            svg,
            data_uri,
            file_path,
            caption,
            width,
            height,
            window,
        } => {
            let mut m = MODEL.lock().unwrap();
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            let rev = m.revision.wrapping_add(1);
            m.revision = rev;
            m.buttons.clear();
            m.button_roots.clear();
            m.current_labels.clear();
            let is_detached_stream = bubble_id != 0 && m.card_cancels.contains_key(&bubble_id);
            if !is_detached_stream {
                if m.source != source_hwnd {
                    m.shared.set_bar_hwnd(0);
                }
                m.source = source_hwnd;
                mioclip_core::hook::MouseHook::set_bar_active(true);
            }
            m.event = json!({
                "kind": "result",
                "x": x,
                "y": y,
                "place": place,
                "rev": rev,
                "text": caption,
                "ok": true,
                "pastable": false,
                "large": false,
                "preview": false,
                "bubbleId": bubble_id,
                "window": window,
                "imageSvg": svg,
                "imageDataUri": data_uri,
                "imageFilePath": file_path,
                "imageWidth": width,
                "imageHeight": height,
                "workArea": work_area,
            })
            .to_string();
            EVENT_WAITER.notify();
            true
        }
        action_runner::ActionFeedback::OpenSettings { extension_id } => {
            let mut m = MODEL.lock().unwrap();
            let rev = m.revision.wrapping_add(1);
            m.revision = rev;
            m.buttons.clear();
            m.button_roots.clear();
            m.current_labels.clear();
            m.source = 0;
            m.shared.set_bar_hwnd(0);
            mioclip_core::hook::MouseHook::set_bar_active(false);
            m.event = json!({
                "kind": "open-settings",
                "extensionId": extension_id,
            })
            .to_string();
            EVENT_WAITER.notify();
            true
        }
        action_runner::ActionFeedback::Reappear => {
            let shared = MODEL.lock().unwrap().shared.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(120));
                shared.request_hotkey_capture();
            });
            true
        }
        action_runner::ActionFeedback::Error { message } => {
            let mut m = MODEL.lock().unwrap();
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            let rev = m.revision.wrapping_add(1);
            m.revision = rev;
            m.buttons.clear();
            m.button_roots.clear();
            m.current_labels.clear();
            if m.source != source_hwnd {
                m.shared.set_bar_hwnd(0);
            }
            m.source = source_hwnd;
            mioclip_core::hook::MouseHook::set_bar_active(true);
            m.event = json!({
                "kind": "result",
                "x": x,
                "y": y,
                "place": place,
                "rev": rev,
                "text": message,
                "ok": false,
                "pastable": false,
            })
            .to_string();
            EVENT_WAITER.notify();
            true
        }
    }
}

#[cfg(windows)]
fn monitor_scale(point_px: (i32, i32), hwnd: isize) -> f64 {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    let pt = POINT {
        x: point_px.0,
        y: point_px.1,
    };
    // SAFETY: read-only monitor/window DPI query.
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if !mon.is_invalid() {
            let mut dpi_x = 0_u32;
            let mut dpi_y = 0_u32;
            if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() && dpi_x > 0
            {
                return dpi_x.max(96) as f64 / 96.0;
            }
        }
        GetDpiForWindow(win::to_hwnd(hwnd)).max(96) as f64 / 96.0
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn monitor_scale(point_px: (i32, i32), hwnd: isize) -> f64 {
    win::monitor_scale(point_px, hwnd)
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn monitor_scale(_point_px: (i32, i32), _hwnd: isize) -> f64 {
    1.0
}

#[cfg(windows)]
fn monitor_work_area(point_px: (i32, i32), scale: f64) -> Option<[f32; 4]> {
    if let Some(sc) = screens::ScreenLayout::current().screen_for_point(point_px) {
        return Some(sc.work_logical);
    }
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    let pt = POINT {
        x: point_px.0,
        y: point_px.1,
    };
    // SAFETY: read-only monitor query returning the nearest display's work area.
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if mon.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return None;
        }
        let r = info.rcWork;
        Some([
            (r.left as f64 / scale) as f32,
            (r.top as f64 / scale) as f32,
            (r.right as f64 / scale) as f32,
            (r.bottom as f64 / scale) as f32,
        ])
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn monitor_work_area(point_px: (i32, i32), scale: f64) -> Option<[f32; 4]> {
    win::monitor_work_area(point_px, scale)
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn monitor_work_area(_point_px: (i32, i32), _scale: f64) -> Option<[f32; 4]> {
    None
}

fn preview_compiled_submenu(
    items: &[mioclip_ext::CompiledAction],
    next_id: &mut u32,
    depth: usize,
) -> Vec<MenuEntry> {
    if depth >= 4 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pending_sep = false;
    for child in items {
        if matches!(child.kind, mioclip_ext::runtime::CompiledKind::Separator) {
            pending_sep = !out.is_empty();
            continue;
        }
        let nested_src = match &child.kind {
            mioclip_ext::runtime::CompiledKind::Submenu { items: sub } => sub.as_slice(),
            _ if !child.submenu.is_empty() => child.submenu.as_slice(),
            _ => &[],
        };
        let nested = if !nested_src.is_empty() {
            preview_compiled_submenu(nested_src, next_id, depth + 1)
        } else {
            Vec::new()
        };
        let is_pure_sub = matches!(
            child.kind,
            mioclip_ext::runtime::CompiledKind::Submenu { .. }
        );
        let id = *next_id;
        *next_id = next_id.saturating_add(1);
        out.push(MenuEntry {
            id,
            title: child.title.clone(),
            icon: child.icon.clone(),
            separator: pending_sep,
            deferred_wait: false,
            primary_action: !is_pure_sub && !nested.is_empty(),
            children: nested,
        });
        pending_sep = false;
    }
    out
}

fn preview_resolve_offers(
    offer: &Offer,
    next_id: &mut u32,
    depth: usize,
) -> Vec<(Offer, Vec<MenuEntry>)> {
    if depth >= 4 {
        return Vec::new();
    }
    let is_user_folder = offer
        .extension_id
        .starts_with(mioclip_runtime::types::FOLDER_ID_PREFIX)
        && offer.folder_children.is_some();
    if !is_user_folder && !offer.action.matcher.options_allow(&offer.options) {
        return Vec::new();
    }
    if catalog::is_extension_submenu(offer)
        && let Some(children) = &offer.folder_children
    {
        let mut visible: Vec<(Offer, Vec<MenuEntry>, bool)> = Vec::new();
        let mut pending_sep = false;
        for child in children {
            if child.is_separator {
                pending_sep = !visible.is_empty();
                continue;
            }
            for (resolved_child, grand) in preview_resolve_offers(child, next_id, depth + 1) {
                visible.push((resolved_child, grand, pending_sep));
                pending_sep = false;
            }
        }
        if catalog::submenu_should_flatten(offer, &offer.options) {
            return visible
                .into_iter()
                .map(|(child, grand, _)| (child, grand))
                .collect();
        }
        return match visible.len() {
            0 => Vec::new(),
            1 if offer.action.auto_unwrap => {
                let (only, grand, _) = visible.pop().unwrap();
                vec![(only, grand)]
            }
            _ => {
                let submenu = visible
                    .into_iter()
                    .map(|(child, grand, sep)| {
                        let is_pure_sub = child.folder_children.is_some()
                            || matches!(
                                child.action.kind,
                                mioclip_ext::runtime::CompiledKind::Submenu { .. }
                            );
                        let id = *next_id;
                        *next_id = next_id.saturating_add(1);
                        MenuEntry {
                            id,
                            title: child.action.title.clone(),
                            icon: child.custom_icon.clone().or(child.action.icon.clone()),
                            separator: sep,
                            deferred_wait: false,
                            primary_action: !is_pure_sub && !grand.is_empty(),
                            children: grand,
                        }
                    })
                    .collect();
                vec![(offer.clone(), submenu)]
            }
        };
    }
    let submenu = preview_offer_submenu(offer, next_id, depth);
    vec![(offer.clone(), submenu)]
}

fn preview_offer_submenu(offer: &Offer, next_id: &mut u32, depth: usize) -> Vec<MenuEntry> {
    if depth >= 4 {
        return Vec::new();
    }
    if let Some(children) = &offer.folder_children {
        let mut out = Vec::new();
        let mut pending_sep = false;
        for child in children {
            if child.is_separator {
                pending_sep = !out.is_empty();
                continue;
            }
            for (resolved_child, nested) in preview_resolve_offers(child, next_id, depth + 1) {
                let is_pure_sub = resolved_child.folder_children.is_some()
                    || matches!(
                        resolved_child.action.kind,
                        mioclip_ext::runtime::CompiledKind::Submenu { .. }
                    );
                let id = *next_id;
                *next_id = next_id.saturating_add(1);
                out.push(MenuEntry {
                    id,
                    title: resolved_child.action.title.clone(),
                    icon: resolved_child
                        .custom_icon
                        .clone()
                        .or(resolved_child.action.icon.clone()),
                    separator: pending_sep,
                    deferred_wait: false,
                    primary_action: !is_pure_sub && !nested.is_empty(),
                    children: nested,
                });
                pending_sep = false;
            }
        }
        return out;
    }
    let nested_src = match &offer.action.kind {
        mioclip_ext::runtime::CompiledKind::Submenu { items } => items.as_slice(),
        _ if !offer.action.submenu.is_empty() => offer.action.submenu.as_slice(),
        _ => return Vec::new(),
    };
    preview_compiled_submenu(nested_src, next_id, depth + 1)
}

fn offer_action(
    offer: &Offer,
    separator: bool,
    deferred_wait: bool,
    submenu: Vec<MenuEntry>,
) -> ActionOffer {
    let is_pure_sub = offer.folder_children.is_some()
        || matches!(
            offer.action.kind,
            mioclip_ext::runtime::CompiledKind::Submenu { .. }
        );
    ActionOffer {
        title: offer.action.title.clone(),
        icon: offer.custom_icon.clone().or(offer.action.icon.clone()),
        separator,
        deferred_wait,
        has_submenu: !submenu.is_empty(),
        primary_action: !is_pure_sub && !submenu.is_empty(),
        submenu,
    }
}

fn offer_label(
    offer: &Offer,
    separator: bool,
    deferred_wait: bool,
    submenu: Vec<serde_json::Value>,
) -> serde_json::Value {
    let is_pure_sub = offer.folder_children.is_some()
        || matches!(
            offer.action.kind,
            mioclip_ext::runtime::CompiledKind::Submenu { .. }
        );
    json!({
        "title": offer.action.title,
        "icon": offer.custom_icon.as_ref().or(offer.action.icon.as_ref()),
        "separator": separator,
        "deferredWait": deferred_wait,
        "hasSubmenu": !submenu.is_empty(),
        "primaryAction": !is_pure_sub && !submenu.is_empty(),
        "submenu": submenu,
    })
}

fn deliver(event: Message) {
    let mut m = MODEL.lock().unwrap();
    let Message::Show(s, hotkey) = event else {
        m.dismiss();
        return;
    };
    let trigger_ok = hotkey
        || if s.is_hold() {
            m.prefs.hold_trigger
        } else {
            m.prefs.auto_trigger
        };
    if !trigger_ok || !catalog::allowed_with_rules(&m.compiled_rules, &s, hotkey) {
        tracing::debug!(
            process = %s.process,
            trigger_ok,
            hotkey,
            is_hold = s.is_hold(),
            "deliver suppressed by trigger/rules"
        );
        m.dismiss();
        return;
    }
    let matched_top: Vec<Option<LiveButton>> = catalog::match_actions(&s, &m.actions, &m.options);
    enum TopMeta {
        Offer {
            offer: Box<Offer>,
            separator: bool,
            deferred_wait: bool,
        },
        Module {
            separator: bool,
        },
        Snippet {
            title: String,
        },
    }
    let mut top_buttons = Vec::new();
    let mut top_meta: Vec<TopMeta> = Vec::new();
    let mut separator = false;
    let deferred_policy = s.deferred.then(|| {
        let source_snap = win::window_snapshot(win::to_hwnd(s.hwnd), Some(&s.process));
        m.compiled_rules.action_policy_for_window(&source_snap)
    });

    if !s.deferred
        && let Some(snip) = mioclip_ext::snippet::parse_snippet(&s.text)
    {
        let label = if m.is_english() {
            format!("Install: {}", snip.name)
        } else {
            format!("安装: {}", snip.name)
        };
        top_buttons.push(LiveButton {
            target: mioclip_runtime::types::LiveAction::InstallSnippet {
                raw: s.text.clone(),
                name: snip.name,
            },
            text: String::new(),
            full_text: String::new(),
            html: None,
            process: s.process.clone(),
            deferred: None,
            can_paste: false,
            can_cut: false,
        });
        top_meta.push(TopMeta::Snippet { title: label });
        separator = true;
    }

    for item in matched_top {
        let Some(button) = item else {
            separator = !top_buttons.is_empty();
            continue;
        };
        if matches!(
            button.target,
            mioclip_runtime::types::LiveAction::ModuleAction(_)
        ) {
            top_meta.push(TopMeta::Module { separator });
            top_buttons.push(button);
            separator = false;
            continue;
        }
        let Some(offer) = button.offer(&m.actions).cloned() else {
            continue;
        };
        let is_pure_sub = offer.folder_children.is_some()
            || matches!(
                offer.action.kind,
                mioclip_ext::runtime::CompiledKind::Submenu { .. }
            );
        let deferred_wait = !is_pure_sub
            && (is_async_script_action(&offer.action)
                || (button.deferred.is_some()
                    && deferred_policy.as_ref().is_some_and(|p| {
                        !action_runner::is_direct_keystroke_builtin(&offer.action, p)
                    })));
        top_meta.push(TopMeta::Offer {
            offer: Box::new(offer),
            separator,
            deferred_wait,
        });
        top_buttons.push(button);
        separator = false;
    }
    if top_buttons.is_empty() {
        tracing::debug!(
            process = %s.process,
            chars = s.text.chars().count(),
            deferred = s.deferred,
            is_editable = s.is_editable,
            "deliver suppressed: no matching actions"
        );
        m.dismiss();
        return;
    }

    let top_count = top_buttons.len();
    let mut extra_buttons = Vec::new();
    let mut extra_roots = Vec::new();
    let mut labels = Vec::with_capacity(top_count);
    for (root_idx, meta) in top_meta.iter().enumerate() {
        match meta {
            TopMeta::Snippet { title } => {
                labels.push(json!({
                    "title": title,
                    "icon": "download",
                    "separator": false,
                    "deferredWait": false,
                    "hasSubmenu": false,
                    "primaryAction": false,
                    "submenu": [],
                }));
            }
            TopMeta::Module { separator } => {
                let btn = top_buttons[root_idx].clone();
                if let mioclip_runtime::types::LiveAction::ModuleAction(ref mod_t) = btn.target {
                    let submenu = if !mod_t.dynamic_submenu.is_empty() {
                        Model::build_dynamic_module_entries(
                            &mod_t.dynamic_submenu,
                            mod_t,
                            &btn,
                            &mut extra_buttons,
                            &mut extra_roots,
                            top_count,
                            root_idx,
                        )
                    } else {
                        Vec::new()
                    };
                    labels.push(json!({
                        "title": mod_t.title,
                        "icon": mod_t.icon,
                        "separator": *separator,
                        "deferredWait": mod_t.has_primary,
                        "hasSubmenu": !submenu.is_empty(),
                        "primaryAction": mod_t.has_primary && !submenu.is_empty(),
                        "submenu": submenu,
                    }));
                }
            }
            TopMeta::Offer {
                offer,
                separator,
                deferred_wait,
            } => {
                let is_sub = offer.folder_children.is_some()
                    || matches!(
                        offer.action.kind,
                        mioclip_ext::runtime::CompiledKind::Submenu { .. }
                    )
                    || !offer.action.submenu.is_empty();
                let submenu = if is_sub {
                    Model::build_menu_entries(
                        &s,
                        offer,
                        &m.actions,
                        &m.options,
                        deferred_policy.as_ref(),
                        &mut extra_buttons,
                        &mut extra_roots,
                        top_count,
                        root_idx,
                        0,
                    )
                } else {
                    Vec::new()
                };
                labels.push(offer_label(offer, *separator, *deferred_wait, submenu));
            }
        }
    }
    let mut button_roots: Vec<usize> = (0..top_count).collect();
    button_roots.extend(extra_roots);
    top_buttons.extend(extra_buttons);

    let scale_pt = if s.pos_level == mioclip_core::PosLevel::SelFull {
        (s.end_bottom.x, s.end_bottom.y)
    } else {
        (s.mouse_end.x, s.mouse_end.y)
    };
    #[cfg(windows)]
    let screen_layout = screens::ScreenLayout::current();
    #[cfg(windows)]
    let scale_screen = screen_layout.screen_for_point(scale_pt);
    #[cfg(windows)]
    let scale = scale_screen
        .map(|sc| f64::from(sc.scale))
        .unwrap_or_else(|| monitor_scale(scale_pt, s.hwnd));
    #[cfg(not(windows))]
    let scale = monitor_scale(scale_pt, s.hwnd);
    let anchor = s
        .anchor_with(m.prefs.bar_offset, scale)
        .unwrap_or_else(|| mioclip_core::Anchor::at(s.mouse_end, Place::Below));
    #[cfg(windows)]
    let anchor_screen = screen_layout
        .screen_for_point((anchor.x, anchor.avoid_bottom))
        .or(scale_screen);
    #[cfg(windows)]
    let work_area = anchor_screen
        .map(|sc| sc.work_logical)
        .or_else(|| monitor_work_area((anchor.x, anchor.avoid_bottom), scale));
    #[cfg(not(windows))]
    let work_area = monitor_work_area((anchor.x, anchor.avoid_bottom), scale);
    let bar_h = f64::from(m.prefs.bar_size.height_px() * m.prefs.ui_scale.factor());
    #[cfg(windows)]
    let to_logical_x = |x_px: i32| -> f64 {
        anchor_screen.map_or_else(|| x_px as f64 / scale, |sc| sc.phys_x_to_logical(x_px))
    };
    #[cfg(not(windows))]
    let to_logical_x = |x_px: i32| -> f64 { x_px as f64 / scale };
    #[cfg(windows)]
    let to_logical_y = |y_px: i32| -> f64 {
        anchor_screen.map_or_else(|| y_px as f64 / scale, |sc| sc.phys_y_to_logical(y_px))
    };
    #[cfg(not(windows))]
    let to_logical_y = |y_px: i32| -> f64 { y_px as f64 / scale };
    let above_y = to_logical_y(anchor.avoid_top) - bar_h;
    let below_y = to_logical_y(anchor.avoid_bottom);
    let fits_above = match work_area {
        Some([_, wt, _, _]) => above_y >= f64::from(wt) + 4.0,
        None => above_y >= 4.0,
    };
    let fits_below = match work_area {
        Some([_, _, _, wb]) => below_y + bar_h <= f64::from(wb) - 4.0,
        None => true,
    };
    let placed_above = match anchor.place {
        Place::Above => fits_above || !fits_below,
        Place::Below => !fits_below && fits_above,
    };
    let mut y = if placed_above {
        above_y
    } else if anchor.place == Place::Above
        && s.pos_level != mioclip_core::PosLevel::SelFull
        && (anchor.avoid_bottom - s.mouse_end.y) as f64 > 240.0 * scale
    {
        to_logical_y(s.mouse_end.y) + (14 + m.prefs.bar_offset) as f64
    } else {
        below_y
    };
    if let Some([_, wt, _, wb]) = work_area {
        let min_y = f64::from(wt) + 4.0;
        let max_y = (f64::from(wb) - (bar_h + 4.0)).max(min_y);
        y = y.clamp(min_y, max_y);
    }
    let trigger = if hotkey {
        stats::PopupTrigger::Hotkey
    } else if s.is_hold() {
        stats::PopupTrigger::Hold
    } else {
        stats::PopupTrigger::Selection
    };
    let rev = m.revision.wrapping_add(1);
    let anchor_x = to_logical_x(anchor.x) + m.prefs.bar_offset_x as f64;
    let place_str = if placed_above { "above" } else { "below" };
    m.last_anchor = Some((anchor_x, y, place_str, s.hwnd, work_area));
    m.last_scale = scale;
    m.current_labels = labels.clone();
    m.event = json!({
        "x": anchor_x,
        "y": y,
        "place": place_str,
        "labels": labels,
        "rev": rev,
        "workArea": work_area,
    })
    .to_string();
    m.revision = rev;
    m.buttons = top_buttons;
    m.button_roots = button_roots;
    m.source = s.hwnd;
    mioclip_core::hook::MouseHook::set_bar_active(true);
    m.stats.record_popup(trigger, stats::LocalNow::now());
    tracing::debug!(
        process = %s.process,
        method = ?s.method,
        deferred = s.deferred,
        chars = s.text.chars().count(),
        buttons = m.buttons.len(),
        rev,
        "deliver showing bar"
    );
    EVENT_WAITER.notify();
}

struct EventWaiterState {
    notified: bool,
    waker: Option<std::task::Waker>,
}

struct EventWaiter(Mutex<EventWaiterState>);

impl EventWaiter {
    const fn new() -> Self {
        Self(Mutex::new(EventWaiterState {
            notified: false,
            waker: None,
        }))
    }

    fn notify(&self) {
        let waker = {
            let mut st = self.0.lock().unwrap();
            st.notified = true;
            st.waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    fn wait(&self) -> WaitEventFuture<'_> {
        WaitEventFuture(self)
    }
}

struct WaitEventFuture<'a>(&'a EventWaiter);

impl Future for WaitEventFuture<'_> {
    type Output = ();

    fn poll(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let mut st = self.0.0.lock().unwrap();
        if st.notified {
            st.notified = false;
            std::task::Poll::Ready(())
        } else {
            st.waker = Some(cx.waker().clone());
            std::task::Poll::Pending
        }
    }
}

static EVENT_WAITER: EventWaiter = EventWaiter::new();

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
#[allow(dead_code)]
fn macos_choose_file_script(filters: &str) -> String {
    let exts: Vec<String> = parse_filter_extensions(filters)
        .into_iter()
        .filter(|e| !e.eq_ignore_ascii_case("exe"))
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .collect();
    if exts.is_empty() {
        return "POSIX path of (choose file)".to_owned();
    }
    let list = exts
        .into_iter()
        .map(|e| format!("\"{e}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!("POSIX path of (choose file of type {{{list}}})")
}

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
pub(crate) fn parse_filter_extensions(filters: &str) -> Vec<String> {
    let raw: Vec<String> = serde_json::from_str::<Vec<String>>(filters)
        .unwrap_or_else(|_| filters.split(',').map(str::to_owned).collect());
    raw.into_iter()
        .map(|s| {
            s.trim()
                .trim_matches(|c| matches!(c, '"' | '\'' | '[' | ']'))
                .trim_start_matches("*.")
                .trim_start_matches('.')
                .to_ascii_lowercase()
        })
        .filter(|s| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
        .collect()
}

/// Live Windows desktop backend connected to `MODEL` and Win32 hooks.
#[derive(Debug, Default, Clone, Copy)]
pub struct LiveBackend;

impl AppBackend for LiveBackend {
    fn snapshot(&self) -> AppSnapshot {
        MODEL.lock().unwrap().snapshot()
    }

    fn change(&self, key: &str, value: &str, enabled: bool) -> String {
        MODEL
            .lock()
            .unwrap()
            .change(key, value, enabled)
            .err()
            .unwrap_or_default()
    }

    fn trigger(&self) -> bool {
        let mut m = MODEL.lock().unwrap();
        if !m.started {
            if capture::spawn(m.shared.clone(), deliver).is_err() {
                return false;
            }
            m.started = true;
        }
        tracing::debug!("hotkey capture requested");
        m.shared.request_hotkey_capture();
        true
    }

    fn poll(&self) -> String {
        let mut m = MODEL.lock().unwrap();
        if m.source != 0 {
            #[cfg(target_os = "macos")]
            let fg = win::foreground_window_no_pump();
            #[cfg(not(target_os = "macos"))]
            let fg = win::foreground_window();
            if fg != Some(win::to_hwnd(m.source)) {
                m.dismiss();
            } else if m.shared.bar_hwnd.load(Ordering::Acquire) == 0 {
                #[cfg(windows)]
                // SAFETY: only register our own non-activating tool window.
                unsafe {
                    if let Ok(hwnd) = FindWindowW(None, windows::core::w!("MioClip Actions")) {
                        let mut pid = 0;
                        GetWindowThreadProcessId(hwnd, Some(&mut pid));
                        if pid == std::process::id() {
                            m.shared.set_bar_hwnd(hwnd.0 as isize);
                        }
                    }
                }
            }
        }
        m.take_next_event()
    }

    fn dismiss(&self) {
        MODEL.lock().unwrap().dismiss();
    }

    fn dismiss_bar_keep_stream(&self, bubble_id: u64) {
        MODEL.lock().unwrap().dismiss_bar_keep_stream(bubble_id);
    }

    fn cancel_card_stream(&self, bubble_id: u64) {
        MODEL.lock().unwrap().cancel_card_stream(bubble_id);
    }

    fn cancel_running(&self) {
        let mut m = MODEL.lock().unwrap();
        if let Some(flag) = m.active_cancel.take() {
            flag.store(true, Ordering::Release);
        }
        m.dismiss();
    }

    fn cursor_pos_dip(&self) -> Option<(f32, f32)> {
        #[cfg(windows)]
        {
            let pt = win::cursor_pos();
            if let Some((x, y)) =
                screens::ScreenLayout::current().phys_point_to_logical((pt.x, pt.y))
            {
                return Some((x as f32, y as f32));
            }
            let scale = MODEL.lock().unwrap().last_scale.max(1.0);
            Some(((pt.x as f64 / scale) as f32, (pt.y as f64 / scale) as f32))
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let pt = win::cursor_pos();
            let scale = MODEL.lock().unwrap().last_scale.max(1.0);
            Some(((pt.x as f64 / scale) as f32, (pt.y as f64 / scale) as f32))
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            None
        }
    }

    fn position_overlay(&self, x: f32, y: f32, w: f32, h: f32) {
        #[cfg(target_os = "linux")]
        {
            let (scale, shared) = {
                let m = MODEL.lock().unwrap();
                (m.last_scale.max(1.0), m.shared.clone())
            };
            if let Some(xid) = win::position_overlay_window("MioClip Actions", x, y, w, h, scale) {
                shared.set_bar_hwnd(xid);
                return;
            }
            // Retry briefly for freshly-opened GTK 4 windows not yet mapped into X11.
            std::thread::spawn(move || {
                for delay_ms in [16u64, 32, 50, 60] {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                    if let Some(xid) =
                        win::position_overlay_window("MioClip Actions", x, y, w, h, scale)
                    {
                        shared.set_bar_hwnd(xid);
                        return;
                    }
                }
            });
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (x, y, w, h);
    }

    fn set_overlay_visual_rect(&self, rect: Option<[f32; 4]>) {
        #[cfg(target_os = "macos")]
        {
            let r = rect.map(|[l, t, r, b]| mioclip_core::Rect {
                left: l.floor() as i32,
                top: t.floor() as i32,
                right: r.ceil() as i32,
                bottom: b.ceil() as i32,
            });
            win::set_overlay_visual_rect(r);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = rect;
    }

    fn needs_accessibility_permission(&self) -> bool {
        #[cfg(all(target_os = "macos", debug_assertions))]
        if std::env::var_os("MIOCLIP_DEBUG_AX_UNTRUSTED").is_some() {
            return true;
        }
        #[cfg(target_os = "macos")]
        {
            !win::accessibility_trusted()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    fn open_accessibility_settings(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            std::thread::spawn(|| {
                let _ = win::open_accessibility_settings();
            });
            true
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    fn copy_text(&self, text: &str) -> bool {
        mioclip_core::capture::clipboard::write_text(text)
    }

    fn copy_image(
        &self,
        svg: Option<&str>,
        data_uri: Option<&str>,
        file_path: Option<&str>,
        size: Option<(f32, f32)>,
    ) -> bool {
        let svg = svg.map(str::to_owned);
        let data_uri = data_uri.map(str::to_owned);
        let file_path = file_path.map(str::to_owned);
        std::thread::spawn(move || {
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            if let Some(p) = file_path.as_deref()
                && is_gif_file(std::path::Path::new(p))
            {
                let path = std::path::Path::new(p);
                let _ = mioclip_core::capture::clipboard::write_file_drop(&[path]);
                return;
            }
            if let Some(uri) = data_uri.as_deref()
                && let Some(gif_bytes) = decode_gif_data_uri(uri)
            {
                #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
                {
                    if let Some(path) = stage_gif_for_clipboard(&gif_bytes) {
                        let _ =
                            mioclip_core::capture::clipboard::write_file_drop(&[path.as_path()]);
                    }
                    return;
                }
                #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
                {
                    let _ = gif_bytes;
                    return;
                }
            }
            let Some((rgba, w, h, png)) = rasterize_image_for_clipboard(
                svg.as_deref(),
                data_uri.as_deref(),
                file_path.as_deref(),
                size,
            ) else {
                return;
            };
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            {
                let _ = mioclip_core::capture::clipboard::write_image(&rgba, w, h, png.as_deref());
            }
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            {
                let _ = (rgba, w, h, png);
            }
        });
        true
    }

    fn paste_text(&self, text: &str) -> bool {
        let owned = text.to_owned();
        let (policy, source_hwnd) = {
            let mut m = MODEL.lock().unwrap();
            let src = m.source;
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            let policy = if src != 0 {
                let snap = win::window_snapshot(win::to_hwnd(src), None);
                m.compiled_rules.action_policy_for_window(&snap)
            } else {
                mioclip_core::manifest::ProcessActionPolicy::default()
            };
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            let policy = mioclip_core::manifest::ProcessActionPolicy::default();
            m.dismiss();
            (policy, src)
        };
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(40));
            #[cfg(windows)]
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            let _ = source_hwnd;
            let empty_opts = std::collections::HashMap::new();
            let inv = mioclip_exec::Invocation {
                full_text: &owned,
                matched: &owned,
                html: None,
                markdown: None,
                options: &empty_opts,
                boolean_options: None,
                number_options: None,
                item: None,
                modifiers: mioclip_ext::keycombo::Modifiers::default(),
                can_paste: true,
                can_cut: false,
                app_name: "",
                process: "",
                copy_shortcut: policy.copy_shortcut,
                paste_shortcut: policy.paste_shortcut,
                paste_settle_ms: policy.paste_settle_ms,
            };
            if let Err(e) =
                mioclip_exec::steps::after(mioclip_ext::Step::PasteResult, Some(&owned), &inv, true)
            {
                tracing::error!(error = %e, "click-to-paste from preview bubble failed");
            }
        });
        true
    }

    fn run(&self, revision: u32, index: u32) -> String {
        let (prepared, cancel) = {
            let mut m = MODEL.lock().unwrap();
            let Some(prep) = m.prepare_action(revision, index) else {
                return "ignored".into();
            };
            let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
            m.active_cancel = Some(Arc::clone(&flag));
            (prep, flag)
        };
        match prepared {
            PreparedAction::RunJob {
                job,
                modifiers,
                stay,
                anchor,
                prev_view,
                parent_index,
                ..
            } => {
                std::thread::spawn(move || {
                    let pv = Some(prev_view);
                    let c_fb = Arc::clone(&cancel);
                    let c_live = Arc::clone(&cancel);
                    let live_cb: mioclip_exec::LiveShowCallback =
                        Arc::new(move |text, pastable, large, preview, window| {
                            let _ = deliver_feedback(
                                anchor,
                                None,
                                parent_index,
                                &c_live,
                                action_runner::ActionFeedback::Result {
                                    text,
                                    pastable,
                                    large,
                                    preview,
                                    window,
                                },
                            );
                        });
                    mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                        mioclip_exec::with_live_show(live_cb, || {
                            action_runner::run_job_with_callbacks(
                                job,
                                modifiers,
                                |_| {},
                                move |fb| {
                                    let _ = deliver_feedback(anchor, pv, parent_index, &c_fb, fb);
                                },
                            );
                        });
                    });
                });
                if stay { "stay".into() } else { "done".into() }
            }
            PreparedAction::InstallSnippet => "done".into(),
            PreparedAction::RunModule {
                target,
                full_text,
                matched,
                html,
                can_paste,
                can_cut,
                process,
                policy,
                modifiers,
                stay,
                anchor,
                prev_view,
                parent_index,
            } => {
                std::thread::spawn(move || {
                    let pv = Some(prev_view);
                    let c_fb = Arc::clone(&cancel);
                    let c_live = Arc::clone(&cancel);
                    let live_cb: mioclip_exec::LiveShowCallback =
                        Arc::new(move |text, pastable, large, preview, window| {
                            let _ = deliver_feedback(
                                anchor,
                                None,
                                parent_index,
                                &c_live,
                                action_runner::ActionFeedback::Result {
                                    text,
                                    pastable,
                                    large,
                                    preview,
                                    window,
                                },
                            );
                        });
                    mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                        mioclip_exec::with_live_show(live_cb, || {
                            action_runner::run_module_action_with_callbacks(
                                &target,
                                &full_text,
                                &matched,
                                html.as_deref(),
                                can_paste,
                                can_cut,
                                &process,
                                policy,
                                modifiers,
                                move |fb| {
                                    let _ = deliver_feedback(anchor, pv, parent_index, &c_fb, fb);
                                },
                            );
                        });
                    });
                });
                if stay { "stay".into() } else { "done".into() }
            }
        }
    }

    fn run_async(&self, revision: u32, index: u32) -> LocalBoxFuture<'static, String> {
        let prepared = {
            let mut m = MODEL.lock().unwrap();
            m.prepare_action(revision, index).map(|prep| {
                let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
                m.active_cancel = Some(Arc::clone(&flag));
                m.next_bubble_id = m.next_bubble_id.wrapping_add(1).max(1);
                let bubble_id = m.next_bubble_id;
                let maybe_ctx = match &prep {
                    PreparedAction::RunModule {
                        target,
                        full_text,
                        matched,
                        can_paste,
                        can_cut,
                        process,
                        policy,
                        ..
                    } => Some(action_runner::CardExecContext {
                        extension_id: target.extension_id.clone(),
                        base_dir: target.base.clone(),
                        script_source: target.source.clone(),
                        is_module: true,
                        options: Arc::clone(&target.offer.options),
                        boolean_options: Arc::clone(&target.offer.boolean_options),
                        number_options: Arc::clone(&target.offer.number_options),
                        secret_options: Arc::clone(&target.offer.secret_options),
                        item: target.offer.item.as_deref().cloned(),
                        full_text: full_text.clone(),
                        matched: matched.clone(),
                        can_paste: *can_paste,
                        can_cut: *can_cut,
                        process: process.clone(),
                        policy: *policy,
                    }),
                    PreparedAction::RunJob { job, .. } => {
                        job.active_offer()
                            .and_then(|offer| match &offer.action.kind {
                                mioclip_ext::runtime::CompiledKind::JavaScript { source } => {
                                    let opts = if !offer.options.is_empty() {
                                        Arc::clone(&offer.options)
                                    } else {
                                        Arc::clone(&job.options)
                                    };
                                    Some(action_runner::CardExecContext {
                                        extension_id: offer.extension_id.clone(),
                                        base_dir: offer.action.base.clone(),
                                        script_source: source.clone(),
                                        is_module: false,
                                        options: opts,
                                        boolean_options: Arc::clone(&offer.boolean_options),
                                        number_options: Arc::clone(&offer.number_options),
                                        secret_options: Arc::clone(&offer.secret_options),
                                        item: offer.item.as_deref().cloned(),
                                        full_text: job.full_text.clone(),
                                        matched: job.text.clone(),
                                        can_paste: job.can_paste,
                                        can_cut: job.can_cut,
                                        process: job.process.clone(),
                                        policy: job.policy,
                                    })
                                }
                                mioclip_ext::runtime::CompiledKind::Module { source } => {
                                    Some(action_runner::CardExecContext {
                                        extension_id: offer.extension_id.clone(),
                                        base_dir: offer.action.base.clone(),
                                        script_source: source.clone(),
                                        is_module: true,
                                        options: Arc::clone(&offer.options),
                                        boolean_options: Arc::clone(&offer.boolean_options),
                                        number_options: Arc::clone(&offer.number_options),
                                        secret_options: Arc::clone(&offer.secret_options),
                                        item: offer.item.as_deref().cloned(),
                                        full_text: job.full_text.clone(),
                                        matched: job.text.clone(),
                                        can_paste: job.can_paste,
                                        can_cut: job.can_cut,
                                        process: job.process.clone(),
                                        policy: job.policy,
                                    })
                                }
                                _ => None,
                            })
                    }
                    PreparedAction::InstallSnippet => None,
                };
                if let Some(ctx) = maybe_ctx {
                    m.card_contexts.push((bubble_id, ctx));
                    while m.card_contexts.len() > 16 {
                        let Some(evict_idx) = m
                            .card_contexts
                            .iter()
                            .position(|(id, _)| !m.pinned_card_ids.contains(id))
                        else {
                            break;
                        };
                        let (evicted, _) = m.card_contexts.remove(evict_idx);
                        m.card_cancels.remove(&evicted);
                    }
                }
                (prep, flag, bubble_id)
            })
        };
        Box::pin(async move {
            let Some((prepared, cancel, bubble_id)) = prepared else {
                return "ignored".into();
            };
            match prepared {
                PreparedAction::InstallSnippet => "done".into(),
                PreparedAction::RunModule {
                    target,
                    full_text,
                    matched,
                    html,
                    can_paste,
                    can_cut,
                    process,
                    policy,
                    modifiers,
                    stay,
                    anchor,
                    prev_view,
                    parent_index,
                } => {
                    let (tx, rx) = async_channel::bounded::<&'static str>(1);
                    std::thread::spawn(move || {
                        let pv = Some(prev_view);
                        let c_fb = Arc::clone(&cancel);
                        let c_done = Arc::clone(&cancel);
                        let feedback_delivered =
                            Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let fb_flag = Arc::clone(&feedback_delivered);
                        let c_live = Arc::clone(&cancel);
                        let fb_live = Arc::clone(&feedback_delivered);
                        let live_cb: mioclip_exec::LiveShowCallback =
                            Arc::new(move |text, pastable, large, preview, window| {
                                if deliver_feedback_with_bubble(
                                    anchor,
                                    None,
                                    parent_index,
                                    bubble_id,
                                    &c_live,
                                    action_runner::ActionFeedback::Result {
                                        text,
                                        pastable,
                                        large,
                                        preview,
                                        window,
                                    },
                                ) {
                                    fb_live.store(true, Ordering::Release);
                                }
                            });
                        let c_card = Arc::clone(&cancel);
                        let fb_card = Arc::clone(&feedback_delivered);
                        let exec_id = {
                            let mut m = MODEL.lock().unwrap();
                            let id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
                            m.next_exec_id = m.next_exec_id.saturating_add(1);
                            id
                        };
                        let seq_card = std::sync::atomic::AtomicU64::new(1);
                        let live_card_cb: mioclip_exec::LiveCardCallback =
                            Arc::new(move |upd, ign| {
                                let seq = seq_card.fetch_add(1, Ordering::AcqRel);
                                match upd {
                                    mioclip_exec::ui::UiUpdate::Replace { doc }
                                        if !fb_card.load(Ordering::Acquire) =>
                                    {
                                        if deliver_feedback_with_bubble(
                                            anchor,
                                            None,
                                            parent_index,
                                            bubble_id,
                                            &c_card,
                                            action_runner::ActionFeedback::Card { doc },
                                        ) {
                                            fb_card.store(true, Ordering::Release);
                                        }
                                    }
                                    other => {
                                        let env = mioclip_exec::ui::UiEnvelope {
                                            window_id: mioclip_exec::ui::WindowId(bubble_id),
                                            view_id: mioclip_exec::ui::ViewId(1),
                                            generation: 1,
                                            execution_id: exec_id,
                                            sequence: seq,
                                            update: other,
                                            single_entry_ignore_missing: ign,
                                        };
                                        let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                                    }
                                }
                            });
                        mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                            mioclip_exec::with_live_show(live_cb, || {
                                mioclip_exec::with_live_card(live_card_cb, || {
                                    action_runner::run_module_action_with_callbacks(
                                        &target,
                                        &full_text,
                                        &matched,
                                        html.as_deref(),
                                        can_paste,
                                        can_cut,
                                        &process,
                                        policy,
                                        modifiers,
                                        move |fb| {
                                            if deliver_feedback_with_bubble(
                                                anchor,
                                                pv,
                                                parent_index,
                                                bubble_id,
                                                &c_fb,
                                                fb,
                                            ) {
                                                fb_flag.store(true, Ordering::Release);
                                            }
                                        },
                                    );
                                });
                            });
                        });
                        if !feedback_delivered.load(Ordering::Acquire) && !stay {
                            let mut m = MODEL.lock().unwrap();
                            if m.active_cancel
                                .as_ref()
                                .is_some_and(|a| Arc::ptr_eq(a, &c_done))
                            {
                                m.active_cancel = None;
                            }
                            if m.source == 0 && m.buttons.is_empty() {
                                m.shared.set_bar_hwnd(0);
                                mioclip_core::hook::MouseHook::set_bar_active(false);
                            }
                        }
                        let code = if c_done.load(Ordering::Acquire) {
                            "cancelled"
                        } else if feedback_delivered.load(Ordering::Acquire) {
                            "feedback"
                        } else if stay {
                            "stay"
                        } else {
                            "done"
                        };
                        let _ = tx.send_blocking(code);
                    });
                    rx.recv().await.unwrap_or("done").to_owned()
                }
                PreparedAction::RunJob {
                    job,
                    modifiers,
                    stay,
                    needs_deferred_wait,
                    anchor,
                    prev_view,
                    parent_index,
                } => {
                    let is_async_job = job
                        .inline_offer
                        .as_deref()
                        .or_else(|| job.actions.get(job.index))
                        .is_some_and(|o| is_async_script_action(&o.action));
                    let wait_completion = needs_deferred_wait || is_async_job;
                    if !wait_completion {
                        std::thread::spawn(move || {
                            let pv = Some(prev_view);
                            let c_fb = Arc::clone(&cancel);
                            let c_live = Arc::clone(&cancel);
                            let live_cb: mioclip_exec::LiveShowCallback =
                                Arc::new(move |text, pastable, large, preview, window| {
                                    let _ = deliver_feedback_with_bubble(
                                        anchor,
                                        None,
                                        parent_index,
                                        bubble_id,
                                        &c_live,
                                        action_runner::ActionFeedback::Result {
                                            text,
                                            pastable,
                                            large,
                                            preview,
                                            window,
                                        },
                                    );
                                });
                            let c_card = Arc::clone(&cancel);
                            let delivered_init = std::sync::atomic::AtomicBool::new(false);
                            let exec_id = {
                                let mut m = MODEL.lock().unwrap();
                                let id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
                                m.next_exec_id = m.next_exec_id.saturating_add(1);
                                id
                            };
                            let seq_card = std::sync::atomic::AtomicU64::new(1);
                            let live_card_cb: mioclip_exec::LiveCardCallback =
                                Arc::new(move |upd, ign| {
                                    let seq = seq_card.fetch_add(1, Ordering::AcqRel);
                                    match upd {
                                        mioclip_exec::ui::UiUpdate::Replace { doc }
                                            if !delivered_init.load(Ordering::Acquire) =>
                                        {
                                            if deliver_feedback_with_bubble(
                                                anchor,
                                                None,
                                                parent_index,
                                                bubble_id,
                                                &c_card,
                                                action_runner::ActionFeedback::Card { doc },
                                            ) {
                                                delivered_init.store(true, Ordering::Release);
                                            }
                                        }
                                        other => {
                                            let env = mioclip_exec::ui::UiEnvelope {
                                                window_id: mioclip_exec::ui::WindowId(bubble_id),
                                                view_id: mioclip_exec::ui::ViewId(1),
                                                generation: 1,
                                                execution_id: exec_id,
                                                sequence: seq,
                                                update: other,
                                                single_entry_ignore_missing: ign,
                                            };
                                            let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                                        }
                                    }
                                });
                            mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                                mioclip_exec::with_live_show(live_cb, || {
                                    mioclip_exec::with_live_card(live_card_cb, || {
                                        action_runner::run_job_with_callbacks(
                                            job,
                                            modifiers,
                                            |_| {},
                                            move |fb| {
                                                let _ = deliver_feedback_with_bubble(
                                                    anchor,
                                                    pv,
                                                    parent_index,
                                                    bubble_id,
                                                    &c_fb,
                                                    fb,
                                                );
                                            },
                                        );
                                    });
                                });
                            });
                        });
                        return if stay { "stay".into() } else { "done".into() };
                    }
                    let (tx, rx) = async_channel::bounded::<&'static str>(1);
                    std::thread::spawn(move || {
                        let pv = Some(prev_view);
                        let c_fb = Arc::clone(&cancel);
                        let c_done = Arc::clone(&cancel);
                        let sent = Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let sent_ready = Arc::clone(&sent);
                        let tx_ready = tx.clone();
                        let feedback_delivered =
                            Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let fb_flag = Arc::clone(&feedback_delivered);
                        let c_live = Arc::clone(&cancel);
                        let fb_live = Arc::clone(&feedback_delivered);
                        let live_cb: mioclip_exec::LiveShowCallback =
                            Arc::new(move |text, pastable, large, preview, window| {
                                if deliver_feedback_with_bubble(
                                    anchor,
                                    None,
                                    parent_index,
                                    bubble_id,
                                    &c_live,
                                    action_runner::ActionFeedback::Result {
                                        text,
                                        pastable,
                                        large,
                                        preview,
                                        window,
                                    },
                                ) {
                                    fb_live.store(true, Ordering::Release);
                                }
                            });
                        let c_card = Arc::clone(&cancel);
                        let fb_card = Arc::clone(&feedback_delivered);
                        let exec_id = {
                            let mut m = MODEL.lock().unwrap();
                            let id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
                            m.next_exec_id = m.next_exec_id.saturating_add(1);
                            id
                        };
                        let seq_card = std::sync::atomic::AtomicU64::new(1);
                        let live_card_cb: mioclip_exec::LiveCardCallback =
                            Arc::new(move |upd, ign| {
                                let seq = seq_card.fetch_add(1, Ordering::AcqRel);
                                match upd {
                                    mioclip_exec::ui::UiUpdate::Replace { doc }
                                        if !fb_card.load(Ordering::Acquire) =>
                                    {
                                        if deliver_feedback_with_bubble(
                                            anchor,
                                            None,
                                            parent_index,
                                            bubble_id,
                                            &c_card,
                                            action_runner::ActionFeedback::Card { doc },
                                        ) {
                                            fb_card.store(true, Ordering::Release);
                                        }
                                    }
                                    other => {
                                        let env = mioclip_exec::ui::UiEnvelope {
                                            window_id: mioclip_exec::ui::WindowId(bubble_id),
                                            view_id: mioclip_exec::ui::ViewId(1),
                                            generation: 1,
                                            execution_id: exec_id,
                                            sequence: seq,
                                            update: other,
                                            single_entry_ignore_missing: ign,
                                        };
                                        let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                                    }
                                }
                            });
                        mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                            mioclip_exec::with_live_show(live_cb, || {
                                mioclip_exec::with_live_card(live_card_cb, || {
                                    action_runner::run_job_with_callbacks(
                                        job,
                                        modifiers,
                                        move |ok| {
                                            if !ok && !sent_ready.swap(true, Ordering::AcqRel) {
                                                let _ = tx_ready.send_blocking("empty");
                                            }
                                        },
                                        move |fb| {
                                            if deliver_feedback_with_bubble(
                                                anchor,
                                                pv,
                                                parent_index,
                                                bubble_id,
                                                &c_fb,
                                                fb,
                                            ) {
                                                fb_flag.store(true, Ordering::Release);
                                            }
                                        },
                                    );
                                });
                            });
                        });
                        if !feedback_delivered.load(Ordering::Acquire) && !stay {
                            let mut m = MODEL.lock().unwrap();
                            if m.active_cancel
                                .as_ref()
                                .is_some_and(|a| Arc::ptr_eq(a, &c_done))
                            {
                                m.active_cancel = None;
                            }
                            if m.source == 0 && m.buttons.is_empty() {
                                m.shared.set_bar_hwnd(0);
                                mioclip_core::hook::MouseHook::set_bar_active(false);
                            }
                        }
                        if !sent.swap(true, Ordering::AcqRel) {
                            let code = if c_done.load(Ordering::Acquire) {
                                "cancelled"
                            } else if feedback_delivered.load(Ordering::Acquire) {
                                "feedback"
                            } else if stay {
                                "stay"
                            } else {
                                "done"
                            };
                            let _ = tx.send_blocking(code);
                        }
                    });
                    rx.recv().await.unwrap_or("empty").to_owned()
                }
            }
        })
    }

    fn wait_event(&self) -> LocalBoxFuture<'static, Result<String, String>> {
        Box::pin(async move {
            loop {
                {
                    let mut m = MODEL.lock().unwrap();
                    let ev = m.take_next_event();
                    if !ev.is_empty() {
                        return Ok(ev);
                    }
                    if !m.pending_ui_envelopes.is_empty() {
                        return Ok(String::new());
                    }
                }
                EVENT_WAITER.wait().await;
            }
        })
    }

    fn open_folder(&self) -> bool {
        let Some(path) = settings::extensions_dir() else {
            return false;
        };
        mioclip_exec::open_dir_in_default_manager(path)
    }

    fn running_apps(&self, all: bool) -> Vec<String> {
        let mut names: Vec<_> = win::enumerate_running_gui_apps(all)
            .into_iter()
            .map(|app| app.process_name)
            .collect();
        names.sort_by_key(|s| s.to_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names
    }

    fn take_launch_args(&self) -> Vec<String> {
        protocol::take_initial_links()
    }

    fn trim_memory(&self) {
        mioclip_core::win::trim_working_set();
    }

    fn usage_stats(&self, range: &str) -> UsageReport {
        let val = MODEL
            .lock()
            .unwrap()
            .stats
            .query_range(range, stats::LocalNow::now());
        serde_json::from_value(val).unwrap_or_default()
    }

    fn pick_file_path(&self, filters: String) -> LocalBoxFuture<'static, String> {
        Box::pin(async move {
            #[cfg(windows)]
            {
                blocking(move || {
                    let exts = parse_filter_extensions(&filters);
                    let mut filter_utf16: Vec<u16> = Vec::new();
                    if !exts.is_empty() {
                        let pattern = exts
                            .iter()
                            .map(|e| format!("*.{e}"))
                            .collect::<Vec<_>>()
                            .join(";");
                        let label = format!("Files ({pattern})");
                        filter_utf16.extend(label.encode_utf16());
                        filter_utf16.push(0);
                        filter_utf16.extend(pattern.encode_utf16());
                        filter_utf16.push(0);
                    }
                    filter_utf16.extend("All Files (*.*)\0*.*\0".encode_utf16());
                    filter_utf16.push(0);

                    let mut file_buf = vec![0u16; 4096];
                    let mut ofn = windows::Win32::UI::Controls::Dialogs::OPENFILENAMEW {
                        lStructSize: std::mem::size_of::<
                            windows::Win32::UI::Controls::Dialogs::OPENFILENAMEW,
                        >() as u32,
                        lpstrFilter: windows::core::PCWSTR(filter_utf16.as_ptr()),
                        lpstrFile: windows::core::PWSTR(file_buf.as_mut_ptr()),
                        nMaxFile: file_buf.len() as u32,
                        Flags: windows::Win32::UI::Controls::Dialogs::OFN_FILEMUSTEXIST
                            | windows::Win32::UI::Controls::Dialogs::OFN_PATHMUSTEXIST
                            | windows::Win32::UI::Controls::Dialogs::OFN_NOCHANGEDIR,
                        ..Default::default()
                    };
                    // SAFETY: filter_utf16 and file_buf outlive synchronous GetOpenFileNameW.
                    let ok = unsafe {
                        windows::Win32::UI::Controls::Dialogs::GetOpenFileNameW(&mut ofn).as_bool()
                    };
                    if ok {
                        let len = file_buf
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(file_buf.len());
                        String::from_utf16_lossy(&file_buf[..len])
                    } else {
                        String::new()
                    }
                })
                .await
                .unwrap_or_default()
            }
            #[cfg(target_os = "macos")]
            {
                blocking(move || {
                    let script = macos_choose_file_script(&filters);
                    let out = std::process::Command::new("osascript")
                        .args(["-e", &script])
                        .output()
                        .ok()?;
                    if !out.status.success() {
                        return None;
                    }
                    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    (!path.is_empty()).then_some(path)
                })
                .await
                .ok()
                .flatten()
                .unwrap_or_default()
            }
            #[cfg(target_os = "linux")]
            {
                blocking(move || {
                    let exts = parse_filter_extensions(&filters);
                    let mut zenity = std::process::Command::new("zenity");
                    zenity.arg("--file-selection");
                    if !exts.is_empty() {
                        let pattern = exts
                            .iter()
                            .map(|e| format!("*.{e}"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        zenity.arg(format!("--file-filter=Files ({pattern}) | {pattern}"));
                        zenity.arg("--file-filter=All files | *");
                    }
                    if let Ok(out) = zenity.output()
                        && out.status.success()
                    {
                        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if !path.is_empty() {
                            return Some(path);
                        }
                    }
                    let mut kdialog = std::process::Command::new("kdialog");
                    kdialog.arg("--getopenfilename").arg(".");
                    if !exts.is_empty() {
                        let pattern = exts
                            .iter()
                            .map(|e| format!("*.{e}"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        kdialog.arg(pattern);
                    }
                    let out = kdialog.output().ok()?;
                    if !out.status.success() {
                        return None;
                    }
                    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    (!path.is_empty()).then_some(path)
                })
                .await
                .ok()
                .flatten()
                .unwrap_or_default()
            }
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            {
                let _ = filters;
                String::new()
            }
        })
    }

    fn prepare_install(
        &self,
        kind: String,
        value: String,
    ) -> LocalBoxFuture<'static, Result<InstallPreview, String>> {
        Box::pin(async move {
            let raw =
                blocking(move || install::prepare(&kind, value).map_err(|e| format!("{e:#}")))
                    .await
                    .map_err(|e| e.to_string())??;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        })
    }

    fn finish_install(
        &self,
        ticket: String,
        confirm: bool,
    ) -> LocalBoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            blocking(move || install::finish(&ticket, confirm).map_err(|e| format!("{e:#}")))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn prepare_update_all(&self) -> LocalBoxFuture<'static, Result<BatchUpdatePreview, String>> {
        Box::pin(async move {
            let raw = blocking(|| install::prepare_update_all().map_err(|e| format!("{e:#}")))
                .await
                .map_err(|e| e.to_string())??;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        })
    }

    fn finish_update_all(
        &self,
        ticket: String,
        confirm: bool,
        selected_ids: Vec<String>,
    ) -> LocalBoxFuture<'static, Result<BatchUpdateResult, String>> {
        Box::pin(async move {
            let raw = blocking(move || {
                install::finish_update_all(&ticket, confirm, &selected_ids)
                    .map_err(|e| format!("{e:#}"))
            })
            .await
            .map_err(|e| e.to_string())??;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        })
    }

    fn uninstall_extension(&self, id: String) -> LocalBoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            blocking(move || install::uninstall(&id).map_err(|e| format!("{e:#}")))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn fetch_store_catalog(
        &self,
        force: bool,
    ) -> LocalBoxFuture<'static, Result<StoreCatalog, String>> {
        let (priority, custom_sources) = {
            let m = MODEL.lock().unwrap();
            let priority = m
                .prefs
                .extra
                .get("update priority")
                .and_then(|v| v.as_str())
                .filter(|s| *s == "official")
                .unwrap_or("mirror")
                .to_owned();
            (priority, m.prefs.store_sources.clone())
        };
        Box::pin(async move {
            blocking(move || store::fetch_catalog(force, &priority, &custom_sources))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn save_store_source(
        &self,
        id: Option<String>,
        name: String,
        url: String,
        enabled: Option<bool>,
    ) -> Result<String, String> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err("请输入源名称 / Please enter a source name".to_owned());
        }
        let normalized_url = store::validate_store_url(&url)?;
        let mut m = MODEL.lock().unwrap();
        let mut next = m.prefs.clone();
        let editing_id = id.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        if editing_id
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case(store::OFFICIAL_SOURCE_ID))
        {
            return Err("官方源不可修改 / Official source cannot be modified".to_owned());
        }
        if next
            .store_sources
            .iter()
            .any(|s| s.url == normalized_url && editing_id.as_deref() != Some(&s.id))
        {
            return Err("该商店源 URL 已存在 / Source URL already exists".to_owned());
        }
        let saved_id = if let Some(eid) = editing_id {
            let target = next
                .store_sources
                .iter_mut()
                .find(|s| s.id == eid)
                .ok_or_else(|| "找不到该商店源 / Store source not found".to_owned())?;
            target.name = name;
            if target.url != normalized_url {
                store::delete_source_cache(&eid);
            }
            target.url = normalized_url;
            if let Some(en) = enabled {
                target.enabled = en;
            }
            eid
        } else {
            let base_id = store::make_source_id(&normalized_url);
            let mut new_id = base_id.clone();
            let mut suffix = 2u32;
            while next.store_sources.iter().any(|s| s.id == new_id) {
                new_id = format!("{base_id}-{suffix}");
                suffix += 1;
            }
            next.store_sources
                .push(mioclip_runtime::settings::StoreSourceConfig {
                    id: new_id.clone(),
                    name,
                    url: normalized_url,
                    enabled: enabled.unwrap_or(true),
                });
            new_id
        };
        next.save(&settings::config_path().ok_or("找不到配置目录")?)
            .map_err(|e| e.to_string())?;
        m.prefs = next;
        store::invalidate_memory_cache();
        Ok(saved_id)
    }

    fn toggle_store_source(&self, id: String, enabled: bool) -> Result<(), String> {
        let mut m = MODEL.lock().unwrap();
        let mut next = m.prefs.clone();
        let target = next
            .store_sources
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| "找不到该商店源 / Store source not found".to_owned())?;
        target.enabled = enabled;
        next.save(&settings::config_path().ok_or("找不到配置目录")?)
            .map_err(|e| e.to_string())?;
        m.prefs = next;
        store::invalidate_memory_cache();
        Ok(())
    }

    fn delete_store_source(&self, id: String) -> Result<(), String> {
        let mut m = MODEL.lock().unwrap();
        let mut next = m.prefs.clone();
        let before = next.store_sources.len();
        next.store_sources.retain(|s| s.id != id);
        if next.store_sources.len() == before {
            return Err("找不到该商店源 / Store source not found".to_owned());
        }
        next.save(&settings::config_path().ok_or("找不到配置目录")?)
            .map_err(|e| e.to_string())?;
        m.prefs = next;
        store::delete_source_cache(&id);
        store::invalidate_memory_cache();
        Ok(())
    }

    fn probe_store_source(
        &self,
        url: String,
    ) -> LocalBoxFuture<'static, Result<StoreSourceProbeResult, String>> {
        let priority = MODEL
            .lock()
            .unwrap()
            .prefs
            .extra
            .get("update priority")
            .and_then(|v| v.as_str())
            .filter(|s| *s == "official")
            .unwrap_or("mirror")
            .to_owned();
        Box::pin(async move {
            blocking(move || store::probe_source(&url, &priority))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn install_store_extension(
        &self,
        download_url: String,
        expected_id: String,
    ) -> LocalBoxFuture<'static, Result<StoreInstallResult, String>> {
        Box::pin(async move {
            blocking(move || {
                install::install_from_store(download_url, Some(expected_id))
                    .map_err(|e| format!("{e:#}"))
            })
            .await
            .map_err(|e| e.to_string())?
        })
    }

    fn probe_subscription(
        &self,
        kind: String,
        value: String,
    ) -> LocalBoxFuture<'static, Result<SubProbePreview, String>> {
        Box::pin(async move {
            let raw = sub_bridge::probe(kind, value).await?;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        })
    }

    fn confirm_subscription(&self, ticket: String, selected_json: String, confirm: bool) -> String {
        sub_bridge::confirm(ticket, selected_json, confirm)
    }

    fn sync_subscriptions(
        &self,
        id: String,
        force: bool,
    ) -> LocalBoxFuture<'static, Result<SyncResult, String>> {
        Box::pin(async move {
            let raw = sub_bridge::sync(id, force).await?;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        })
    }

    fn mutate_subscription(
        &self,
        action: String,
        id: String,
        value: String,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            let _ = sub_bridge::mutate(action, id, value, enabled).await?;
            Ok(())
        })
    }

    fn pick_save_backup_path(&self, default_name: String) -> LocalBoxFuture<'static, String> {
        Box::pin(async move {
            blocking(move || backup::pick_save_backup_path(&default_name))
                .await
                .unwrap_or_default()
        })
    }

    fn export_local_backup(
        &self,
        path: String,
        include_secrets: bool,
    ) -> LocalBoxFuture<'static, Result<BackupSummary, String>> {
        Box::pin(async move {
            blocking(move || backup::export_local(&path, include_secrets))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn inspect_local_backup(
        &self,
        path: String,
    ) -> LocalBoxFuture<'static, Result<BackupPreview, String>> {
        Box::pin(async move {
            blocking(move || backup::inspect_local(&path))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn restore_local_backup(
        &self,
        path: String,
    ) -> LocalBoxFuture<'static, Result<BackupRestoreReport, String>> {
        Box::pin(async move {
            blocking(move || backup::restore_local(&path))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn load_cloud_sync_config(&self) -> CloudSyncPublicConfig {
        backup::load_public_config()
    }

    fn save_cloud_sync_config(
        &self,
        input: SaveCloudSyncInput,
    ) -> LocalBoxFuture<'static, Result<CloudSyncPublicConfig, String>> {
        Box::pin(async move {
            blocking(move || backup::save_config(input))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn test_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<CloudTestReport, String>> {
        Box::pin(async move {
            blocking(move || backup::test_cloud(&provider))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn upload_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<CloudUploadReport, String>> {
        Box::pin(async move {
            blocking(move || backup::upload_cloud(&provider))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn inspect_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<BackupPreview, String>> {
        Box::pin(async move {
            blocking(move || backup::inspect_cloud(&provider))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn restore_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<BackupRestoreReport, String>> {
        Box::pin(async move {
            blocking(move || backup::restore_cloud(&provider))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn clear_cloud_sync(&self, provider: String) -> LocalBoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            blocking(move || backup::clear_cloud(&provider))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn open_data_dir(&self) -> Result<(), String> {
        backup::open_data_dir()
    }

    fn extension_data_bytes(&self, id: &str) -> u64 {
        let Some(cache_base) = settings::extension_cache_dir() else {
            return 0;
        };
        mioclip_exec::storage::extension_cache_bytes(&cache_base, id)
    }

    fn clear_extension_data(&self, id: &str) -> Result<u64, String> {
        let Some(cache_base) = settings::extension_cache_dir() else {
            return Err("找不到本地缓存目录".into());
        };
        mioclip_exec::storage::clear_extension_cache(&cache_base, id)
    }

    fn extension_source(&self, id: &str) -> Result<ExtensionSourceView, String> {
        let m = MODEL.lock().unwrap();
        let entry = m
            .entries
            .iter()
            .find(|e| entry_id(e) == id)
            .ok_or_else(|| "找不到该扩展".to_owned())?;
        extensions::read_extension_source(entry)
    }

    fn open_extension_folder(&self, id: &str) -> Result<(), String> {
        let dir = {
            let m = MODEL.lock().unwrap();
            let entry = m
                .entries
                .iter()
                .find(|e| entry_id(e) == id)
                .ok_or_else(|| "找不到该扩展".to_owned())?;
            extensions::extension_dir_path(entry)?
        };
        if mioclip_exec::open_dir_in_default_manager(dir) {
            Ok(())
        } else {
            Err("无法打开扩展目录".into())
        }
    }

    fn diagnostic_log_path(&self) -> String {
        mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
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
        let path = mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
            .ok_or_else(|| "找不到日志目录".to_owned())?;
        mioclip_core::diag_log::read_log_tail(&path, max_bytes, min_level, scope, query)
    }

    fn clear_diagnostic_log(&self) -> Result<(), String> {
        let path = mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
            .ok_or_else(|| "找不到日志目录".to_owned())?;
        mioclip_core::diag_log::clear_log_file(&path);
        Ok(())
    }

    fn open_diagnostic_log(&self) -> Result<(), String> {
        let path = mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
            .ok_or_else(|| "找不到日志目录".to_owned())?;
        let opened = if path.exists() {
            mioclip_exec::open_path_in_default_app(&path.to_string_lossy())
        } else if let Some(parent) = path.parent() {
            mioclip_exec::open_dir_in_default_manager(parent.to_path_buf())
        } else {
            false
        };
        if opened {
            Ok(())
        } else {
            Err("无法打开日志文件".into())
        }
    }

    fn dispatch_card_event(
        &self,
        bubble_id: u64,
        view_id: mioclip_exec::ui::ViewId,
        generation: u64,
        _source_key: Option<String>,
        event: mioclip_exec::card::CardEventPayload,
    ) -> async_channel::Receiver<CardStreamEvent> {
        let (tx, rx) = async_channel::bounded(64);
        let entry = {
            let mut m = MODEL.lock().unwrap();
            let ctx = m
                .card_contexts
                .iter()
                .find(|(id, _)| *id == bubble_id)
                .map(|(_, c)| c.clone());
            if let Some(prev) = m.card_cancels.remove(&bubble_id) {
                prev.store(true, Ordering::Release);
            }
            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
            m.card_cancels.insert(bubble_id, Arc::clone(&cancel));
            let exec_id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
            m.next_exec_id = m.next_exec_id.saturating_add(1);
            ctx.map(|c| (c, cancel, exec_id))
        };
        let Some((ctx, cancel, exec_id)) = entry else {
            return rx;
        };
        std::thread::spawn(move || {
            let tx_live = tx.clone();
            let c_live = Arc::clone(&cancel);
            let seq = std::sync::atomic::AtomicU64::new(1);
            let live_cb: mioclip_exec::LiveCardCallback = Arc::new(move |upd, ign| {
                let s = seq.fetch_add(1, Ordering::AcqRel);
                let env = mioclip_exec::ui::UiEnvelope {
                    window_id: mioclip_exec::ui::WindowId(bubble_id),
                    view_id,
                    generation,
                    execution_id: exec_id,
                    sequence: s,
                    update: upd,
                    single_entry_ignore_missing: ign,
                };
                let _ = send_card_stream_cancelable(
                    &tx_live,
                    CardStreamEvent::Envelope(Box::new(env)),
                    &c_live,
                );
            });
            let tx_fb = tx.clone();
            let c_fb = Arc::clone(&cancel);
            let fb_seq = std::sync::atomic::AtomicU64::new(1_000_000);
            mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                mioclip_exec::with_live_card(live_cb, || {
                    action_runner::run_card_event_with_callbacks(&ctx, &event, move |fb| {
                        if c_fb.load(Ordering::Acquire) {
                            return;
                        }
                        match fb {
                            action_runner::ActionFeedback::Card { doc } => {
                                let s = fb_seq.fetch_add(1, Ordering::AcqRel);
                                let env = mioclip_exec::ui::UiEnvelope {
                                    window_id: mioclip_exec::ui::WindowId(bubble_id),
                                    view_id,
                                    generation,
                                    execution_id: exec_id,
                                    sequence: s,
                                    update: mioclip_exec::ui::UiUpdate::Replace { doc },
                                    single_entry_ignore_missing: false,
                                };
                                let _ = send_card_stream_cancelable(
                                    &tx_fb,
                                    CardStreamEvent::Envelope(Box::new(env)),
                                    &c_fb,
                                );
                            }
                            action_runner::ActionFeedback::Error { message } => {
                                let _ = send_card_stream_cancelable(
                                    &tx_fb,
                                    CardStreamEvent::Error(message),
                                    &c_fb,
                                );
                            }
                            _ => {}
                        }
                    });
                });
            });
            let _ = tx.try_send(CardStreamEvent::Done);
        });
        rx
    }

    fn take_next_ui_envelope(&self) -> Option<mioclip_exec::ui::UiEnvelope> {
        MODEL.lock().unwrap().pop_next_ui_envelope()
    }

    fn open_extension_settings_ui(
        &self,
        ext_id: &str,
        session_id: u64,
    ) -> async_channel::Receiver<CardStreamEvent> {
        run_settings_ui_channel(ext_id, session_id, mioclip_exec::ui::ViewId(1), 1, None)
    }

    fn dispatch_extension_settings_event(
        &self,
        ext_id: &str,
        session_id: u64,
        view_id: mioclip_exec::ui::ViewId,
        generation: u64,
        event: mioclip_exec::card::CardEventPayload,
    ) -> async_channel::Receiver<CardStreamEvent> {
        run_settings_ui_channel(ext_id, session_id, view_id, generation, Some(event))
    }

    fn speak_text(&self, text: &str, lang: Option<&str>) -> Result<(), String> {
        let t = text.to_owned();
        let l = lang.map(str::to_owned);
        std::thread::spawn(move || {
            if let Err(e) = mioclip_exec::speak::speak_text(&t, l.as_deref()) {
                tracing::warn!(error = %e, "speak_text failed");
            }
        });
        Ok(())
    }

    fn play_audio_url(&self, url: &str) -> Result<(), String> {
        let u = url.to_owned();
        std::thread::spawn(move || {
            if let Err(e) = mioclip_exec::speak::play_audio_url(&u) {
                tracing::warn!(error = %e, "play_audio_url failed");
            }
        });
        Ok(())
    }

    fn open_external_url(&self, url: &str) -> bool {
        mioclip_exec::open_url(url).is_ok()
    }

    fn set_card_pinned_alive(&self, bubble_id: u64, alive: bool) {
        if bubble_id == 0 {
            return;
        }
        let mut m = MODEL.lock().unwrap();
        if alive {
            m.pinned_card_ids.insert(bubble_id);
        } else {
            m.pinned_card_ids.remove(&bubble_id);
            if let Some(cancel) = m.card_cancels.remove(&bubble_id) {
                cancel.store(true, Ordering::Release);
            }
            // Keep closed window context in the bounded LRU so tray recall stays interactive.
            while m.card_contexts.len() > 16 {
                let Some(evict_idx) = m
                    .card_contexts
                    .iter()
                    .position(|(id, _)| *id != bubble_id && !m.pinned_card_ids.contains(id))
                    .or_else(|| {
                        m.card_contexts
                            .iter()
                            .position(|(id, _)| !m.pinned_card_ids.contains(id))
                    })
                else {
                    break;
                };
                let (evicted, _) = m.card_contexts.remove(evict_idx);
                m.card_cancels.remove(&evicted);
            }
        }
    }

    fn card_extension_id(&self, bubble_id: u64) -> Option<String> {
        let m = MODEL.lock().unwrap();
        m.card_contexts
            .iter()
            .find(|(id, _)| *id == bubble_id)
            .map(|(_, ctx)| ctx.extension_id.clone())
    }

    fn remembered_window_bounds(
        &self,
        bubble_id: u64,
        slot_key: &str,
    ) -> Option<RememberedWindowBounds> {
        let trimmed = slot_key.trim();
        if bubble_id == 0 || trimmed.is_empty() {
            return None;
        }
        let m = MODEL.lock().unwrap();
        let ext_id = m
            .card_contexts
            .iter()
            .find(|(id, _)| *id == bubble_id)
            .map(|(_, ctx)| ctx.extension_id.as_str())?;
        let key = format!("{ext_id}::{trimmed}");
        m.window_positions.get(&key).copied()
    }

    fn save_remembered_window_bounds(
        &self,
        bubble_id: u64,
        slot_key: &str,
        bounds: RememberedWindowBounds,
    ) {
        let trimmed = slot_key.trim();
        if bubble_id == 0
            || trimmed.is_empty()
            || !bounds.x.is_finite()
            || !bounds.y.is_finite()
            || bounds.w.is_some_and(|w| !w.is_finite())
            || bounds.h.is_some_and(|h| !h.is_finite())
        {
            return;
        }
        let snapshot = {
            let mut m = MODEL.lock().unwrap();
            let Some(ext_id) = m
                .card_contexts
                .iter()
                .find(|(id, _)| *id == bubble_id)
                .map(|(_, ctx)| ctx.extension_id.clone())
            else {
                return;
            };
            let key = format!("{ext_id}::{trimmed}");
            if m.window_positions.len() >= MAX_WINDOW_POSITIONS
                && !m.window_positions.contains_key(&key)
                && let Some(evict) = m.window_positions.keys().next().cloned()
            {
                m.window_positions.remove(&evict);
            }
            let next = RememberedWindowBounds {
                x: bounds.x.clamp(-16384.0, 16384.0),
                y: bounds.y.clamp(-16384.0, 16384.0),
                w: bounds.w.map(|w| w.clamp(220.0, 1400.0)),
                h: bounds.h.map(|h| h.clamp(160.0, 1200.0)),
            };
            if m.window_positions.get(&key) == Some(&next) {
                return;
            }
            m.window_positions.insert(key, next);
            m.window_positions.clone()
        };
        if let Some(dir) = settings::local_dir() {
            save_window_positions(&dir.join("window_positions.json"), &snapshot);
        }
    }

    fn duplicate_extension(&self, id: &str) -> Result<String, String> {
        let mut m = MODEL.lock().unwrap();
        let entry = m
            .entries
            .iter()
            .find(|e| entry_id(e) == id)
            .cloned()
            .ok_or_else(|| "找不到该扩展".to_owned())?;
        let mut next = m.prefs.clone();
        let en = m.is_english();
        let new_id = extensions::duplicate_extension_bundle(&entry, &m.entries, &mut next, en)?;
        if let Some(path) = settings::config_path() {
            next.save(&path).map_err(|e| e.to_string())?;
        }
        let prev = LayoutSnapshot::from_prefs(&m.prefs);
        m.undo_stack.push(prev);
        if m.undo_stack.len() > 30 {
            m.undo_stack.remove(0);
        }
        m.redo_stack.clear();
        m.prefs = next;
        m.reload_after_restore();
        Ok(new_id)
    }
}

pub(crate) fn revoke_extension_cards(m: &mut Model, ext_id: &str) {
    if let Some(cancel) = &m.active_cancel {
        cancel.store(true, Ordering::Release);
    }
    let mut dropped_ids = Vec::new();
    m.card_contexts.retain(|(id, ctx)| {
        if ctx.extension_id == ext_id {
            dropped_ids.push(*id);
            false
        } else {
            true
        }
    });
    for id in dropped_ids {
        m.pinned_card_ids.remove(&id);
        if let Some(cancel) = m.card_cancels.remove(&id) {
            cancel.store(true, Ordering::Release);
        }
    }
    let mut dropped_settings = Vec::new();
    m.settings_sessions.retain(|sid, owner| {
        if owner == ext_id {
            dropped_settings.push(*sid);
            false
        } else {
            true
        }
    });
    for sid in dropped_settings {
        if let Some(cancel) = m.card_cancels.remove(&sid) {
            cancel.store(true, Ordering::Release);
        }
    }
}

pub(crate) fn decode_gif_data_uri(data_uri: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let (header, payload) = data_uri.trim().split_once(',')?;
    if !header.to_ascii_lowercase().starts_with("data:image/gif") {
        return None;
    }
    let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(clean)
        .ok()?;
    if raw.starts_with(b"GIF87a") || raw.starts_with(b"GIF89a") {
        Some(raw)
    } else {
        None
    }
}

pub(crate) fn stage_gif_for_clipboard(gif_bytes: &[u8]) -> Option<std::path::PathBuf> {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(gif_bytes);
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    let dir = std::env::temp_dir().join("mioclip-clipboard");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("mioclip-{hex}.gif"));
    let needs_write = std::fs::metadata(&path)
        .map(|m| m.len() != gif_bytes.len() as u64)
        .unwrap_or(true);
    if needs_write {
        std::fs::write(&path, gif_bytes).ok()?;
    }

    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut gifs: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("gif"))
                {
                    let mtime = e
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    Some((mtime, p))
                } else {
                    None
                }
            })
            .collect();
        const MAX_STAGED_GIFS: usize = 16;
        if gifs.len() > MAX_STAGED_GIFS {
            gifs.sort_by_key(|(mtime, _)| *mtime);
            let remove_count = gifs.len() - MAX_STAGED_GIFS;
            for (_, old_path) in gifs.into_iter().take(remove_count) {
                if old_path != path {
                    let _ = std::fs::remove_file(old_path);
                }
            }
        }
    }

    Some(path)
}

fn is_gif_file(path: &std::path::Path) -> bool {
    use std::io::Read as _;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut header = [0u8; 6];
    if file.read_exact(&mut header).is_err() {
        return false;
    }
    &header == b"GIF87a" || &header == b"GIF89a"
}

pub(crate) type RasterizedImage = (Vec<u8>, u32, u32, Option<Vec<u8>>);

pub(crate) fn rasterize_image_for_clipboard(
    svg: Option<&str>,
    data_uri: Option<&str>,
    file_path: Option<&str>,
    size: Option<(f32, f32)>,
) -> Option<RasterizedImage> {
    if let Some(markup) = svg.filter(|s| !s.trim().is_empty()) {
        let tree = resvg::usvg::Tree::from_str(markup, &resvg::usvg::Options::default()).ok()?;
        let svg_size = tree.size();
        if svg_size.width() <= 0.0 || svg_size.height() <= 0.0 {
            return None;
        }
        let (req_w, req_h) = size.unwrap_or((220.0, 220.0));
        // Render at 2x for crisp QR codes and vector graphics in chat/docs apps.
        let target_w = (req_w * 2.0).round().clamp(256.0, 1280.0);
        let target_h = (req_h * 2.0).round().clamp(256.0, 1280.0);
        let scale = (target_w / svg_size.width()).min(target_h / svg_size.height());
        let out_w = (svg_size.width() * scale).round().clamp(1.0, 1280.0) as u32;
        let out_h = (svg_size.height() * scale).round().clamp(1.0, 1280.0) as u32;
        let mut pixmap = tiny_skia::Pixmap::new(out_w, out_h)?;
        pixmap.fill(tiny_skia::Color::WHITE);
        let tx = ((out_w as f32 - svg_size.width() * scale) * 0.5).max(0.0);
        let ty = ((out_h as f32 - svg_size.height() * scale) * 0.5).max(0.0);
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        let png = pixmap.encode_png().ok();
        return Some((pixmap.take(), out_w, out_h, png));
    }

    let raw = if let Some(path) = file_path.filter(|s| !s.trim().is_empty()) {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() > mioclip_exec::media::MAX_SHOW_IMAGE_BYTES as u64 {
            return None;
        }
        std::fs::read(path).ok()?
    } else {
        let uri = data_uri.filter(|s| !s.trim().is_empty())?;
        use base64::Engine as _;
        let (_, payload) = uri.split_once(',')?;
        let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(clean)
            .ok()?
    };

    let is_png = raw.starts_with(b"\x89PNG\r\n\x1a\n");
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(mioclip_exec::media::MAX_SHOW_IMAGE_DIMENSION);
    limits.max_image_height = Some(mioclip_exec::media::MAX_SHOW_IMAGE_DIMENSION);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&raw))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let png = if is_png {
        Some(raw)
    } else {
        use image::ImageEncoder as _;
        let mut buf = Vec::new();
        image::codecs::png::PngEncoder::new(&mut buf)
            .write_image(rgba.as_raw(), w, h, image::ExtendedColorType::Rgba8)
            .ok()
            .map(|()| buf)
    };
    Some((rgba.into_raw(), w, h, png))
}

#[cfg(test)]
mod tests {
    use super::parse_filter_extensions;

    #[test]
    fn parse_filter_extensions_handles_json_and_csv() {
        assert_eq!(parse_filter_extensions("[\"exe\"]"), vec!["exe"]);
        assert_eq!(
            parse_filter_extensions(".mioclipextz, zip"),
            vec!["mioclipextz", "zip"]
        );
        assert_eq!(
            parse_filter_extensions("[\".json\", \"*.miocliprules\"]"),
            vec!["json", "miocliprules"]
        );
    }

    #[test]
    fn preview_resolve_offer_unwraps_single_enabled_submenu_child() {
        let mk_offers = |round: &str, square: &str| {
            let built = mioclip_ext::Extension::from_value(&serde_json::json!({
                "name": "Brackets",
                "identifier": "ext.brackets",
                "options": [
                    { "identifier": "round", "type": "boolean" },
                    { "identifier": "square", "type": "boolean" }
                ],
                "submenu": [
                    { "title": "(round)", "command": "copy", "requirements": ["text", "option-round=1"] },
                    { "title": "[square]", "command": "copy", "requirements": ["text", "option-square=1"] }
                ]
            }))
            .unwrap();
            let entry = mioclip_ext::registry::ExtensionEntry {
                path: std::path::PathBuf::from("Brackets.mioclipext"),
                identifier: Some("ext.brackets".into()),
                state: mioclip_ext::registry::ExtensionState::Enabled,
                warnings: Vec::new(),
                error: None,
                name: built.extension.name.clone(),
                action_count: built.extension.actions.len(),
                extension: Some(built.extension),
            };
            let mut stored = std::collections::HashMap::new();
            stored.insert(
                "ext.brackets".to_owned(),
                std::collections::HashMap::from([
                    ("round".to_owned(), round.to_owned()),
                    ("square".to_owned(), square.to_owned()),
                ]),
            );
            super::catalog::compose(&[entry], &std::collections::HashMap::new(), &stored)
        };

        let mut next_id = 1_u32;
        let one = super::preview_resolve_offers(&mk_offers("1", "0")[0], &mut next_id, 0);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].0.action.title, "(round)");
        assert!(one[0].1.is_empty());

        let two = super::preview_resolve_offers(&mk_offers("1", "1")[0], &mut next_id, 0);
        assert_eq!(two.len(), 1);
        assert_eq!(two[0].0.action.title, "Brackets");
        assert_eq!(two[0].1.len(), 2);

        let zero = super::preview_resolve_offers(&mk_offers("0", "0")[0], &mut next_id, 0);
        assert!(zero.is_empty());

        // With `submenu option: use_submenu` turned off -> flattens both items.
        let built_opt = mioclip_ext::Extension::from_value(&serde_json::json!({
            "name": "OptMenu",
            "identifier": "ext.optmenu",
            "options": [
                { "identifier": "use_submenu", "type": "boolean", "default value": false }
            ],
            "submenu option": "use_submenu",
            "submenu": [
                { "title": "A", "command": "copy" },
                { "title": "B", "command": "copy" }
            ]
        }))
        .unwrap();
        let entry_opt = mioclip_ext::registry::ExtensionEntry {
            path: std::path::PathBuf::from("OptMenu.mioclipext"),
            identifier: Some("ext.optmenu".into()),
            state: mioclip_ext::registry::ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built_opt.extension.name.clone(),
            action_count: 1,
            extension: Some(built_opt.extension),
        };
        let flat = super::preview_resolve_offers(
            &super::catalog::compose(
                &[entry_opt],
                &std::collections::HashMap::new(),
                &std::collections::HashMap::new(),
            )[0],
            &mut next_id,
            0,
        );
        assert_eq!(flat.len(), 2);
        assert_eq!(flat[0].0.action.title, "A");
        assert_eq!(flat[1].0.action.title, "B");

        // With `auto unwrap: false` -> keeps 1 item wrapped inside the submenu.
        let built_lock = mioclip_ext::Extension::from_value(&serde_json::json!({
            "name": "Locked",
            "identifier": "ext.locked",
            "auto unwrap": false,
            "submenu": [
                { "title": "Only", "command": "copy" }
            ]
        }))
        .unwrap();
        let entry_lock = mioclip_ext::registry::ExtensionEntry {
            path: std::path::PathBuf::from("Locked.mioclipext"),
            identifier: Some("ext.locked".into()),
            state: mioclip_ext::registry::ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built_lock.extension.name.clone(),
            action_count: 1,
            extension: Some(built_lock.extension),
        };
        let locked = super::preview_resolve_offers(
            &super::catalog::compose(
                &[entry_lock],
                &std::collections::HashMap::new(),
                &std::collections::HashMap::new(),
            )[0],
            &mut next_id,
            0,
        );
        assert_eq!(locked.len(), 1);
        assert_eq!(locked[0].0.action.title, "Locked");
        assert_eq!(locked[0].1.len(), 1);
    }

    #[test]
    fn rasterizes_svg_and_png_data_uri_for_clipboard() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#FFFFFF"/><rect x="2" y="2" width="6" height="6" fill="#000000"/></svg>"##;
        let (rgba, w, h, png) =
            super::rasterize_image_for_clipboard(Some(svg), None, None, Some((220.0, 220.0)))
                .expect("svg rasterize");
        assert_eq!((w, h), (440, 440));
        assert_eq!(rgba.len(), 440 * 440 * 4);
        assert!(png.as_ref().is_some_and(|b| b.starts_with(b"\x89PNG")));
        let png_bytes = png.unwrap();

        use base64::Engine as _;
        let uri = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png_bytes)
        );
        let (rgba2, w2, h2, png2) =
            super::rasterize_image_for_clipboard(None, Some(&uri), None, None).expect("png decode");
        assert_eq!((w2, h2), (440, 440));
        assert_eq!(rgba2.len(), 440 * 440 * 4);
        assert!(png2.is_some());

        let dir = std::env::temp_dir().join(format!("mioclip_clip_img_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let png_path = dir.join("sample.png");
        std::fs::write(&png_path, &png_bytes).unwrap();
        let (_, wp, hp, png_from_file) = super::rasterize_image_for_clipboard(
            None,
            None,
            Some(&png_path.to_string_lossy()),
            None,
        )
        .expect("png file decode");
        assert_eq!((wp, hp), (440, 440));
        assert_eq!(png_from_file.as_deref(), Some(png_bytes.as_slice()));

        let jpg_path = dir.join("sample.jpg");
        let rgb = image::RgbImage::from_pixel(4, 4, image::Rgb([10, 20, 30]));
        rgb.save_with_format(&jpg_path, image::ImageFormat::Jpeg)
            .unwrap();
        let (jpg_rgba, wj, hj, jpg_png) = super::rasterize_image_for_clipboard(
            None,
            None,
            Some(&jpg_path.to_string_lossy()),
            None,
        )
        .expect("jpeg file decode and png re-encode");
        assert_eq!((wj, hj), (4, 4));
        assert_eq!(jpg_rgba.len(), 4 * 4 * 4);
        assert!(jpg_png.as_ref().is_some_and(|b| b.starts_with(b"\x89PNG")));

        let big_png_path = dir.join("too_big.png");
        let mut hdr = Vec::with_capacity(24);
        hdr.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        hdr.extend_from_slice(&13u32.to_be_bytes());
        hdr.extend_from_slice(b"IHDR");
        hdr.extend_from_slice(&4097u32.to_be_bytes());
        hdr.extend_from_slice(&16u32.to_be_bytes());
        std::fs::write(&big_png_path, &hdr).unwrap();
        assert!(
            super::rasterize_image_for_clipboard(
                None,
                None,
                Some(&big_png_path.to_string_lossy()),
                None,
            )
            .is_none()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decodes_and_stages_gif_data_uri_for_clipboard() {
        use base64::Engine as _;
        let gif: &[u8] = &[
            b'G', b'I', b'F', b'8', b'9', b'a', 1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255,
            0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3B,
        ];
        let b64 = base64::engine::general_purpose::STANDARD.encode(gif);
        let gif_uri = format!("data:image/gif;base64,{b64}");
        assert_eq!(super::decode_gif_data_uri(&gif_uri).as_deref(), Some(gif));
        assert!(super::decode_gif_data_uri(&format!("data:image/png;base64,{b64}")).is_none());
        let bad_b64 = base64::engine::general_purpose::STANDARD.encode(b"not-a-gif");
        assert!(super::decode_gif_data_uri(&format!("data:image/gif;base64,{bad_b64}")).is_none());

        let path1 = super::stage_gif_for_clipboard(gif).expect("stage gif 1");
        let path2 = super::stage_gif_for_clipboard(gif).expect("stage gif 2");
        assert_eq!(path1, path2);
        assert_eq!(path1.extension().and_then(|s| s.to_str()), Some("gif"));
        assert_eq!(std::fs::read(&path1).expect("read staged gif"), gif);
        let _ = std::fs::remove_file(&path1);
    }

    #[test]
    fn dismiss_cancels_active_stream_flag() {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut slot = Some(std::sync::Arc::clone(&cancel));
        super::clear_and_cancel(&mut slot);
        assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
        assert!(slot.is_none());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "mutates live Windows clipboard"]
    fn live_copy_image_async_jpeg_and_local_gif_clipboard_round_trip() {
        use super::AppBackend as _;
        use std::time::{Duration, Instant};

        struct ClipboardGuard(Option<String>);
        impl Drop for ClipboardGuard {
            fn drop(&mut self) {
                if let Some(txt) = &self.0 {
                    let _ = mioclip_core::capture::clipboard::write_text(txt);
                }
            }
        }

        fn inspect_clipboard() -> serde_json::Value {
            let script = r#"
Add-Type -AssemblyName System.Windows.Forms
$hasImg = [System.Windows.Forms.Clipboard]::ContainsImage()
$hasPng = [System.Windows.Forms.Clipboard]::ContainsData('PNG')
$w = 0; $h = 0
if ($hasImg) {
    $img = [System.Windows.Forms.Clipboard]::GetImage()
    if ($null -ne $img) {
        $w = $img.Width
        $h = $img.Height
        $img.Dispose()
    }
}
$files = @()
if ([System.Windows.Forms.Clipboard]::ContainsFileDropList()) {
    $files = @([System.Windows.Forms.Clipboard]::GetFileDropList() | ForEach-Object { [string]$_ })
}
@{ hasImg = $hasImg; hasPng = $hasPng; w = $w; h = $h; files = $files } | ConvertTo-Json -Compress
"#;
            let out = std::process::Command::new("powershell")
                .args(["-NoProfile", "-Sta", "-Command", script])
                .output()
                .expect("run powershell clipboard probe");
            assert!(
                out.status.success(),
                "clipboard probe failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            serde_json::from_str(stdout.trim())
                .unwrap_or_else(|e| panic!("invalid probe json {stdout:?}: {e}"))
        }

        let _guard = ClipboardGuard(mioclip_core::capture::clipboard::read_text());
        let dir = std::env::temp_dir().join(format!("mioclip_live_clip_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let jpg_path = dir.join("test_2048x1536.jpg");
        let jpg_img = image::RgbImage::from_fn(2048, 1536, |x, y| {
            image::Rgb([((x * 2) & 0xFF) as u8, ((y * 3) & 0xFF) as u8, 160])
        });
        jpg_img
            .save_with_format(&jpg_path, image::ImageFormat::Jpeg)
            .expect("save test jpeg");
        let jpg_str = jpg_path.to_string_lossy().into_owned();

        let gif_path = dir.join("test_anim.gif");
        let gif_bytes: &[u8] = &[
            b'G', b'I', b'F', b'8', b'9', b'a', 16, 0, 16, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255,
            0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3B,
        ];
        std::fs::write(&gif_path, gif_bytes).expect("write test gif");
        let gif_str = gif_path.to_string_lossy().into_owned();

        let backend = super::LiveBackend;

        // 1. 2048x1536 local JPEG: async return must be fast (<50ms) and clipboard must receive CF_DIB + PNG
        let t0 = Instant::now();
        assert!(backend.copy_image(None, None, Some(&jpg_str), None));
        let sync_ms = t0.elapsed().as_secs_f64() * 1000.0;
        eprintln!("LIVE_CLIP_TEST jpg_sync_return_ms={sync_ms:.2}");
        assert!(
            sync_ms < 50.0,
            "copy_image blocked UI thread for {sync_ms:.2}ms"
        );

        let mut jpg_ok = false;
        while t0.elapsed() < Duration::from_secs(3) {
            let info = inspect_clipboard();
            if info["hasImg"] == true
                && info["hasPng"] == true
                && info["w"] == 2048
                && info["h"] == 1536
            {
                eprintln!(
                    "LIVE_CLIP_TEST jpg_async_done_ms={:.2} info={info}",
                    t0.elapsed().as_secs_f64() * 1000.0
                );
                jpg_ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        assert!(jpg_ok, "expected 2048x1536 JPEG + PNG on clipboard");

        // 2. Local GIF: async return <50ms, pure CF_HDROP referencing the exact original path
        let t1 = Instant::now();
        assert!(backend.copy_image(None, None, Some(&gif_str), None));
        let gif_sync_ms = t1.elapsed().as_secs_f64() * 1000.0;
        eprintln!("LIVE_CLIP_TEST gif_sync_return_ms={gif_sync_ms:.2}");
        assert!(
            gif_sync_ms < 50.0,
            "GIF copy_image blocked UI thread for {gif_sync_ms:.2}ms"
        );

        let expected_gif = std::path::Path::new(&gif_str)
            .to_string_lossy()
            .to_ascii_lowercase();
        let mut gif_ok = false;
        while t1.elapsed() < Duration::from_secs(2) {
            let info = inspect_clipboard();
            let has_exact_file = info["files"].as_array().is_some_and(|arr| {
                arr.iter().any(|v| {
                    v.as_str()
                        .is_some_and(|s| s.to_ascii_lowercase() == expected_gif)
                })
            });
            if has_exact_file && info["hasImg"] == false {
                eprintln!(
                    "LIVE_CLIP_TEST gif_async_done_ms={:.2} info={info}",
                    t1.elapsed().as_secs_f64() * 1000.0
                );
                gif_ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        assert!(
            gif_ok,
            "expected pure CF_HDROP referencing original local GIF path (no CF_DIB)"
        );

        // 3. Inline SVG (240x240): 2x rasterized to 480x480 image + PNG
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#FFFFFF"/><rect x="2" y="2" width="6" height="6" fill="#000000"/></svg>"##;
        let t2 = Instant::now();
        assert!(backend.copy_image(Some(svg), None, None, Some((240.0, 240.0))));
        let svg_sync_ms = t2.elapsed().as_secs_f64() * 1000.0;
        eprintln!("LIVE_CLIP_TEST svg_sync_return_ms={svg_sync_ms:.2}");
        assert!(
            svg_sync_ms < 50.0,
            "SVG copy_image blocked UI thread for {svg_sync_ms:.2}ms"
        );

        let mut svg_ok = false;
        while t2.elapsed() < Duration::from_secs(2) {
            let info = inspect_clipboard();
            if info["hasImg"] == true
                && info["hasPng"] == true
                && info["w"] == 480
                && info["h"] == 480
            {
                eprintln!(
                    "LIVE_CLIP_TEST svg_async_done_ms={:.2} info={info}",
                    t2.elapsed().as_secs_f64() * 1000.0
                );
                svg_ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        assert!(svg_ok, "expected 480x480 rasterized SVG + PNG on clipboard");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn macos_choose_file_script_filters_safely() {
        assert_eq!(
            super::macos_choose_file_script(""),
            "POSIX path of (choose file)"
        );
        assert_eq!(
            super::macos_choose_file_script("exe"),
            "POSIX path of (choose file)"
        );
        assert_eq!(
            super::macos_choose_file_script("json,yaml,exe"),
            r#"POSIX path of (choose file of type {"json", "yaml"})"#
        );
        assert_eq!(
            super::macos_choose_file_script(r#"["png", "bad\"inject"]"#),
            r#"POSIX path of (choose file of type {"png"})"#
        );
    }

    #[test]
    fn dismiss_bar_keep_stream_preserves_cancel_and_queues_card_patches() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let cancel = Arc::new(AtomicBool::new(false));
        let (prev_source, prev_cancel, prev_card_cancels, prev_event, prev_envs, prev_bytes) = {
            let mut m = super::MODEL.lock().unwrap();
            let prev = (
                m.source,
                m.active_cancel.take(),
                std::mem::take(&mut m.card_cancels),
                std::mem::take(&mut m.event),
                std::mem::take(&mut m.pending_ui_envelopes),
                m.pending_ui_bytes,
            );
            m.pending_ui_bytes = 0;
            m.source = 12345;
            m.active_cancel = Some(Arc::clone(&cancel));
            m.event = "result-init".into();
            prev
        };

        let make_env = |seq: u64, id: &str, text: &str| mioclip_exec::ui::UiEnvelope {
            window_id: mioclip_exec::ui::WindowId(7),
            view_id: mioclip_exec::ui::ViewId(1),
            generation: 1,
            execution_id: mioclip_exec::ui::ExecutionId(1),
            sequence: seq,
            update: mioclip_exec::ui::UiUpdate::single_op(mioclip_exec::ui::UiOp::PatchNode {
                id: id.into(),
                patch: Box::new(mioclip_exec::ui::NodePropsPatch {
                    text: Some(text.into()),
                    ..Default::default()
                }),
            }),
            single_entry_ignore_missing: true,
        };
        assert!(super::deliver_ui_envelope(
            7,
            make_env(1, "eng-a", "first"),
            &cancel
        ));
        assert!(super::deliver_ui_envelope(
            7,
            make_env(2, "eng-b", "second"),
            &cancel
        ));

        let (
            e0,
            env1,
            env2,
            still_cancelled_after_keep,
            cancelled_after_dismiss,
            envs_after_dismiss,
            cancelled_after_stream_cancel,
            envs_after_stream_cancel,
        ) = {
            let mut m = super::MODEL.lock().unwrap();
            m.dismiss_bar_keep_stream(7);
            assert_eq!(m.source, 0);
            assert!(m.active_cancel.is_none());
            assert!(m.card_cancels.contains_key(&7));
            assert_eq!(m.event, "result-init");
            assert_eq!(m.pending_ui_envelopes.len(), 2);
            let still_cancelled = cancel.load(Ordering::Acquire);

            // A stray background MouseHook dismiss() must not kill bubble 7's stream
            // or drop its queued envelopes, while dropping unrelated transient envelopes.
            m.pending_ui_envelopes
                .push_back((99, 64, make_env(99, "tr", "transient")));
            m.dismiss();
            let cancelled_after_dim = cancel.load(Ordering::Acquire);
            let envs_after_dim = m.pending_ui_envelopes.len();
            m.event = "result-init".into();

            let e0 = m.take_next_event();
            let env1 = m.pop_next_ui_envelope().expect("env1");
            let env2 = m.pop_next_ui_envelope().expect("env2");
            assert!(m.pop_next_ui_envelope().is_none());

            // Explicit cancel_card_stream(7) cancels the stream and clears bubble 7's envelopes.
            m.pending_ui_envelopes
                .push_back((7, 64, make_env(3, "eng-a", "stale-7")));
            m.cancel_card_stream(7);
            let cancelled_after_stream = cancel.load(Ordering::Acquire);
            let envs_after_stream = m.pending_ui_envelopes.len();

            // Restore global MODEL state.
            m.source = prev_source;
            m.active_cancel = prev_cancel;
            m.card_cancels = prev_card_cancels;
            m.event = prev_event;
            m.pending_ui_envelopes = prev_envs;
            m.pending_ui_bytes = prev_bytes;

            (
                e0,
                env1,
                env2,
                still_cancelled,
                cancelled_after_dim,
                envs_after_dim,
                cancelled_after_stream,
                envs_after_stream,
            )
        };

        assert!(!still_cancelled_after_keep);
        assert!(!cancelled_after_dismiss);
        assert_eq!(envs_after_dismiss, 2);
        assert!(cancelled_after_stream_cancel);
        assert_eq!(envs_after_stream_cancel, 0);
        assert_eq!(e0, "result-init");
        assert_eq!(env1.window_id, mioclip_exec::ui::WindowId(7));
        assert_eq!(env1.sequence, 1);
        assert_eq!(env2.sequence, 2);
    }

    #[test]
    fn window_positions_file_round_trips_and_filters_invalid_coords() {
        let dir = std::env::temp_dir().join(format!("mioclip_winpos_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("window_positions.json");

        let mut map = std::collections::HashMap::new();
        map.insert(
            "com.demo.translate::default".into(),
            super::RememberedWindowBounds {
                x: 320.5,
                y: 180.25,
                w: Some(480.0),
                h: Some(360.0),
            },
        );
        map.insert(
            "com.demo.notes::side".into(),
            super::RememberedWindowBounds {
                x: 1200.0,
                y: 90.0,
                w: None,
                h: None,
            },
        );
        super::save_window_positions(&path, &map);

        let loaded = super::load_window_positions(&path);
        assert_eq!(
            loaded.get("com.demo.translate::default").copied(),
            Some(super::RememberedWindowBounds {
                x: 320.5,
                y: 180.25,
                w: Some(480.0),
                h: Some(360.0),
            })
        );
        assert_eq!(
            loaded.get("com.demo.notes::side").copied(),
            Some(super::RememberedWindowBounds {
                x: 1200.0,
                y: 90.0,
                w: None,
                h: None,
            })
        );

        // Backward-compat: legacy `[x, y]` array format still loads cleanly.
        std::fs::write(&path, r#"{"legacy::pos":[100.0,200.0]}"#).unwrap();
        let legacy = super::load_window_positions(&path);
        assert_eq!(
            legacy.get("legacy::pos").copied(),
            Some(super::RememberedWindowBounds {
                x: 100.0,
                y: 200.0,
                w: None,
                h: None,
            })
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn revoke_extension_cards_cancels_settings_sessions_and_cancel_cleans_map() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        let mut m = super::MODEL.lock().unwrap();
        let prev_cancels = std::mem::take(&mut m.card_cancels);
        let prev_sessions = std::mem::take(&mut m.settings_sessions);
        let prev_active = m.active_cancel.take();

        let c_target = Arc::new(AtomicBool::new(false));
        let c_other = Arc::new(AtomicBool::new(false));
        m.card_cancels.insert(900_001, Arc::clone(&c_target));
        m.settings_sessions.insert(900_001, "ext.target".into());
        m.card_cancels.insert(900_002, Arc::clone(&c_other));
        m.settings_sessions.insert(900_002, "ext.other".into());

        super::revoke_extension_cards(&mut m, "ext.target");
        assert!(c_target.load(Ordering::Acquire));
        assert!(!m.card_cancels.contains_key(&900_001));
        assert!(!m.settings_sessions.contains_key(&900_001));
        assert!(!c_other.load(Ordering::Acquire));
        assert!(m.settings_sessions.contains_key(&900_002));

        // Explicit cancel_card_stream removes both cancel token and settings session owner.
        m.cancel_card_stream(900_002);
        assert!(c_other.load(Ordering::Acquire));
        assert!(!m.card_cancels.contains_key(&900_002));
        assert!(!m.settings_sessions.contains_key(&900_002));

        // Simulate stale worker completion check (Arc::ptr_eq) must not remove a newer token.
        let c_old = Arc::new(AtomicBool::new(false));
        let c_new = Arc::new(AtomicBool::new(false));
        m.card_cancels.insert(900_003, Arc::clone(&c_new));
        m.settings_sessions.insert(900_003, "ext.other".into());
        if m.card_cancels
            .get(&900_003)
            .is_some_and(|cur| Arc::ptr_eq(cur, &c_old))
        {
            m.card_cancels.remove(&900_003);
            m.settings_sessions.remove(&900_003);
        }
        assert!(m.card_cancels.contains_key(&900_003));
        assert!(m.settings_sessions.contains_key(&900_003));

        m.card_cancels = prev_cancels;
        m.settings_sessions = prev_sessions;
        m.active_cancel = prev_active;
    }
}
