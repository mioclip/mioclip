//! JavaScript action execution using QuickJS engine (rquickjs).
//!
//! Provides an isolated, lightweight JavaScript runtime for executing
//! MioClip and PopClip extensions without Node.js or WebView2 dependencies.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use mioclip_ext::ScriptSource;
use rquickjs::{Context, Function, Runtime, Value};

use crate::{ExecError, Invocation};

/// Default execution timeout for pure JavaScript computation and shell steps.
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(10);

/// Default per-request timeout for `fetch` (and connect+headers timeout for streaming `fetch`).
const DEFAULT_FETCH_TIMEOUT_MS: u64 = 15_000;

/// Maximum per-request timeout allowed for `fetch(..., { timeout })`.
const MAX_FETCH_TIMEOUT: Duration = Duration::from_secs(60);

/// Default per-chunk silence timeout for streaming `fetch(..., { onChunk })`.
const DEFAULT_STREAM_IDLE_TIMEOUT_MS: u64 = 10_000;

/// Maximum per-chunk silence timeout allowed for streaming `fetch(..., { idleTimeout })`.
const MAX_STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(45);

/// Hard ceiling on total wall-clock execution time including HTTP requests.
const MAX_TOTAL_SCRIPT_TIMEOUT: Duration = Duration::from_secs(180);

/// Poll interval for cooperative cancellation during blocking HTTP operations.
const HTTP_CANCEL_POLL: Duration = Duration::from_millis(80);

/// Maximum in-flight async JS tasks (`fetch`, `download`, `sleep`) per execution
/// to prevent runaway scripts from spawning unbounded OS threads.
const MAX_PENDING_ASYNC_TASKS: usize = 64;

/// Per-run quota for `console.*` calls routed into the persistent diagnostic log.
const MAX_JS_LOG_ENTRIES_PER_RUN: usize = 50;
const MAX_JS_LOG_BYTES_PER_RUN: usize = 16 * 1024;

pub(crate) fn make_js_log_scope(identifier: Option<&str>) -> String {
    let raw = crate::current_extension_id()
        .or_else(|| {
            identifier
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "script".to_owned());
    format!("ext:{raw}")
}

/// Memory limit for QuickJS runtime (32 MB).
const MEMORY_LIMIT: usize = 32 * 1024 * 1024;

mod bindings_async;
mod bindings_net;
mod bindings_os;
mod bindings_storage;
mod bindings_ui;
mod download;
pub(crate) use download::cleanup_part_files_for_dest;
pub use download::cleanup_stale_download_parts;
pub mod event_host;
mod http;
mod polyfills;
mod process;
#[cfg(all(test, windows))]
mod tests;
mod ws;

use http::*;
use polyfills::*;

pub(super) struct JsOutcome {
    pub text: Option<String>,
    pub explicit_show: bool,
    pub show_large: bool,
    pub show_preview: bool,
    pub show_window: crate::BubbleWindowOpts,
    pub show_image: Option<crate::ImagePayload>,
    pub show_ui: Option<crate::ui::UiDoc>,
    pub show_settings: bool,
    pub failure_status: bool,
}

fn parse_window_opts(raw: &str) -> crate::BubbleWindowOpts {
    if raw.trim().is_empty() {
        return crate::BubbleWindowOpts::default();
    }
    serde_json::from_str::<crate::BubbleWindowOpts>(raw)
        .map(crate::BubbleWindowOpts::sanitized)
        .unwrap_or_default()
}

/// Runs a non-module JS script with a declarative UI event injected at `mioclip.input.uiEvent`.
pub fn run_ui_event(
    source: &ScriptSource,
    base: Option<&Path>,
    identifier: Option<&str>,
    event: &crate::ui::UiEventPayload,
    inv: &Invocation<'_>,
) -> Result<crate::Effect, ExecError> {
    let raw_script = match source {
        ScriptSource::Inline(code) => code.clone(),
        ScriptSource::File(file_name) => {
            let path = crate::resolve_script_file(base, file_name)?;
            std::fs::read_to_string(&path).map_err(|e| ExecError::Io(e.to_string()))?
        }
    };
    let ev_json = serde_json::to_string(event).unwrap_or_else(|_| "null".into());
    let wrapped = format!(
        "globalThis.mioclip.input.uiEvent = {ev_json};\nglobalThis.popclip.input.uiEvent = globalThis.mioclip.input.uiEvent;\n{raw_script}"
    );
    let outcome = run_outcome(&ScriptSource::Inline(wrapped), base, identifier, inv)?;
    if outcome.show_settings {
        return Ok(crate::Effect::ShowSettings);
    }
    if outcome.failure_status {
        return Ok(crate::Effect::ShowStatus { ok: false });
    }
    if let Some(doc) = outcome.show_ui {
        return Ok(crate::Effect::ShowUi(Box::new(doc)));
    }
    if let Some(img) = outcome.show_image {
        return Ok(crate::Effect::ShowImage {
            svg: img.svg,
            data_uri: img.data_uri,
            file_path: img.file_path,
            caption: img.caption,
            width: img.width,
            height: img.height,
            window: img.window,
        });
    }
    if outcome.explicit_show {
        return Ok(outcome
            .text
            .map_or(crate::Effect::None, |text| crate::Effect::ShowResult {
                text,
                pastable: outcome.show_preview && inv.can_paste,
                large: outcome.show_large,
                preview: outcome.show_preview,
                window: outcome.show_window,
            }));
    }
    Ok(crate::Effect::None)
}

fn clean_path_candidate(raw: &str) -> &str {
    raw.trim().trim_matches(['"', '\'', '`']).trim()
}

pub(crate) fn current_platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        std::env::consts::OS
    }
}

fn is_plausible_local_path(expanded: &str) -> bool {
    if expanded.is_empty()
        || expanded.len() > 1024
        || expanded.contains(['\r', '\n', '\0'])
        || expanded.contains("://")
        || expanded.starts_with(r"\\")
        || expanded.starts_with("//")
    {
        return false;
    }

    #[cfg(windows)]
    {
        if expanded.contains(['<', '>', '"', '|', '?', '*']) {
            return false;
        }
        let bytes = expanded.as_bytes();
        let has_drive_prefix =
            bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
        if let Some(colon_pos) = expanded.find(':')
            && (!has_drive_prefix || colon_pos != 1 || expanded[2..].contains(':'))
        {
            return false;
        }
        expanded.contains('\\') || expanded.contains('/') || has_drive_prefix
    }

    #[cfg(not(windows))]
    {
        expanded.contains('/')
    }
}

pub(crate) fn build_input_json(inv: &Invocation<'_>) -> serde_json::Value {
    let urls: Vec<String> = mioclip_ext::detect::find_urls(inv.full_text)
        .into_iter()
        .map(mioclip_ext::detect::normalize_validated_url)
        .collect();
    let emails: Vec<&str> = mioclip_ext::detect::find_emails(inv.full_text);
    let mut paths: Vec<String> = Vec::new();
    let whole_exp = mioclip_ext::detect::expand_path(clean_path_candidate(inv.full_text));
    if is_plausible_local_path(&whole_exp) && mioclip_ext::detect::path_exists(&whole_exp) {
        paths.push(whole_exp);
    } else if inv.full_text.contains('\n') {
        for line in inv.full_text.lines().take(20) {
            let exp = mioclip_ext::detect::expand_path(clean_path_candidate(line));
            if is_plausible_local_path(&exp) && mioclip_ext::detect::path_exists(&exp) {
                paths.push(exp);
            }
        }
    }
    let non_http_urls: Vec<String> = inv
        .full_text
        .split_whitespace()
        .filter_map(|tok| {
            let clean = tok.trim_matches(|c: char| {
                matches!(c, '(' | ')' | '<' | '>' | '"' | '\'' | ',' | ';')
            });
            let (scheme, rest) = clean.split_once(':')?;
            if scheme.len() >= 2
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
                && !matches!(
                    scheme.to_ascii_lowercase().as_str(),
                    "http" | "https" | "c" | "d" | "e" | "f"
                )
                && (rest.starts_with("//") || scheme.eq_ignore_ascii_case("mailto"))
            {
                Some(clean.to_owned())
            } else {
                None
            }
        })
        .collect();
    serde_json::json!({
        "text": inv.matched,
        "matched": inv.matched,
        "matchedText": inv.matched,
        "fullText": inv.full_text,
        "html": inv.html.unwrap_or(""),
        "markdown": inv.markdown.unwrap_or(""),
        "rtf": "",
        "data": {
            "urls": urls,
            "nonHttpUrls": non_http_urls,
            "emails": emails,
            "paths": paths,
            "matchedText": inv.matched,
        }
    })
}

pub(crate) fn build_context_json(inv: &Invocation<'_>, base: Option<&Path>) -> serde_json::Value {
    let dirs = crate::system_dirs();
    serde_json::json!({
        "appName": inv.app_name,
        "appIdentifier": inv.process,
        "process": inv.process,
        "platform": current_platform(),
        "language": mioclip_ext::user_language(),
        "theme": crate::context_theme(),
        "appVersion": env!("CARGO_PKG_VERSION"),
        "extensionDir": base.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        "dataDir": "",
        "cacheDir": "",
        "homeDir": dirs.home_dir,
        "desktopDir": dirs.desktop_dir,
        "downloadsDir": dirs.downloads_dir,
        "tempDir": dirs.temp_dir,
        "canPaste": inv.can_paste,
        "canCut": inv.can_cut,
        "hasFormatting": inv.html.is_some_and(|h| !h.trim().is_empty()),
    })
}

pub(crate) fn build_modifiers_json(inv: &Invocation<'_>) -> serde_json::Value {
    let primary = if cfg!(target_os = "macos") {
        inv.modifiers.win
    } else {
        inv.modifiers.ctrl
    };
    let command = if cfg!(target_os = "macos") {
        inv.modifiers.win
    } else {
        false
    };
    serde_json::json!({
        "shift": inv.modifiers.shift,
        "control": inv.modifiers.ctrl,
        "option": inv.modifiers.alt,
        "alt": inv.modifiers.alt,
        "command": command,
        "primary": primary,
    })
}

#[cfg(test)]
pub(crate) fn tests_net_ui_inv_helper<'a>(
    options: &'a std::collections::HashMap<String, String>,
) -> Invocation<'a> {
    Invocation {
        full_text: "",
        matched: "",
        html: None,
        markdown: None,
        options,
        boolean_options: None,
        number_options: None,
        item: None,
        modifiers: mioclip_ext::keycombo::Modifiers::default(),
        can_paste: true,
        can_cut: false,
        app_name: "",
        process: "",
        copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
        paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
        paste_settle_ms: None,
    }
}

#[cfg(all(test, windows))]
pub(super) fn run(
    source: &ScriptSource,
    base: Option<&Path>,
    identifier: Option<&str>,
    inv: &Invocation<'_>,
) -> Result<Option<String>, ExecError> {
    run_outcome(source, base, identifier, inv).map(|o| o.text)
}

pub(super) fn run_outcome(
    source: &ScriptSource,
    base: Option<&Path>,
    identifier: Option<&str>,
    inv: &Invocation<'_>,
) -> Result<JsOutcome, ExecError> {
    let script_code = match source {
        ScriptSource::Inline(code) => code.clone(),
        ScriptSource::File(file_name) => {
            let path = crate::resolve_script_file(base, file_name)?;
            std::fs::read_to_string(&path).map_err(|e| ExecError::Io(e.to_string()))?
        }
    };

    if crate::is_cancelled() {
        return Err(ExecError::Cancelled);
    }
    let runtime = Runtime::new().map_err(|e| ExecError::JavaScript(e.to_string()))?;
    runtime.set_memory_limit(MEMORY_LIMIT);

    let started = Instant::now();
    let deadline_ms = Arc::new(AtomicU64::new(SCRIPT_TIMEOUT.as_millis() as u64));
    let pending_dialogs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let pending_downloads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let paused_ms = Arc::new(AtomicU64::new(0));
    let interrupt_deadline = Arc::clone(&deadline_ms);
    let interrupt_dialogs = Arc::clone(&pending_dialogs);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        crate::is_cancelled()
            || (interrupt_dialogs.load(Ordering::Acquire) == 0
                && started.elapsed().as_millis() as u64
                    > interrupt_deadline.load(Ordering::Relaxed))
    })));

    let context = Context::full(&runtime).map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let js_log_scope = make_js_log_scope(identifier);

    let ui_rec = bindings_ui::UiOutcomeRecorders::new();
    let last_shown_text = Rc::clone(&ui_rec.last_shown_text);
    let explicit_show = Rc::clone(&ui_rec.explicit_show);
    let show_large = Rc::clone(&ui_rec.show_large);
    let show_preview = Rc::clone(&ui_rec.show_preview);
    let show_window = Rc::clone(&ui_rec.show_window);
    let show_image = Rc::clone(&ui_rec.show_image);
    let offline_ui_model = Rc::clone(&ui_rec.offline_ui_model);
    let live_ui_emitted = Rc::clone(&ui_rec.live_ui_emitted);
    let show_settings = Rc::clone(&ui_rec.show_settings);
    let explicit_failure = Rc::clone(&ui_rec.explicit_failure);

    context.with(|ctx| -> Result<JsOutcome, ExecError> {
        let globals = ctx.globals();

        // Per-invocation lightweight async task loop state (no Tokio dependency, max 8 concurrent).
        let (async_tx, async_rx) = std::sync::mpsc::channel::<AsyncTaskResult>();
        let pending_async = Rc::new(RefCell::new(0usize));
        let next_async_id = Rc::new(std::cell::Cell::new(1u64));
        let async_cancel = Arc::new(AtomicBool::new(false));
        let async_sem = Arc::new(AsyncSemaphore::new(MAX_ASYNC_CONCURRENCY));
        let ws_registry = Arc::new(ws::WsRegistry::new());
        let ext_cancel = crate::current_cancel_flag();
        let async_ctx = bindings_async::AsyncBindingsCtx {
            async_tx,
            pending_async: Rc::clone(&pending_async),
            pending_dialogs: Arc::clone(&pending_dialogs),
            pending_downloads: Arc::clone(&pending_downloads),
            paused_ms: Arc::clone(&paused_ms),
            next_async_id,
            async_cancel: Arc::clone(&async_cancel),
            ext_cancel,
            async_sem,
            ws_registry: Arc::clone(&ws_registry),
            deadline_ms: Arc::clone(&deadline_ms),
            started,
            js_log_scope: js_log_scope.clone(),
        };

        bindings_os::register_os_and_process_bindings(&ctx, &globals, inv, &deadline_ms, started)?;
        bindings_async::register_async_bindings(&ctx, &globals, &async_ctx)?;
        bindings_net::register_sync_net_bindings(
            &ctx,
            &globals,
            &deadline_ms,
            &paused_ms,
            started,
            &js_log_scope,
        )?;
        bindings_storage::register_fs_and_storage_bindings(&ctx, &globals, &deadline_ms, started)?;
        bindings_ui::register_ui_and_log_bindings(&ctx, &globals, inv, &ui_rec, &js_log_scope)?;

        // 10. Construct options object (convert declared booleans/numbers; keep other values as strings)
        let options_obj = rquickjs::Object::new(ctx.clone())
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        for (k, v) in inv.options {
            let is_bool_opt = inv.boolean_options.is_none_or(|set| set.contains(k));
            let is_num_opt = inv.number_options.is_some_and(|set| set.contains(k));
            if is_bool_opt && (v == "1" || v.eq_ignore_ascii_case("true")) {
                options_obj
                    .set(k.as_str(), true)
                    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
            } else if is_bool_opt && (v == "0" || v.eq_ignore_ascii_case("false")) {
                options_obj
                    .set(k.as_str(), false)
                    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
            } else if is_num_opt
                && let Ok(num) = v.trim().parse::<f64>()
                && num.is_finite()
            {
                options_obj
                    .set(k.as_str(), num)
                    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
            } else {
                options_obj
                    .set(k.as_str(), v.as_str())
                    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
            }
        }
        globals
            .set("__mioclip_options_obj", options_obj)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 11. Inject environment bootstrap
        let input_json = serde_json::to_string(&build_input_json(inv)).unwrap_or_else(|_| "{}".into());
        let context_json =
            serde_json::to_string(&build_context_json(inv, base)).unwrap_or_else(|_| "{}".into());
        let modifiers_json = serde_json::to_string(&build_modifiers_json(inv)).unwrap_or_else(|_| "{}".into());
        let identifier_json =
            serde_json::to_string(identifier.unwrap_or_default()).unwrap_or_else(|_| "\"\"".into());
        let process_json = serde_json::to_string(inv.process).unwrap_or_else(|_| "\"\"".into());
        let item_json = inv
            .item
            .and_then(|v| serde_json::to_string(v).ok())
            .unwrap_or_else(|| "null".into());


        let bootstrap_code = build_bootstrap_code(
            &input_json,
            &context_json,
            &modifiers_json,
            &item_json,
            &identifier_json,
            &process_json,
        );


        ctx.eval::<(), _>(WEB_POLYFILLS).map_err(|e| {
            if crate::is_cancelled() {
                ExecError::Cancelled
            } else {
                ExecError::JavaScript(format!("Polyfill error: {e}"))
            }
        })?;

        ctx.eval::<(), _>(bootstrap_code).map_err(|e| {
            if crate::is_cancelled() {
                ExecError::Cancelled
            } else {
                ExecError::JavaScript(format!("Bootstrap error: {e}"))
            }
        })?;

        // 12. Execute user script inside async IIFE
        let wrapped_code = format!("(async function() {{\n{}\n}})()", script_code);

        let eval_res: rquickjs::Result<Value> = ctx.eval(wrapped_code);
        let val = match eval_res {
            Ok(v) => v,
            Err(e) => {
                if crate::is_cancelled() {
                    return Err(ExecError::Cancelled);
                }
                let err_msg = ctx
                    .catch()
                    .as_exception()
                    .map(|exc| {
                        let msg = exc.message().unwrap_or_default();
                        let stack = exc.stack().unwrap_or_default();
                        if stack.is_empty() {
                            msg
                        } else {
                            format!("{msg}\n{stack}")
                        }
                    })
                    .unwrap_or_else(|| e.to_string());
                return Err(ExecError::JavaScript(err_msg));
            }
        };

        // If returned a Promise, drive QuickJS microtasks + Rust async task channel until resolved.
        let resolved_val = if let Some(promise) = val.as_promise() {
            const MAX_DIALOG_WAIT: Duration = Duration::from_secs(1800);
            let mut dialog_wait_started: Option<Instant> = None;
            let mut dialog_paused_ms: u64 = 0;
            let mut download_wait_started: Option<Instant> = None;
            let mut download_paused_ms: u64 = 0;
            let mut last_loop_paused_ms: u64 = 0;
            let sync_loop_paused = |dialog_ms: u64, dl_ms: u64, last: &mut u64| {
                let total = dialog_ms.saturating_add(dl_ms);
                let delta = total.saturating_sub(*last);
                if delta > 0 {
                    paused_ms.fetch_add(delta, Ordering::AcqRel);
                    *last = total;
                }
            };
            let resolve_fn: Function = ctx
                .globals()
                .get("__mioclip_resolve_task")
                .map_err(|e| ExecError::JavaScript(e.to_string()))?;
            let pump_res: rquickjs::Result<Value> = loop {
                while ctx.execute_pending_job() {}
                if let Some(res) = promise.result::<Value>() {
                    break res;
                }
                if *pending_async.borrow() == 0 {
                    break Err(rquickjs::Error::WouldBlock);
                }
                if crate::is_cancelled() {
                    async_cancel.store(true, Ordering::Release);
                    return Err(ExecError::Cancelled);
                }
                let waiting_dialog = pending_dialogs.load(Ordering::Acquire) > 0;
                let waiting_download = pending_downloads.load(Ordering::Acquire) > 0;
                if waiting_dialog {
                    if let Some(ws) = download_wait_started.take() {
                        download_paused_ms =
                            download_paused_ms.saturating_add(ws.elapsed().as_millis() as u64);
                        sync_loop_paused(
                            dialog_paused_ms,
                            download_paused_ms,
                            &mut last_loop_paused_ms,
                        );
                    }
                    let ws = *dialog_wait_started.get_or_insert_with(Instant::now);
                    if ws.elapsed() >= MAX_DIALOG_WAIT {
                        async_cancel.store(true, Ordering::Release);
                        return Err(ExecError::JavaScript(
                            "File dialog timed out after 30 minutes".into(),
                        ));
                    }
                } else if waiting_download {
                    if let Some(ws) = dialog_wait_started.take() {
                        dialog_paused_ms =
                            dialog_paused_ms.saturating_add(ws.elapsed().as_millis() as u64);
                        sync_loop_paused(
                            dialog_paused_ms,
                            download_paused_ms,
                            &mut last_loop_paused_ms,
                        );
                    }
                    let ws = *download_wait_started.get_or_insert_with(Instant::now);
                    if download_paused_ms.saturating_add(ws.elapsed().as_millis() as u64)
                        >= download::MAX_DOWNLOAD_WAIT.as_millis() as u64
                    {
                        async_cancel.store(true, Ordering::Release);
                        return Err(ExecError::JavaScript(
                            "Download timed out after 30 minutes".into(),
                        ));
                    }
                } else {
                    let mut flushed = false;
                    if let Some(ws) = dialog_wait_started.take() {
                        dialog_paused_ms =
                            dialog_paused_ms.saturating_add(ws.elapsed().as_millis() as u64);
                        flushed = true;
                    }
                    if let Some(ws) = download_wait_started.take() {
                        download_paused_ms =
                            download_paused_ms.saturating_add(ws.elapsed().as_millis() as u64);
                        flushed = true;
                    }
                    if flushed {
                        sync_loop_paused(
                            dialog_paused_ms,
                            download_paused_ms,
                            &mut last_loop_paused_ms,
                        );
                        let resumed_deadline = started
                            .elapsed()
                            .as_millis()
                            .saturating_add(SCRIPT_TIMEOUT.as_millis())
                            as u64;
                        deadline_ms.fetch_max(resumed_deadline, Ordering::Relaxed);
                    }
                    if started.elapsed().as_millis() as u64
                        >= (MAX_TOTAL_SCRIPT_TIMEOUT.as_millis() as u64)
                            .saturating_add(paused_ms.load(Ordering::Acquire))
                    {
                        async_cancel.store(true, Ordering::Release);
                        return Err(ExecError::JavaScript(
                            "Execution deadline exceeded while awaiting async operation".into(),
                        ));
                    }
                }
                match async_rx.recv_timeout(HTTP_CANCEL_POLL) {
                    Ok(task_res) => {
                        if let AsyncTaskResult::DownloadProgress(id, v) = task_res {
                            let step_deadline_ms = (started.elapsed() + SCRIPT_TIMEOUT)
                                .as_millis()
                                as u64;
                            deadline_ms.fetch_max(step_deadline_ms, Ordering::Relaxed);
                            if let Err(e) = resolve_fn.call::<_, Value>((
                                id as f64,
                                "downloadProgress",
                                v.to_string(),
                            )) {
                                break Err(e);
                            }
                            continue;
                        }
                        let mut p = pending_async.borrow_mut();
                        *p = p.saturating_sub(1);
                        drop(p);
                        if matches!(
                            task_res,
                            AsyncTaskResult::Dialog(..) | AsyncTaskResult::ScreenCapture(..)
                        ) && pending_dialogs.load(Ordering::Acquire) == 0
                            && let Some(ws) = dialog_wait_started.take()
                        {
                            dialog_paused_ms =
                                dialog_paused_ms.saturating_add(ws.elapsed().as_millis() as u64);
                            sync_loop_paused(
                                dialog_paused_ms,
                                download_paused_ms,
                                &mut last_loop_paused_ms,
                            );
                        }
                        if matches!(task_res, AsyncTaskResult::Download(..))
                            && pending_downloads.load(Ordering::Acquire) == 0
                            && let Some(ws) = download_wait_started.take()
                        {
                            download_paused_ms =
                                download_paused_ms.saturating_add(ws.elapsed().as_millis() as u64);
                            sync_loop_paused(
                                dialog_paused_ms,
                                download_paused_ms,
                                &mut last_loop_paused_ms,
                            );
                        }
                        let step_deadline_ms = (started.elapsed() + SCRIPT_TIMEOUT)
                            .as_millis()
                            .min(
                                MAX_TOTAL_SCRIPT_TIMEOUT.as_millis()
                                    + u128::from(paused_ms.load(Ordering::Acquire)),
                            ) as u64;
                        deadline_ms.fetch_max(step_deadline_ms, Ordering::Relaxed);
                        let (id, kind, payload) = match task_res {
                            AsyncTaskResult::Fetch(id, v) => (id, "fetch", v.to_string()),
                            AsyncTaskResult::Download(id, v) => (id, "download", v.to_string()),
                            AsyncTaskResult::DownloadProgress(..) => continue,
                            AsyncTaskResult::Dialog(id, v) => (id, "dialog", v.to_string()),
                            AsyncTaskResult::ScreenCapture(id, v) => {
                                (id, "screenCapture", v.to_string())
                            }
                            AsyncTaskResult::Ocr(id, v) => (id, "ocr", v.to_string()),
                            AsyncTaskResult::ExtensionCall(id, v) => {
                                (id, "extCall", v.to_string())
                            }
                            AsyncTaskResult::Ws(id, v) => (id, "ws", v.to_string()),
                            AsyncTaskResult::Sleep(id) => (id, "sleep", String::new()),
                        };
                        if let Err(e) = resolve_fn.call::<_, Value>((id as f64, kind, payload)) {
                            break Err(e);
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        break Err(rquickjs::Error::WouldBlock);
                    }
                }
            };
            async_cancel.store(true, Ordering::Release);
            ws_registry.close_all();
            match pump_res {
                Ok(v) => v,
                Err(rquickjs::Error::WouldBlock) => {
                    if crate::is_cancelled() {
                        return Err(ExecError::Cancelled);
                    }
                    return Err(ExecError::JavaScript(
                        "JavaScript asynchronous operation did not resolve (unresolved Promise or unsupported timer)"
                            .into(),
                    ));
                }
                Err(e) => {
                    if crate::is_cancelled() {
                        return Err(ExecError::Cancelled);
                    }
                    let err_msg = ctx
                        .catch()
                        .as_exception()
                        .map(|exc| {
                            let msg = exc.message().unwrap_or_default();
                            let stack = exc.stack().unwrap_or_default();
                            if stack.is_empty() {
                                msg
                            } else {
                                format!("{msg}\n{stack}")
                            }
                        })
                        .unwrap_or_else(|| e.to_string());
                    return Err(ExecError::JavaScript(err_msg));
                }
            }
        } else {
            async_cancel.store(true, Ordering::Release);
            val
        };

        // Check if explicit failure was triggered
        let mut failure_status = false;
        if let Some(err) = explicit_failure.take() {
            if err.trim().is_empty() {
                failure_status = true;
            } else {
                return Err(ExecError::JavaScript(err));
            }
        }

        // Value conversion:
        // 1. If explicit return string or coerced value, use it.
        // 2. If null/undefined, fallback to last_shown_text from showText/showSuccess.
        let text = if resolved_val.is_null() || resolved_val.is_undefined() {
            last_shown_text.borrow().clone()
        } else if let Some(js_str) = resolved_val.as_string() {
            Some(
                js_str
                    .to_string()
                    .map_err(|e| ExecError::JavaScript(e.to_string()))?,
            )
        } else if let Ok(coerced) = resolved_val.get::<rquickjs::Coerced<String>>() {
            Some(coerced.0)
        } else {
            last_shown_text.borrow().clone()
        };
        Ok(JsOutcome {
            text,
            explicit_show: *explicit_show.borrow(),
            show_large: *show_large.borrow(),
            show_preview: *show_preview.borrow(),
            show_window: show_window.borrow().clone(),
            show_image: show_image.borrow().clone(),
            // Single-authority commit (RFC §5.4): when live updates were emitted on the
            // active channel, do NOT emit a duplicate final Effect::ShowUi snapshot.
            show_ui: if *live_ui_emitted.borrow() {
                None
            } else {
                offline_ui_model.borrow().as_ref().map(crate::ui::UiModel::to_doc)
            },
            show_settings: *show_settings.borrow(),
            failure_status,
        })
    })
}

#[cfg(test)]
mod path_probe_tests {
    use super::is_plausible_local_path;

    #[test]
    fn rejects_prose_logs_urls_and_unc_paths() {
        assert!(!is_plausible_local_path(""));
        assert!(!is_plausible_local_path("   "));
        assert!(!is_plausible_local_path("plain prose line"));
        assert!(!is_plausible_local_path(
            "2026-12-26T02:06:11.443Z DEBUG foo"
        ));
        assert!(!is_plausible_local_path("key: value"));
        assert!(!is_plausible_local_path("https://example.com/a/b"));
        assert!(!is_plausible_local_path(r"\\server\share\file.txt"));
        assert!(!is_plausible_local_path("//server/share/file.txt"));
        assert!(!is_plausible_local_path("line1\nline2"));
        assert!(!is_plausible_local_path("bad\0path"));
        assert!(!is_plausible_local_path(&"a/".repeat(600)));
    }

    #[test]
    fn accepts_plausible_local_paths() {
        #[cfg(windows)]
        {
            assert!(is_plausible_local_path(r"C:\Users\demo\file.txt"));
            assert!(is_plausible_local_path("C:/Users/demo/file.txt"));
            assert!(is_plausible_local_path(r"relative\sub\file.rs"));
            assert!(is_plausible_local_path("relative/sub/file.rs"));
            assert!(is_plausible_local_path("C:"));
            assert!(!is_plausible_local_path(r"C:\bad<name>.txt"));
            assert!(!is_plausible_local_path(r"C:\bad:stream"));
        }
        #[cfg(not(windows))]
        {
            assert!(is_plausible_local_path("/usr/local/bin"));
            assert!(is_plausible_local_path("relative/sub/file.rs"));
        }
    }
}
