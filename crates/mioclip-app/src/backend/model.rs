//! Global backend `Model`, tracing initialization, and action/snapshot state transitions.

use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex, Once, atomic::Ordering},
};

use mioclip_core::{AppCaptureMode, AppRule, manifest::CompiledRules, win};
use mioclip_runtime::{
    capture::{self, Shared},
    catalog,
    settings::{self, Settings},
    subscriptions::SubscriptionManager,
    types::*,
};
use serde_json::json;

use super::*;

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
    RunExtensionCommand {
        extension_id: String,
        command_id: String,
        item_id: Option<String>,
        target_hwnd: isize,
    },
}

#[derive(Clone)]
pub(crate) struct LayoutSnapshot {
    order: Vec<String>,
    folders: Vec<settings::ExtensionFolder>,
    disabled: Vec<String>,
    tools_order: Vec<String>,
    tools_folders: Vec<settings::ExtensionFolder>,
    disabled_commands: Vec<String>,
    enabled_commands: Vec<String>,
}

impl LayoutSnapshot {
    pub(super) fn from_prefs(prefs: &Settings) -> Self {
        Self {
            order: prefs.extension_order.clone(),
            folders: prefs.extension_folders.clone(),
            disabled: prefs.disabled_extensions.clone(),
            tools_order: prefs.tools_order.clone(),
            tools_folders: prefs.tools_folders.clone(),
            disabled_commands: prefs.disabled_commands.clone(),
            enabled_commands: prefs.enabled_commands.clone(),
        }
    }

    fn apply_to(&self, prefs: &mut Settings) {
        prefs.extension_order = self.order.clone();
        prefs.extension_folders = self.folders.clone();
        prefs.disabled_extensions = self.disabled.clone();
        prefs.tools_order = self.tools_order.clone();
        prefs.tools_folders = self.tools_folders.clone();
        prefs.disabled_commands = self.disabled_commands.clone();
        prefs.enabled_commands = self.enabled_commands.clone();
    }
}

pub(super) const MAX_PENDING_UI_ENVELOPES: usize = 256;
pub(super) const MAX_PENDING_UI_BYTES: usize = 4 * 1024 * 1024;
pub(super) static UI_QUEUE_CV: std::sync::LazyLock<std::sync::Condvar> =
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
    pub(crate) last_source: isize,
    pub(crate) is_tools_bar: bool,
    pub(crate) last_anchor: Option<PopupAnchor>,
    pub(crate) last_scale: f64,
    pub(crate) active_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub(crate) next_bubble_id: u64,
    pub(crate) next_exec_id: u64,
    pub(crate) ui_contexts: Vec<(u64, action_runner::UiExecContext)>,
    pub(crate) ui_cancels: HashMap<u64, Arc<std::sync::atomic::AtomicBool>>,
    pub(crate) settings_sessions: HashMap<u64, String>,
    pub(crate) pinned_ui_ids: std::collections::HashSet<u64>,
    pub(crate) detached_bubble_ids: std::collections::HashSet<u64>,
    pub(crate) window_positions: HashMap<String, RememberedWindowBounds>,
    pub(crate) undo_stack: Vec<LayoutSnapshot>,
    pub(crate) redo_stack: Vec<LayoutSnapshot>,
    pub(crate) event: String,
    pub(crate) pending_ui_envelopes:
        std::collections::VecDeque<(u64, usize, mioclip_exec::ui::UiEnvelope)>,
    pub(crate) pending_ui_bytes: usize,
    pub(crate) pending_host_notifies: std::collections::VecDeque<(String, serde_json::Value)>,
    pub(crate) revision: u32,
    pub(crate) started: bool,
}

const DEFAULT_DEBUG_FILTER: &str = "mioclip_app=debug,mioclip_runtime=debug,mioclip_core=debug,mioclip_exec=debug,mioclip_ext=info";

fn target_to_diag_scope(target: &str) -> &'static str {
    if target.contains("::secret") {
        "secret"
    } else if target.contains("::settings") {
        "settings"
    } else if target.contains("::capture")
        || target.contains("::hook")
        || target.contains("::clipboard_monitor")
    {
        "capture"
    } else if target.contains("::subscriptions") {
        "rules"
    } else if target.contains("::catalog") {
        "catalog"
    } else if target.contains("::store") || target.contains("::install") {
        "store"
    } else if target.contains("::backup") {
        "backup"
    } else if target.contains("::updater") {
        "updater"
    } else if target.contains("::screen_ocr") {
        "ocr"
    } else if target.starts_with("mioclip_exec") {
        "exec"
    } else {
        "mioclip"
    }
}

#[derive(Default)]
struct DiagLogVisitor {
    message: Option<String>,
    fields: Vec<String>,
    diag_logged: bool,
}

impl DiagLogVisitor {
    fn finish(self) -> String {
        match (self.message, self.fields.is_empty()) {
            (Some(msg), true) => msg,
            (Some(msg), false) => format!("{msg} ({})", self.fields.join(", ")),
            (None, false) => self.fields.join(", "),
            (None, true) => String::new(),
        }
    }
}

impl tracing::field::Visit for DiagLogVisitor {
    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        if field.name() == "diag_logged" {
            self.diag_logged = value;
            return;
        }
        self.fields.push(format!("{}={value}", field.name()));
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.fields.push(format!("{}={value}", field.name()));
    }

    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.fields.push(format!("{}={value}", field.name()));
    }

    fn record_f64(&mut self, field: &tracing::field::Field, value: f64) {
        self.fields.push(format!("{}={value}", field.name()));
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.message = Some(value.to_owned());
        } else {
            self.fields.push(format!("{}={value}", field.name()));
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = Some(format!("{value:?}"));
        } else {
            self.fields.push(format!("{}={value:?}", field.name()));
        }
    }
}

struct DiagLogLayer;

impl DiagLogLayer {
    fn is_mioclip_target(target: &str) -> bool {
        target.starts_with("mioclip_") && target != "mioclip_js"
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for DiagLogLayer {
    fn register_callsite(
        &self,
        metadata: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        if !Self::is_mioclip_target(metadata.target()) {
            tracing::subscriber::Interest::never()
        } else if *metadata.level() <= tracing::Level::WARN {
            tracing::subscriber::Interest::always()
        } else if *metadata.level() == tracing::Level::INFO {
            tracing::subscriber::Interest::sometimes()
        } else {
            tracing::subscriber::Interest::never()
        }
    }

    fn enabled(
        &self,
        metadata: &tracing::Metadata<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) -> bool {
        Self::is_mioclip_target(metadata.target())
            && (*metadata.level() <= tracing::Level::WARN
                || (*metadata.level() == tracing::Level::INFO
                    && mioclip_core::diag_log::is_verbose()))
    }

    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let meta = event.metadata();
        if !Self::is_mioclip_target(meta.target()) {
            return;
        }
        let level_str = match *meta.level() {
            tracing::Level::ERROR => "ERROR",
            tracing::Level::WARN => "WARN",
            tracing::Level::INFO if mioclip_core::diag_log::is_verbose() => "INFO",
            _ => return,
        };
        let mut visitor = DiagLogVisitor::default();
        event.record(&mut visitor);
        if visitor.diag_logged {
            return;
        }
        let msg = visitor.finish();
        if !msg.is_empty() {
            mioclip_core::diag_log::log_entry(level_str, target_to_diag_scope(meta.target()), &msg);
        }
    }
}

struct AsyncTeeWriter(std::sync::mpsc::SyncSender<Vec<u8>>);

impl Write for AsyncTeeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = self.0.try_send(buf.to_vec());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

static TRACING_INIT: Once = Once::new();

pub(crate) fn init_tracing() {
    TRACING_INIT.call_once(|| {
        use tracing_subscriber::{
            Layer as _, layer::SubscriberExt as _, util::SubscriberInitExt as _,
        };

        #[cfg(not(test))]
        if let Some(dir) = settings::local_dir() {
            mioclip_core::diag_log::init_for_local_dir(&dir);
        }

        let rust_log = std::env::var("RUST_LOG")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let debug_flag = std::env::var("MIOCLIP_DEBUG")
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
            .is_some_and(|s| !s.is_empty() && s != "0" && s != "false");

        let filter = match rust_log {
            Some(spec) => Some(
                tracing_subscriber::EnvFilter::try_new(&spec)
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(DEFAULT_DEBUG_FILTER)),
            ),
            None if debug_flag => Some(tracing_subscriber::EnvFilter::new(DEFAULT_DEBUG_FILTER)),
            None => None,
        };

        if let Some(filter) = filter {
            let log_path: Option<PathBuf> =
                settings::local_dir().map(|dir| dir.join("mioclip.log"));
            let mut file: Option<File> = log_path.as_ref().and_then(|path| {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(path)
                    .ok()
            });

            let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(1024);
            let _ = std::thread::Builder::new()
                .name("mioclip-log-writer".into())
                .spawn(move || {
                    let mut stderr = io::stderr();
                    let write_chunk =
                        |chunk: &[u8], stderr: &mut io::Stderr, file: &mut Option<File>| {
                            let _ = stderr.write_all(chunk);
                            if let Some(f) = file.as_mut() {
                                let _ = f.write_all(chunk);
                            }
                        };
                    while let Ok(first) = rx.recv() {
                        write_chunk(&first, &mut stderr, &mut file);
                        while let Ok(more) = rx.try_recv() {
                            write_chunk(&more, &mut stderr, &mut file);
                        }
                        let _ = stderr.flush();
                        if let Some(f) = file.as_mut() {
                            let _ = f.flush();
                        }
                    }
                });

            let fmt_layer = tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(move || AsyncTeeWriter(tx.clone()))
                .with_filter(filter);

            let _ = tracing_subscriber::registry()
                .with(DiagLogLayer)
                .with(fmt_layer)
                .try_init();

            tracing::info!(log_file = ?log_path, "MioClip debug tracing initialized");
        } else {
            let _ = tracing_subscriber::registry().with(DiagLogLayer).try_init();
        }
    });
}

static PANIC_HOOK_INIT: Once = Once::new();

pub(crate) fn init_panic_hook() {
    PANIC_HOOK_INIT.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let thread = std::thread::current();
            let thread_name = thread.name().unwrap_or("<unnamed>");
            let loc = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "<unknown>".to_owned());
            let payload = info
                .payload()
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
                .unwrap_or("<non-string panic payload>");
            let unix_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let local = stats::LocalNow::now();
            let bt = std::backtrace::Backtrace::force_capture();
            let report = format!(
                "\n=== MioClip PANIC [{:04}-{:02}-{:02} hour={:02} unix={}] ===\nthread: {}\nlocation: {}\nmessage: {}\nbacktrace:\n{}\n",
                local.year, local.month, local.day, local.hour, unix_secs, thread_name, loc, payload, bt
            );
            if let Some(dir) = settings::local_dir() {
                let _ = std::fs::create_dir_all(&dir);
                let crash_path = dir.join("mioclip-crash.log");
                if let Ok(mut f) = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&crash_path)
                {
                    let _ = f.write_all(report.as_bytes());
                    let _ = f.flush();
                    let _ = f.sync_all();
                }
                let log_path = dir.join("mioclip.log");
                if log_path.exists()
                    && let Ok(mut f) = OpenOptions::new().append(true).open(&log_path)
                {
                    let _ = f.write_all(report.as_bytes());
                    let _ = f.flush();
                    let _ = f.sync_all();
                }
            }
            prev(info);
        }));
    });
}

pub(super) fn sync_extension_language(lang_spec: &str) {
    let raw = lang_spec.trim();
    let code = if raw.is_empty() || raw.eq_ignore_ascii_case("auto") || raw == "0" {
        mioclip_core::system_language()
    } else if raw == "1" {
        "zh-cn".to_owned()
    } else if raw == "2" {
        "en".to_owned()
    } else {
        raw.replace('_', "-").to_ascii_lowercase()
    };
    mioclip_ext::set_preferred_language(&code);
}

pub(crate) static MODEL: LazyLock<Mutex<Model>> = LazyLock::new(|| {
    init_tracing();
    protocol::register_if_packaged();
    let (mut prefs, load_warnings) = settings::config_path()
        .map(|path| Settings::load(&path))
        .unwrap_or_else(|| (Settings::default(), Vec::new()));
    for w in &load_warnings {
        tracing::warn!(warning = %w, "settings load warning");
    }
    mioclip_core::diag_log::set_verbose(prefs.verbose_diagnostic_log);
    sync_extension_language(prefs.effective_language());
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
    let started = if want_hook {
        match capture::spawn(shared.clone(), deliver) {
            Ok(()) => true,
            Err(e) => {
                tracing::error!(
                    error = %e,
                    "failed to start capture hook; disabling auto-trigger and hold-trigger"
                );
                false
            }
        }
    } else {
        false
    };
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
        last_source: 0,
        is_tools_bar: false,
        last_anchor: None,
        last_scale: 1.0,
        active_cancel: None,
        next_bubble_id: 0,
        next_exec_id: 1,
        ui_contexts: Vec::new(),
        ui_cancels: HashMap::new(),
        settings_sessions: HashMap::new(),
        pinned_ui_ids: std::collections::HashSet::new(),
        detached_bubble_ids: std::collections::HashSet::new(),
        window_positions,
        undo_stack: Vec::new(),
        redo_stack: Vec::new(),
        event: String::new(),
        pending_ui_envelopes: std::collections::VecDeque::new(),
        pending_ui_bytes: 0,
        pending_host_notifies: std::collections::VecDeque::new(),
        revision: 0,
        started,
    })
});

pub(super) fn clear_and_cancel(slot: &mut Option<Arc<std::sync::atomic::AtomicBool>>) {
    if let Some(flag) = slot.take() {
        flag.store(true, Ordering::Release);
    }
}

pub(crate) type ToolsBarPayload = (
    Vec<LiveButton>,
    Vec<usize>,
    Vec<serde_json::Value>,
    &'static str,
);

pub(super) fn parse_silent_start_mode(val: Option<&serde_json::Value>) -> u8 {
    match val {
        Some(serde_json::Value::Bool(true)) => 1,
        Some(serde_json::Value::Bool(false)) => 0,
        Some(serde_json::Value::Number(n)) => match n.as_u64() {
            Some(1) => 1,
            Some(2) => 2,
            _ => 0,
        },
        Some(serde_json::Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "1" | "hud" | "card" | "true" => 1,
            "2" | "silent" | "full" => 2,
            _ => 0,
        },
        _ => 0,
    }
}

fn parse_silent_start_mode_input(value: &str, enabled: bool) -> u8 {
    if value.trim().is_empty() {
        u8::from(enabled)
    } else {
        parse_silent_start_mode(Some(&serde_json::Value::String(value.to_owned())))
    }
}

impl Model {
    pub(crate) fn is_english(&self) -> bool {
        let eff = self.prefs.effective_language();
        if eff.eq_ignore_ascii_case("auto") {
            !mioclip_core::system_is_chinese()
        } else {
            !eff.to_ascii_lowercase().starts_with("zh")
        }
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
        sync_extension_language(prefs.effective_language());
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
        #[cfg(not(test))]
        {
            event_bus::sync_extensions(&self.entries, &self.prefs);
            super::live::sync_tools_extra_trigger(
                self.prefs.tools_extra_trigger,
                self.prefs.tools_middle_hold_sensitivity,
                super::tools_layout::has_enabled_tools_commands(&self.entries, &self.prefs),
            );
        }
        self.refresh_rules();
        self.dismiss();
        mioclip_core::hook::MouseHook::wake();
    }

    pub(super) fn dismiss(&mut self) {
        let was_active = self.source != 0 || !self.buttons.is_empty();
        let had_running = self.active_cancel.is_some();
        self.buttons.clear();
        self.button_roots.clear();
        self.current_labels.clear();
        self.source = 0;
        self.is_tools_bar = false;
        clear_and_cancel(&mut self.active_cancel);
        self.pending_ui_envelopes.retain(|(bid, _, _)| {
            *bid != 0
                && (self.pinned_ui_ids.contains(bid) || self.detached_bubble_ids.contains(bid))
        });
        self.pending_ui_bytes = self.pending_ui_envelopes.iter().map(|(_, b, _)| *b).sum();
        UI_QUEUE_CV.notify_all();
        self.shared.set_bar_hwnd(0);
        #[cfg(target_os = "macos")]
        win::set_overlay_visual_rect(None);
        mioclip_core::hook::MouseHook::set_bar_active(false);
        self.shared.clear_bar_shown();
        if was_active || had_running {
            self.event = "hide".into();
            EVENT_WAITER.notify();
        } else {
            self.event.clear();
        }
    }

    pub(super) fn dismiss_overlay_card(&mut self) -> bool {
        if !self.buttons.is_empty() && !self.event.is_empty() && self.event != "hide" {
            return false;
        }
        self.dismiss();
        true
    }

    pub(super) fn dismiss_bar_keep_stream(&mut self, bubble_id: u64) {
        self.buttons.clear();
        self.button_roots.clear();
        self.current_labels.clear();
        self.source = 0;
        if bubble_id != 0 {
            self.detached_bubble_ids.insert(bubble_id);
            if let Some(flag) = self.active_cancel.take() {
                if let std::collections::hash_map::Entry::Vacant(e) =
                    self.ui_cancels.entry(bubble_id)
                {
                    e.insert(flag);
                } else {
                    // An interactive event already owns `ui_cancels[bubble_id]`; cancel
                    // the displaced initial worker explicitly so it cannot run uncancelled.
                    flag.store(true, Ordering::Release);
                }
            }
        }
        self.shared.set_bar_hwnd(0);
        #[cfg(target_os = "macos")]
        win::set_overlay_visual_rect(None);
        mioclip_core::hook::MouseHook::set_bar_active(false);
    }

    pub(super) fn cancel_ui_stream(&mut self, bubble_id: u64) {
        if bubble_id == 0 {
            return;
        }
        self.settings_sessions.remove(&bubble_id);
        self.detached_bubble_ids.remove(&bubble_id);
        if let Some(flag) = self.ui_cancels.remove(&bubble_id) {
            flag.store(true, Ordering::Release);
        }
        self.pending_ui_envelopes
            .retain(|(bid, _, _)| *bid != bubble_id);
        self.pending_ui_bytes = self.pending_ui_envelopes.iter().map(|(_, b, _)| *b).sum();
        UI_QUEUE_CV.notify_all();
    }

    pub(super) fn take_next_event(&mut self) -> String {
        if !self.event.is_empty() {
            std::mem::take(&mut self.event)
        } else {
            String::new()
        }
    }

    pub(super) fn pop_next_ui_envelope(&mut self) -> Option<mioclip_exec::ui::UiEnvelope> {
        let (_, bytes, env) = self.pending_ui_envelopes.pop_front()?;
        self.pending_ui_bytes = self.pending_ui_bytes.saturating_sub(bytes);
        UI_QUEUE_CV.notify_all();
        Some(env)
    }

    pub(super) fn pop_next_host_notify(&mut self) -> Option<(String, serde_json::Value)> {
        self.pending_host_notifies.pop_front()
    }

    pub(super) fn snapshot(&mut self) -> AppSnapshot {
        for raw in self.prefs.extension_icons.values() {
            if let Some((prefix, name)) = iconify::parse_iconify_id(Some(raw)) {
                iconify::prefetch_iconify_icon(&prefix, &name);
            }
        }
        for raw in self.prefs.command_icons.values() {
            if let Some((prefix, name)) = iconify::parse_iconify_id(Some(raw)) {
                iconify::prefetch_iconify_icon(&prefix, &name);
            }
        }
        for folder in &self.prefs.extension_folders {
            if let Some((prefix, name)) = iconify::parse_iconify_id(folder.icon.as_deref()) {
                iconify::prefetch_iconify_icon(&prefix, &name);
            }
        }
        for folder in &self.prefs.tools_folders {
            if let Some((prefix, name)) = iconify::parse_iconify_id(folder.icon.as_deref()) {
                iconify::prefetch_iconify_icon(&prefix, &name);
            }
        }
        for entry in &self.entries {
            if let Some(ext) = &entry.extension {
                if let Some((prefix, name)) = iconify::parse_iconify_id(ext.icon.as_deref()) {
                    iconify::prefetch_iconify_icon(&prefix, &name);
                }
                for cmd in &ext.commands {
                    if let Some((prefix, name)) = iconify::parse_iconify_id(cmd.icon.as_deref()) {
                        iconify::prefetch_iconify_icon(&prefix, &name);
                    }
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
            language_code: self.prefs.language_code.clone(),
            appearance: self.prefs.theme,
            click_feedback: self.prefs.click_feedback.as_u8(),
            tooltip_speed: self.prefs.tooltip_speed.as_u8(),
            submenu_layout: self.prefs.submenu_layout.as_u8(),
            bar_size: self.prefs.bar_size.as_u8(),
            tools_bar_size: self.prefs.tools_bar_size.as_u8(),
            bar_max_items: self.prefs.bar_max_items,
            ui_scale: self.prefs.ui_scale.as_u8(),
            cloud_provider: self.prefs.cloud_provider.as_u8(),
            verbose_diag_log: self.prefs.verbose_diagnostic_log,
            command_hotkeys: self.prefs.command_hotkeys.clone(),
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
            tools_hotkey: self.prefs.tools_hotkey.clone(),
            tools_shortcut_enabled: self
                .prefs
                .extra
                .get("tools shortcut enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                && !self.prefs.tools_hotkey.trim().is_empty(),
            tools_extra_trigger: self.prefs.tools_extra_trigger.as_u8(),
            tools_middle_hold_sensitivity: self.prefs.tools_middle_hold_sensitivity.as_u8(),
            onboarding_version: self.prefs.onboarding_version,
            clipboard_hotkey: self.prefs.clipboard_hotkey.clone(),
            clipboard_shortcut_enabled: self
                .prefs
                .extra
                .get("clipboard shortcut enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                && !self.prefs.clipboard_hotkey.trim().is_empty(),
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
            silent_start: parse_silent_start_mode(self.prefs.extra.get("silent start")),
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
            tools_items: super::tools_layout::describe_tools_items(&self.entries, &self.prefs),
            preview: Some(preview),
            apps: rules,
            tools_rules: self
                .prefs
                .tools_rules
                .iter()
                .map(|r| ToolsBarRuleItem {
                    pattern: r.pattern.clone(),
                    policy: r.policy.as_u8(),
                })
                .collect(),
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
                | "extCommandEnabled"
                | "toolsFolderCreate"
                | "toolsSeparatorCreate"
                | "toolsFolderRename"
                | "toolsFolderDelete"
                | "toolsTreeMove"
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
                let mode = parse_silent_start_mode_input(value, enabled);
                next.extra.insert("silent start".into(), json!(mode));
            }
            "checkExtUpdatesOnStartup" => {
                next.extra
                    .insert("check extension updates on startup".into(), json!(enabled));
            }
            "verboseDiagLog" => {
                next.verbose_diagnostic_log = enabled;
            }
            "commandHotkey" => {
                let Ok((ext_id, cmd_id, spec)) =
                    serde_json::from_str::<(String, String, String)>(value)
                else {
                    return Err("Invalid command hotkey".into());
                };
                if ext_id.is_empty() || cmd_id.is_empty() {
                    return Err("Invalid command hotkey".into());
                }
                let key = settings::command_hotkey_key(&ext_id, &cmd_id);
                let trimmed = spec.trim();
                if !enabled || trimmed.is_empty() {
                    next.command_hotkeys.remove(&key);
                } else {
                    next.command_hotkeys.insert(key, trimmed.to_owned());
                }
            }
            "extPositionMode" => {
                let Ok((ext_id, raw_mode)) = serde_json::from_str::<(String, String)>(value) else {
                    return Err("Invalid extension position mode".into());
                };
                let trimmed = raw_mode.trim();
                if !enabled || trimmed.is_empty() {
                    next.extension_position_modes.remove(&ext_id);
                } else if let Some(mode) = mioclip_ext::WindowPositionMode::parse(trimmed) {
                    next.extension_position_modes
                        .insert(ext_id, mode.as_str().to_owned());
                } else {
                    return Err("Unknown window position mode".into());
                }
            }
            "extCommandEnabled" => {
                let Ok((ext_id, cmd_id)) = serde_json::from_str::<(String, String)>(value) else {
                    return Err("Invalid extension command toggle".into());
                };
                let cmd_key = settings::command_hotkey_key(&ext_id, &cmd_id);
                let default_enabled = self
                    .entries
                    .iter()
                    .find(|e| entry_id(e) == ext_id)
                    .and_then(|e| e.extension.as_ref())
                    .and_then(|ext| ext.commands.iter().find(|c| c.id == cmd_id))
                    .is_none_or(|c| c.default_enabled);
                if enabled {
                    next.disabled_commands.retain(|k| k != &cmd_key);
                    if default_enabled {
                        next.enabled_commands.retain(|k| k != &cmd_key);
                    } else if !next.enabled_commands.iter().any(|k| k == &cmd_key) {
                        next.enabled_commands.push(cmd_key);
                    }
                } else {
                    next.enabled_commands.retain(|k| k != &cmd_key);
                    if default_enabled {
                        if !next.disabled_commands.iter().any(|k| k == &cmd_key) {
                            next.disabled_commands.push(cmd_key);
                        }
                    } else {
                        next.disabled_commands.retain(|k| k != &cmd_key);
                    }
                }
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
                let default_name = crate::i18n::t("New Folder");
                if value.trim_start().starts_with('{') {
                    let parsed: serde_json::Value =
                        serde_json::from_str(value).map_err(|_| "Invalid folder payload")?;
                    let after = parsed.get("after").and_then(|v| v.as_str());
                    extensions::create_folder_after(
                        &self.entries,
                        &mut next,
                        &default_name,
                        after,
                    )?;
                } else {
                    let parent = (!value.is_empty()).then_some(value);
                    extensions::create_folder(&self.entries, &mut next, &default_name, parent)?;
                }
            }
            "folderRename" => extensions::rename_folder(&mut next, value)?,
            "folderDelete" => extensions::delete_folder(&mut next, value)?,
            "folderItems" => extensions::set_folder_items(&self.entries, &mut next, value)?,
            "treeMove" => extensions::tree_move(&self.entries, &mut next, value)?,
            "toolsFolderCreate" => {
                let default_name = crate::i18n::t("New Folder");
                if value.trim_start().starts_with('{') {
                    let parsed: serde_json::Value =
                        serde_json::from_str(value).map_err(|_| "Invalid folder payload")?;
                    let after = parsed.get("after").and_then(|v| v.as_str());
                    let parent = parsed.get("parent").and_then(|v| v.as_str());
                    super::tools_layout::create_folder(
                        &self.entries,
                        &mut next,
                        &default_name,
                        after,
                        parent,
                    )?;
                } else {
                    let parent = (!value.is_empty()).then_some(value);
                    super::tools_layout::create_folder(
                        &self.entries,
                        &mut next,
                        &default_name,
                        None,
                        parent,
                    )?;
                }
            }
            "toolsSeparatorCreate" => {
                let after = (!value.is_empty()).then_some(value);
                super::tools_layout::create_separator(&self.entries, &mut next, after)?;
            }
            "toolsFolderRename" => super::tools_layout::rename_folder(&mut next, value)?,
            "toolsFolderDelete" => super::tools_layout::delete_item(&mut next, value)?,
            "toolsTreeMove" => super::tools_layout::tree_move(&self.entries, &mut next, value)?,
            "auto" => {
                if enabled && !self.started {
                    capture::spawn(self.shared.clone(), deliver).map_err(|e| e.to_string())?;
                    self.started = true;
                }
                next.auto_trigger = enabled;
            }
            "appearance" => {
                let mode = value
                    .parse::<u8>()
                    .ok()
                    .filter(|m| *m <= 2)
                    .ok_or("Invalid preference")?;
                next.theme = mode;
            }
            "language" => {
                match value {
                    "0" | "1" | "2" => {
                        let mode = value.parse::<u8>().unwrap_or(0);
                        next.language = mode;
                        next.language_code = None;
                    }
                    "auto" => {
                        next.language = 0;
                        next.language_code = None;
                    }
                    raw => {
                        let valid = mioclip_runtime::settings::validate_language_code(raw)
                            .ok_or("Invalid preference")?;
                        let lower = valid.to_ascii_lowercase();
                        if lower == "zh-cn" || lower == "zh" {
                            next.language = 1;
                            next.language_code = Some("zh-CN".to_owned());
                        } else if lower == "en" {
                            next.language = 2;
                            next.language_code = Some("en".to_owned());
                        } else {
                            next.language = 0;
                            next.language_code = Some(valid);
                        }
                    }
                }
                sync_extension_language(next.effective_language());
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
            "submenuLayout" => {
                let layout = value
                    .parse::<u8>()
                    .ok()
                    .and_then(mioclip_runtime::settings::SubmenuLayout::from_u8)
                    .ok_or("Invalid preference")?;
                next.submenu_layout = layout;
            }
            "barSize" => {
                let size = value
                    .parse::<u8>()
                    .ok()
                    .and_then(mioclip_runtime::settings::BarSize::from_u8)
                    .ok_or("Invalid preference")?;
                next.bar_size = size;
            }
            "toolsBarSize" => {
                let size = value
                    .parse::<u8>()
                    .ok()
                    .and_then(mioclip_runtime::settings::BarSize::from_u8)
                    .ok_or("Invalid preference")?;
                next.tools_bar_size = size;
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
            "toolsShortcut" => {
                let trimmed = value.trim();
                next.tools_hotkey = trimmed.to_owned();
                next.extra.insert(
                    "tools shortcut enabled".into(),
                    json!(enabled && !next.tools_hotkey.is_empty()),
                );
            }
            "toolsExtraTrigger" => {
                let mode = value
                    .parse::<u8>()
                    .ok()
                    .and_then(mioclip_runtime::settings::ToolsExtraTrigger::from_u8)
                    .ok_or("Invalid preference")?;
                next.tools_extra_trigger = mode;
            }
            "toolsMiddleHoldSensitivity" => {
                let level = value
                    .parse::<u8>()
                    .ok()
                    .and_then(mioclip_runtime::settings::ToolsMiddleHoldSensitivity::from_u8)
                    .ok_or("Invalid preference")?;
                next.tools_middle_hold_sensitivity = level;
            }
            "onboardingVersion" => {
                let ver = value.parse::<u32>().map_err(|_| "Invalid preference")?;
                next.onboarding_version = ver;
            }
            "toolsRule" if !value.is_empty() => {
                if !enabled {
                    next.tools_rules
                        .retain(|r| !r.pattern.eq_ignore_ascii_case(value));
                } else if value.starts_with('{') {
                    let parsed: serde_json::Value =
                        serde_json::from_str(value).map_err(|_| "Invalid tools rule")?;
                    let pattern = parsed
                        .get("pattern")
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or("Invalid tools rule pattern")?;
                    let policy_raw = parsed
                        .get("policy")
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|v| u8::try_from(v).ok())
                        .and_then(mioclip_core::ToolsBarRulePolicy::from_u8)
                        .ok_or("Invalid tools rule policy")?;
                    if let Some(existing) = next
                        .tools_rules
                        .iter_mut()
                        .find(|r| r.pattern.eq_ignore_ascii_case(pattern))
                    {
                        existing.policy = policy_raw;
                    } else {
                        next.tools_rules
                            .push(mioclip_core::ToolsBarRule::new(pattern, policy_raw));
                    }
                } else if let Some(existing) = next
                    .tools_rules
                    .iter_mut()
                    .find(|r| r.pattern.eq_ignore_ascii_case(value))
                {
                    existing.policy = match existing.policy {
                        mioclip_core::ToolsBarRulePolicy::DisableExtra => {
                            mioclip_core::ToolsBarRulePolicy::DisableHotkey
                        }
                        mioclip_core::ToolsBarRulePolicy::DisableHotkey => {
                            mioclip_core::ToolsBarRulePolicy::DisableAll
                        }
                        _ => mioclip_core::ToolsBarRulePolicy::DisableExtra,
                    };
                } else {
                    next.tools_rules
                        .push(mioclip_core::ToolsBarRule::disable_extra(value));
                }
            }
            "clipboardShortcut" => {
                let trimmed = value.trim();
                next.clipboard_hotkey = trimmed.to_owned();
                next.extra.insert(
                    "clipboard shortcut enabled".into(),
                    json!(enabled && !next.clipboard_hotkey.is_empty()),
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
                    revoke_extension_uis(self, value);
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
        let update_rules = matches!(key, "app" | "mode" | "site" | "toolsRule");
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
                | "undoLayout"
                | "redoLayout"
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
        #[cfg(not(test))]
        if matches!(
            key,
            "extension" | "options" | "refresh" | "language" | "undoLayout" | "redoLayout"
        ) {
            event_bus::sync_extensions(&self.entries, &self.prefs);
        }
        #[cfg(not(test))]
        super::live::sync_tools_extra_trigger(
            self.prefs.tools_extra_trigger,
            self.prefs.tools_middle_hold_sensitivity,
            super::tools_layout::has_enabled_tools_commands(&self.entries, &self.prefs),
        );
        if update_rules {
            self.refresh_rules();
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_dynamic_module_entries(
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
    pub(super) fn build_menu_entries(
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

    /// Builds the horizontal Tools Bar items from `tools_layout` (`tools_order` & `tools_folders`).
    #[cfg(test)]
    pub(crate) fn build_tools_bar_payload(
        &self,
        x: f64,
        y: f64,
        work_area: Option<[f32; 4]>,
    ) -> Option<ToolsBarPayload> {
        super::tools_layout::build_tools_bar_payload(&self.entries, &self.prefs, x, y, work_area)
    }

    pub(super) fn prepare_action(&mut self, revision: u32, index: u32) -> Option<PreparedAction> {
        let fg = win::foreground_window();
        #[cfg(target_os = "linux")]
        let fg_mismatch = self.source != 0
            && fg.is_some_and(|w| {
                w != win::to_hwnd(self.source) && !win::is_current_process_window(w)
            });
        #[cfg(not(target_os = "linux"))]
        let fg_mismatch = fg != Some(win::to_hwnd(self.source));
        if self.revision != revision || (!self.is_tools_bar && fg_mismatch) {
            return None;
        }
        #[cfg(target_os = "linux")]
        if !self.is_tools_bar && self.source != 0 && fg.is_some_and(win::is_current_process_window)
        {
            let _ = win::activate_window(win::to_hwnd(self.source));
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
            mioclip_runtime::types::LiveAction::ExtensionCommandGroup => {
                return None;
            }
            mioclip_runtime::types::LiveAction::ExtensionCommand {
                extension_id,
                command_id,
                item_id,
            } => {
                let ext_id = extension_id.clone();
                let cmd_id = command_id.clone();
                let item_id = item_id.clone();
                let target_hwnd = anchor.map_or(self.source, |a| a.3);
                self.buttons.clear();
                self.button_roots.clear();
                self.current_labels.clear();
                self.source = 0;
                self.is_tools_bar = false;
                self.shared.set_bar_hwnd(0);
                mioclip_core::hook::MouseHook::set_bar_active(false);
                if self.event == "hide" {
                    self.event.clear();
                }
                return Some(PreparedAction::RunExtensionCommand {
                    extension_id: ext_id,
                    command_id: cmd_id,
                    item_id,
                    target_hwnd,
                });
            }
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

#[cfg(test)]
mod diag_layer_tests {
    use super::*;

    #[test]
    fn target_to_diag_scope_maps_known_modules() {
        assert_eq!(target_to_diag_scope("mioclip_core::secret"), "secret");
        assert_eq!(
            target_to_diag_scope("mioclip_runtime::settings::mod"),
            "settings"
        );
        assert_eq!(
            target_to_diag_scope("mioclip_core::capture::clipboard"),
            "capture"
        );
        assert_eq!(target_to_diag_scope("mioclip_core::hook::win"), "capture");
        assert_eq!(
            target_to_diag_scope("mioclip_core::clipboard_monitor"),
            "capture"
        );
        assert_eq!(
            target_to_diag_scope("mioclip_runtime::subscriptions::manager"),
            "rules"
        );
        assert_eq!(target_to_diag_scope("mioclip_runtime::catalog"), "catalog");
        assert_eq!(target_to_diag_scope("mioclip_app::backend::store"), "store");
        assert_eq!(
            target_to_diag_scope("mioclip_app::backend::install"),
            "store"
        );
        assert_eq!(target_to_diag_scope("mioclip_runtime::backup"), "backup");
        assert_eq!(target_to_diag_scope("mioclip_app::updater"), "updater");
        assert_eq!(
            target_to_diag_scope("mioclip_app::backend::screen_ocr"),
            "ocr"
        );
        assert_eq!(
            target_to_diag_scope("mioclip_exec::javascript::bindings_net"),
            "exec"
        );
        assert_eq!(
            target_to_diag_scope("mioclip_app::backend::model"),
            "mioclip"
        );
    }

    #[test]
    fn diag_log_layer_filters_targets_and_visitor_tracks_diag_logged_flag() {
        assert!(!DiagLogLayer::is_mioclip_target("mioclip_js"));
        assert!(!DiagLogLayer::is_mioclip_target("reqwest::connect"));
        assert!(DiagLogLayer::is_mioclip_target("mioclip_core::secret"));

        let v = DiagLogVisitor {
            message: Some("DPAPI failed".into()),
            fields: vec!["account=ext.api_key".into()],
            ..Default::default()
        };
        assert!(!v.diag_logged);
        assert_eq!(v.finish(), "DPAPI failed (account=ext.api_key)");

        let v_skip = DiagLogVisitor {
            message: Some("already logged".into()),
            diag_logged: true,
            ..Default::default()
        };
        assert!(v_skip.diag_logged);
    }

    #[test]
    fn diag_log_layer_end_to_end_captures_anomalies_dedupes_filters_and_rotates() {
        use mioclip_core::diag_log;
        use tracing_subscriber::layer::SubscriberExt as _;

        struct ResetVerbose;
        impl Drop for ResetVerbose {
            fn drop(&mut self) {
                diag_log::set_verbose(false);
            }
        }
        let _reset_verbose = ResetVerbose;

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mioclip_e2e_diag_{nanos}"));
        let local_dir = dir.join("local");
        std::fs::create_dir_all(&local_dir).unwrap();
        let log_path = local_dir.join("diagnostic.log");
        let prev_path = diag_log::previous_log_path(&log_path);

        diag_log::init_for_path(log_path.clone());
        diag_log::set_verbose(false);

        let settings_path = dir.join("settings.json");
        std::fs::write(&settings_path, "{}").unwrap();
        std::fs::write(
            local_dir.join("secrets.json"),
            r#"{ "demo.ext": { "apiKey": "sk-super-secret-plain-123" } }"#,
        )
        .unwrap();

        let subscriber = tracing_subscriber::registry().with(DiagLogLayer);
        tracing::subscriber::with_default(subscriber, || {
            let _ = Settings::load(&settings_path);
            tracing::warn!(
                target: "mioclip_core::secret",
                account = "demo.ext.apiKey",
                error = "CryptProtectData failed (code=0x8009000b)",
                "DPAPI protection failed, keeping plaintext"
            );
            tracing::error!(
                target: "mioclip_app::updater",
                error = "network timeout",
                "update install_and_restart failed"
            );
            tracing::warn!(
                target: "mioclip_app::backend::store",
                diag_logged = true,
                "should be deduped"
            );
            tracing::warn!(target: "mioclip_js", "js console ignored by layer");
            tracing::warn!(target: "reqwest::connect", "external crate ignored");
            tracing::info!(
                target: "mioclip_app::backend::model",
                "info hidden when verbose off"
            );
            diag_log::set_verbose(true);
            tracing::info!(
                target: "mioclip_app::backend::model",
                "info visible when verbose on"
            );
            diag_log::set_verbose(false);
            diag_log::warn(
                "ext:demo.ext",
                "wsConnect failed (wss://example.com/ws): handshake error",
            );
        });
        diag_log::flush_log_file(&log_path);

        let content = std::fs::read_to_string(&log_path).unwrap();
        println!("=== E2E diagnostic.log ===\n{content}==========================");

        #[cfg(not(target_os = "linux"))]
        assert!(content.contains("local/secrets.json contains unprotected plaintext entries"));
        #[cfg(target_os = "linux")]
        assert!(!content.contains("local/secrets.json contains unprotected plaintext entries"));
        assert!(content.contains("demo.ext.apiKey"));
        assert!(content.contains("CryptProtectData failed (code=0x8009000b)"));
        assert!(content.contains("update install_and_restart failed"));
        assert!(content.contains("info visible when verbose on"));
        assert!(content.contains("wsConnect failed (wss://example.com/ws): handshake error"));

        assert!(!content.contains("sk-super-secret-plain-123"));
        assert!(!content.contains("should be deduped"));
        assert!(!content.contains("js console ignored by layer"));
        assert!(!content.contains("external crate ignored"));
        assert!(!content.contains("info hidden when verbose off"));

        let sys_page = diag_log::read_log_tail(
            &log_path,
            diag_log::DEFAULT_LOG_READ_BYTES,
            Some("warn"),
            Some("mioclip"),
            None,
        )
        .unwrap();
        let sys_scopes: Vec<&str> = sys_page.lines.iter().map(|l| l.scope.as_str()).collect();
        #[cfg(not(target_os = "linux"))]
        let expected_sys_scopes = vec!["settings", "secret", "updater"];
        #[cfg(target_os = "linux")]
        let expected_sys_scopes = vec!["secret", "updater"];
        assert_eq!(sys_scopes, expected_sys_scopes);

        let ext_page = diag_log::read_log_tail(
            &log_path,
            diag_log::DEFAULT_LOG_READ_BYTES,
            Some("warn"),
            Some("ext:demo.ext"),
            None,
        )
        .unwrap();
        assert_eq!(ext_page.lines.len(), 1);
        assert!(ext_page.lines[0].text.contains("wsConnect failed"));

        diag_log::init_for_path(log_path.clone());
        assert!(!log_path.exists());
        assert!(prev_path.exists());
        let prev_page = diag_log::read_log_tail(
            &prev_path,
            diag_log::DEFAULT_LOG_READ_BYTES,
            Some("warn"),
            Some("mioclip"),
            None,
        )
        .unwrap();
        assert_eq!(prev_page.lines.len(), expected_sys_scopes.len());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
