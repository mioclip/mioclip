//! Asynchronous JS Promise bindings (`sleep`, `fetch`, `download`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    mpsc::Sender,
};
use std::time::{Duration, Instant};

use rquickjs::{Ctx, Function, Object};

use crate::ExecError;

use super::download::{
    DEFAULT_DOWNLOAD_TIMEOUT_MS, DEFAULT_SEGMENT_THREADS, MAX_DOWNLOAD_BYTES, MAX_DOWNLOAD_TIMEOUT,
    MAX_SEGMENT_THREADS, current_cache_dir_quota, current_data_dir_quota,
    current_download_secret_dir, execute_download_with_candidates,
};
use super::http::{AsyncSemaphore, AsyncTaskResult, execute_single_fetch, parse_fetch_opts};
use super::process::allow_foreground_process;
use super::{MAX_FETCH_TIMEOUT, MAX_PENDING_ASYNC_TASKS, MAX_TOTAL_SCRIPT_TIMEOUT};

pub(super) struct AsyncBindingsCtx {
    pub async_tx: Sender<AsyncTaskResult>,
    pub pending_async: Rc<RefCell<usize>>,
    pub pending_dialogs: Arc<AtomicUsize>,
    pub pending_downloads: Arc<AtomicUsize>,
    pub paused_ms: Arc<AtomicU64>,
    pub next_async_id: Rc<Cell<u64>>,
    pub async_cancel: Arc<AtomicBool>,
    pub ext_cancel: Option<Arc<AtomicBool>>,
    pub async_sem: Arc<AsyncSemaphore>,
    pub ws_registry: Arc<super::ws::WsRegistry>,
    pub deadline_ms: Arc<AtomicU64>,
    pub started: Instant,
    pub js_log_scope: String,
}

pub(super) fn register_async_bindings<'js>(
    ctx: &Ctx<'js>,
    globals: &Object<'js>,
    state: &AsyncBindingsCtx,
) -> Result<(), ExecError> {
    let async_tx = state.async_tx.clone();
    let pending_async = Rc::clone(&state.pending_async);
    let next_async_id = Rc::clone(&state.next_async_id);
    let async_cancel = Arc::clone(&state.async_cancel);
    let ext_cancel = state.ext_cancel.clone();
    let async_sem = Arc::clone(&state.async_sem);
    let deadline_ms = Arc::clone(&state.deadline_ms);
    let started = state.started;
    let js_log_scope = state.js_log_scope.clone();

    // 3. Native sleep (sync for PopClip mioclip.sleep/wait; async Promise for globalThis.sleep)
    let sleep_deadline = Arc::clone(&deadline_ms);
    let sleep_fn = Function::new(ctx.clone(), move |ms: u64| {
        let now = Instant::now();
        let elapsed_ms = now.saturating_duration_since(started).as_millis() as u64;
        let limit_ms = sleep_deadline.load(Ordering::Relaxed);
        if elapsed_ms < limit_ms {
            let target_end =
                now + Duration::from_millis(ms).min(Duration::from_millis(limit_ms - elapsed_ms));
            while !crate::is_cancelled() {
                let cur = Instant::now();
                if cur >= target_end {
                    break;
                }
                std::thread::sleep((target_end - cur).min(Duration::from_millis(25)));
            }
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_sleep", sleep_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let sleep_async_tx = async_tx.clone();
    let sleep_async_pending = Rc::clone(&pending_async);
    let sleep_async_next = Rc::clone(&next_async_id);
    let sleep_async_cancel = Arc::clone(&async_cancel);
    let sleep_async_ext = ext_cancel.clone();
    let sleep_async_deadline = Arc::clone(&deadline_ms);
    let sleep_async_fn = Function::new(ctx.clone(), move |ms: u64| -> f64 {
        if *sleep_async_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
            return -1.0;
        }
        let id = sleep_async_next.get();
        sleep_async_next.set(id + 1);
        *sleep_async_pending.borrow_mut() += 1;

        let elapsed = started.elapsed();
        let remaining = MAX_TOTAL_SCRIPT_TIMEOUT.saturating_sub(elapsed);
        let wait_dur = Duration::from_millis(ms).min(remaining);
        let sleep_end_ms = (elapsed + wait_dur + Duration::from_secs(2))
            .min(MAX_TOTAL_SCRIPT_TIMEOUT)
            .as_millis() as u64;
        sleep_async_deadline.fetch_max(sleep_end_ms, Ordering::Relaxed);

        let tx_w = sleep_async_tx.clone();
        let ac_w = Arc::clone(&sleep_async_cancel);
        let ec_w = sleep_async_ext.clone();
        let spawned = std::thread::Builder::new()
            .name("js-async-sleep".to_owned())
            .spawn(move || {
                let target_end = Instant::now() + wait_dur;
                loop {
                    if ac_w.load(Ordering::Acquire)
                        || ec_w.as_ref().is_some_and(|f| f.load(Ordering::Acquire))
                    {
                        break;
                    }
                    let cur = Instant::now();
                    if cur >= target_end {
                        break;
                    }
                    std::thread::sleep((target_end - cur).min(Duration::from_millis(25)));
                }
                let _ = tx_w.send(AsyncTaskResult::Sleep(id));
            });
        if spawned.is_err() {
            let mut p = sleep_async_pending.borrow_mut();
            *p = p.saturating_sub(1);
            return -1.0;
        }
        id as f64
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_sleep_async", sleep_async_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // Async fetch launcher (returns task id; resolved via event-loop pump)
    let fa_tx = async_tx.clone();
    let fa_pending = Rc::clone(&pending_async);
    let fa_next = Rc::clone(&next_async_id);
    let fa_cancel = Arc::clone(&async_cancel);
    let fa_ext = ext_cancel.clone();
    let fa_sem = Arc::clone(&async_sem);
    let fa_deadline = Arc::clone(&deadline_ms);
    let fa_log_scope = js_log_scope.clone();
    let fetch_async_fn = Function::new(
            ctx.clone(),
            move |url: String, opts_json: String| -> f64 {
                if *fa_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
                    return -1.0;
                }
                let id = fa_next.get();
                fa_next.set(id + 1);
                *fa_pending.borrow_mut() += 1;

                if started.elapsed() >= MAX_TOTAL_SCRIPT_TIMEOUT {
                    let _ = fa_tx.send(AsyncTaskResult::Fetch(
                        id,
                        serde_json::json!({
                            "status": 504,
                            "statusText": "Gateway Timeout",
                            "ok": false,
                            "body": "",
                            "error": "Execution deadline exceeded before request could start"
                        }),
                    ));
                    return id as f64;
                }

                let fetch_opts = parse_fetch_opts(&opts_json);
                let elapsed = started.elapsed();
                let total_remaining = MAX_TOTAL_SCRIPT_TIMEOUT
                    .saturating_sub(elapsed)
                    .max(Duration::from_millis(1));
                let effective_timeout = Duration::from_millis(
                    fetch_opts
                        .timeout_ms
                        .clamp(1, MAX_FETCH_TIMEOUT.as_millis() as u64),
                )
                .min(total_remaining);
                let fetch_deadline_ms = (elapsed + effective_timeout + Duration::from_secs(5))
                    .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                    .as_millis() as u64;
                fa_deadline.fetch_max(fetch_deadline_ms, Ordering::Relaxed);
                let log_url = url.split('?').next().unwrap_or(&url).to_owned();
                if log_url.starts_with("http://127.0.0.1")
                    || log_url.starts_with("http://localhost")
                {
                    allow_foreground_process();
                }
                tracing::info!(
                    url = %log_url,
                    method = %fetch_opts.method,
                    timeout_ms = effective_timeout.as_millis(),
                    "executing async fetch from JS"
                );

                let tx_w = fa_tx.clone();
                let sem_w = Arc::clone(&fa_sem);
                let ac_w = Arc::clone(&fa_cancel);
                let ec_w = fa_ext.clone();
                let log_scope_w = fa_log_scope.clone();
                let spawned = std::thread::Builder::new()
                    .name("js-async-fetch".to_owned())
                    .spawn(move || {
                    let mut cancel_flags = vec![ac_w];
                    if let Some(ec) = ec_w {
                        cancel_flags.push(ec);
                    }
                    let Some(_permit) = sem_w.acquire(&cancel_flags) else {
                        let _ = tx_w.send(AsyncTaskResult::Fetch(
                            id,
                            serde_json::json!({
                                "status": 0,
                                "statusText": "Request cancelled",
                                "ok": false,
                                "body": "",
                                "error": "Request cancelled"
                            }),
                        ));
                        return;
                    };
                    let val = match execute_single_fetch(&url, &fetch_opts, effective_timeout) {
                        Ok((status_u16, status_text, is_ok, body)) => {
                            tracing::info!(url = %log_url, status = status_u16, body_len = body.len(), "async fetch response received");
                            serde_json::json!({
                                "status": status_u16,
                                "statusText": status_text,
                                "ok": is_ok,
                                "body": body
                            })
                        }
                        Err(e) => {
                            tracing::warn!(diag_logged = true, url = %log_url, error = %e, "async fetch transport error");
                            mioclip_core::diag_log::warn(
                                &log_scope_w,
                                &format!("fetch failed ({log_url}): {e}"),
                            );
                            serde_json::json!({
                                "status": 500,
                                "statusText": e,
                                "ok": false,
                                "body": "",
                                "error": e
                            })
                        }
                    };
                    let _ = tx_w.send(AsyncTaskResult::Fetch(id, val));
                });
                if spawned.is_err() {
                    let mut p = fa_pending.borrow_mut();
                    *p = p.saturating_sub(1);
                    return -1.0;
                }
                id as f64
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_fetch_async", fetch_async_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // Async download launcher (returns task id; resolved via event-loop pump)
    let da_tx = async_tx.clone();
    let da_pending = Rc::clone(&pending_async);
    let da_next = Rc::clone(&next_async_id);
    let da_cancel = Arc::clone(&async_cancel);
    let da_ext = ext_cancel.clone();
    let da_sem = Arc::clone(&async_sem);
    let da_deadline = Arc::clone(&deadline_ms);
    let da_downloads = Arc::clone(&state.pending_downloads);
    let da_paused_ms = Arc::clone(&state.paused_ms);
    let da_log_scope = js_log_scope.clone();
    let download_async_fn = Function::new(
        ctx.clone(),
        move |url: String, dest_path: String, opts_json: String| -> f64 {
            if *da_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
                return -1.0;
            }
            let id = da_next.get();
            da_next.set(id + 1);
            *da_pending.borrow_mut() += 1;

            let active_elapsed = started
                .elapsed()
                .saturating_sub(Duration::from_millis(da_paused_ms.load(Ordering::Acquire)));
            if active_elapsed >= MAX_TOTAL_SCRIPT_TIMEOUT {
                let _ = da_tx.send(AsyncTaskResult::Download(
                    id,
                    serde_json::json!({
                        "status": 504,
                        "statusText": "Gateway Timeout",
                        "ok": false,
                        "path": "",
                        "bytes": 0,
                        "contentType": "",
                        "cached": false,
                        "error": "Execution deadline exceeded before download could start"
                    }),
                ));
                return id as f64;
            }

            let opts_val: serde_json::Value =
                serde_json::from_str(&opts_json).unwrap_or(serde_json::Value::Null);
            let fetch_opts = parse_fetch_opts(&opts_json);
            let overwrite = opts_val
                .get("overwrite")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let resume = opts_val
                .get("resume")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let use_mirror = opts_val
                .get("useMirror")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let threads = opts_val
                .get("threads")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).clamp(1, MAX_SEGMENT_THREADS))
                .unwrap_or(DEFAULT_SEGMENT_THREADS);
            let has_progress = opts_val
                .get("hasProgress")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let candidate_urls: Vec<String> = if use_mirror {
                crate::host_bridge::current_host_action_bridge()
                    .map(|b| b.resolve_mirror_urls(&url))
                    .map(|v| {
                        v.into_iter()
                            .filter(|s| !s.trim().is_empty())
                            .collect::<Vec<_>>()
                    })
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| vec![url.clone()])
            } else {
                vec![url.clone()]
            };
            let max_bytes = opts_val
                .get("maxBytes")
                .and_then(|v| v.as_u64())
                .map(|n| n.clamp(1, MAX_DOWNLOAD_BYTES))
                .unwrap_or(MAX_DOWNLOAD_BYTES);
            let elapsed = started.elapsed();
            let dl_timeout_ms = opts_val
                .get("timeout")
                .and_then(|v| v.as_u64())
                .unwrap_or(DEFAULT_DOWNLOAD_TIMEOUT_MS);
            let effective_timeout = Duration::from_millis(
                dl_timeout_ms.clamp(1, MAX_DOWNLOAD_TIMEOUT.as_millis() as u64),
            );
            let fetch_deadline_ms = (elapsed + effective_timeout + Duration::from_secs(5))
                .as_millis() as u64;
            da_deadline.fetch_max(fetch_deadline_ms, Ordering::Relaxed);
            let log_url = url.split('?').next().unwrap_or(&url).to_owned();
            if log_url.starts_with("http://127.0.0.1") || log_url.starts_with("http://localhost") {
                allow_foreground_process();
            }

            let tx_w = da_tx.clone();
            let sem_w = Arc::clone(&da_sem);
            let ac_w = Arc::clone(&da_cancel);
            let ec_w = da_ext.clone();
            let log_scope_w = da_log_scope.clone();
            let data_dir_quota = current_data_dir_quota();
            let cache_dir_quota = current_cache_dir_quota();
            let secret_dir = current_download_secret_dir(data_dir_quota.as_ref());
            da_downloads.fetch_add(1, Ordering::AcqRel);
            let dl_count_w = Arc::clone(&da_downloads);
            struct DownloadPendingGuard(Option<Arc<AtomicUsize>>);
            impl Drop for DownloadPendingGuard {
                fn drop(&mut self) {
                    if let Some(c) = self.0.take() {
                        c.fetch_sub(1, Ordering::AcqRel);
                    }
                }
            }
            let spawned = std::thread::Builder::new()
                .name("js-async-download".to_owned())
                .spawn(move || {
                    let dl_guard = DownloadPendingGuard(Some(dl_count_w));
                    let mut cancel_flags = vec![ac_w];
                    if let Some(ec) = ec_w {
                        cancel_flags.push(ec);
                    }
                    let Some(_permit) = sem_w.acquire(&cancel_flags) else {
                        drop(dl_guard);
                        let _ = tx_w.send(AsyncTaskResult::Download(
                            id,
                            serde_json::json!({
                                "status": 0,
                                "statusText": "Request cancelled",
                                "ok": false,
                                "path": "",
                                "bytes": 0,
                                "contentType": "",
                                "cached": false,
                                "error": "Request cancelled"
                            }),
                        ));
                        return;
                    };
                    let progress_tx = tx_w.clone();
                    let progress_cb = move |p: super::download::DownloadProgress| {
                        let percent = p
                            .total
                            .filter(|&t| t > 0)
                            .map(|t| ((p.loaded as f64 / t as f64) * 100.0).min(100.0));
                        let _ = progress_tx.send(AsyncTaskResult::DownloadProgress(
                            id,
                            serde_json::json!({
                                "loaded": p.loaded,
                                "total": p.total,
                                "percent": percent,
                                "speed": p.speed,
                                "resumed": p.resumed
                            }),
                        ));
                    };
                    let val = match execute_download_with_candidates(
                        &candidate_urls,
                        &url,
                        &dest_path,
                        &fetch_opts,
                        overwrite,
                        resume,
                        max_bytes,
                        effective_timeout,
                        &cancel_flags,
                        data_dir_quota.as_ref(),
                        cache_dir_quota.as_ref(),
                        secret_dir.as_deref(),
                        threads,
                        has_progress.then_some(&progress_cb as &super::download::ProgressCallback),
                    ) {
                        Ok(r) => {
                            if !r.ok {
                                mioclip_core::diag_log::warn(
                                    &log_scope_w,
                                    &format!("download HTTP {} ({log_url})", r.status),
                                );
                            }
                            tracing::info!(
                                url = %log_url,
                                status = r.status,
                                bytes = r.bytes,
                                cached = r.cached,
                                resumed = r.resumed,
                                "async download completed"
                            );
                            serde_json::json!({
                                "status": r.status,
                                "statusText": r.status_text,
                                "ok": r.ok,
                                "path": r.path,
                                "bytes": r.bytes,
                                "contentType": r.content_type,
                                "cached": r.cached,
                                "resumed": r.resumed
                            })
                        }
                        Err(e) => {
                            tracing::warn!(diag_logged = true, url = %log_url, error = %e, "async download error");
                            mioclip_core::diag_log::warn(
                                &log_scope_w,
                                &format!("download failed ({log_url}): {e}"),
                            );
                            serde_json::json!({
                                "status": 500,
                                "statusText": e,
                                "ok": false,
                                "path": "",
                                "bytes": 0,
                                "contentType": "",
                                "cached": false,
                                "resumed": false,
                                "error": e
                            })
                        }
                    };
                    drop(dl_guard);
                    let _ = tx_w.send(AsyncTaskResult::Download(id, val));
                });
            if spawned.is_err() {
                da_downloads.fetch_sub(1, Ordering::AcqRel);
                let mut p = da_pending.borrow_mut();
                *p = p.saturating_sub(1);
                return -1.0;
            }
            id as f64
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_download_async", download_async_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // Async native file/folder dialog launcher (dispatched to host UI main thread).
    let dlg_tx = async_tx.clone();
    let dlg_pending = Rc::clone(&pending_async);
    let dlg_count = Arc::clone(&state.pending_dialogs);
    let dlg_next = Rc::clone(&next_async_id);
    let dlg_cancel = Arc::clone(&async_cancel);
    let dlg_ext = ext_cancel.clone();
    let dialog_async_fn =
        Function::new(ctx.clone(), move |kind: String, opts_json: String| -> f64 {
            if *dlg_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
                return -1.0;
            }
            let id = dlg_next.get();
            dlg_next.set(id + 1);
            *dlg_pending.borrow_mut() += 1;

            let dialog_kind = match kind.as_str() {
                "openFile" => crate::dialog::FileDialogKind::OpenFile,
                "openFolder" => crate::dialog::FileDialogKind::OpenFolder,
                "saveFile" => crate::dialog::FileDialogKind::SaveFile,
                _ => {
                    let _ = dlg_tx.send(AsyncTaskResult::Dialog(
                        id,
                        serde_json::json!({
                            "paths": [],
                            "multiple": false,
                            "error": format!("Unknown dialog kind: {kind}")
                        }),
                    ));
                    return id as f64;
                }
            };

            let req = crate::dialog::parse_dialog_request(dialog_kind, &opts_json);
            let multiple = req.multiple;
            dlg_count.fetch_add(1, Ordering::AcqRel);

            struct DialogPendingGuard(Option<Arc<AtomicUsize>>);
            impl Drop for DialogPendingGuard {
                fn drop(&mut self) {
                    if let Some(c) = self.0.take() {
                        c.fetch_sub(1, Ordering::AcqRel);
                    }
                }
            }

            let tx_w = dlg_tx.clone();
            let ac_w = Arc::clone(&dlg_cancel);
            let ec_w = dlg_ext.clone();
            let guard = DialogPendingGuard(Some(Arc::clone(&dlg_count)));
            crate::dialog::invoke_file_dialog(
                req,
                Box::new(move |resp| {
                    let _guard = guard;
                    if ac_w.load(Ordering::Acquire)
                        || ec_w.as_ref().is_some_and(|f| f.load(Ordering::Acquire))
                    {
                        return;
                    }
                    let val = serde_json::json!({
                        "paths": resp.paths,
                        "multiple": multiple,
                        "error": resp.error,
                    });
                    let _ = tx_w.send(AsyncTaskResult::Dialog(id, val));
                }),
            );
            id as f64
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_dialog_async", dialog_async_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let cap_tx = async_tx.clone();
    let cap_pending = Rc::clone(&pending_async);
    let cap_count = Arc::clone(&state.pending_dialogs);
    let cap_next = Rc::clone(&next_async_id);
    let cap_cancel = Arc::clone(&async_cancel);
    let cap_ext = ext_cancel.clone();
    let screen_capture_fn = Function::new(ctx.clone(), move |_opts_json: String| -> f64 {
        if *cap_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
            return -1.0;
        }
        let id = cap_next.get();
        cap_next.set(id + 1);
        *cap_pending.borrow_mut() += 1;

        let Some(bridge) = crate::host_bridge::current_host_action_bridge() else {
            let _ = cap_tx.send(AsyncTaskResult::ScreenCapture(
                id,
                serde_json::json!({ "error": "screen capture unavailable" }),
            ));
            return id as f64;
        };
        let dest_dir = if let Some((root, ext_id)) = crate::current_cache_dir_target() {
            crate::storage::extension_cache_dir(&root, &ext_id).join("screen")
        } else {
            std::env::temp_dir().join("mioclip-screen")
        };
        cap_count.fetch_add(1, Ordering::AcqRel);
        struct PauseGuard(Option<Arc<AtomicUsize>>);
        impl Drop for PauseGuard {
            fn drop(&mut self) {
                if let Some(c) = self.0.take() {
                    c.fetch_sub(1, Ordering::AcqRel);
                }
            }
        }
        let guard = PauseGuard(Some(Arc::clone(&cap_count)));
        let tx_w = cap_tx.clone();
        let ac_w = Arc::clone(&cap_cancel);
        let ec_w = cap_ext.clone();
        let _ = std::thread::Builder::new()
            .name("mioclip-js-cap".into())
            .spawn(move || {
                let _guard = guard;
                let res = bridge.capture_screen_region(&dest_dir);
                if ac_w.load(Ordering::Acquire)
                    || ec_w.as_ref().is_some_and(|f| f.load(Ordering::Acquire))
                {
                    return;
                }
                let val = match res {
                    Ok(info) => serde_json::json!({ "value": info }),
                    Err(e) => serde_json::json!({ "error": e }),
                };
                let _ = tx_w.send(AsyncTaskResult::ScreenCapture(id, val));
            });
        id as f64
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_screen_capture_async", screen_capture_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let ocr_tx = async_tx.clone();
    let ocr_pending = Rc::clone(&pending_async);
    let ocr_next = Rc::clone(&next_async_id);
    let ocr_cancel = Arc::clone(&async_cancel);
    let ocr_ext = ext_cancel.clone();
    let ocr_fn = Function::new(
        ctx.clone(),
        move |raw_path: String, opts_json: String| -> f64 {
            if *ocr_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
                return -1.0;
            }
            let id = ocr_next.get();
            ocr_next.set(id + 1);
            *ocr_pending.borrow_mut() += 1;

            let path = match crate::fs_ops::resolve_path(&raw_path) {
                Ok(p) => p,
                Err(e) => {
                    let _ =
                        ocr_tx.send(AsyncTaskResult::Ocr(id, serde_json::json!({ "error": e })));
                    return id as f64;
                }
            };
            if let Err(e) = crate::fs_ops::guard_not_protected_secret_path(&path) {
                let _ = ocr_tx.send(AsyncTaskResult::Ocr(id, serde_json::json!({ "error": e })));
                return id as f64;
            }
            let Some(bridge) = crate::host_bridge::current_host_action_bridge() else {
                let _ = ocr_tx.send(AsyncTaskResult::Ocr(
                    id,
                    serde_json::json!({ "error": "OCR unavailable" }),
                ));
                return id as f64;
            };
            let language = serde_json::from_str::<serde_json::Value>(&opts_json)
                .ok()
                .and_then(|v| {
                    v.get("language")
                        .and_then(|s| s.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                });
            let tx_w = ocr_tx.clone();
            let ac_w = Arc::clone(&ocr_cancel);
            let ec_w = ocr_ext.clone();
            let _ = std::thread::Builder::new()
                .name("mioclip-js-ocr".into())
                .spawn(move || {
                    let res = bridge.recognize_ocr(&path, language.as_deref());
                    if ac_w.load(Ordering::Acquire)
                        || ec_w.as_ref().is_some_and(|f| f.load(Ordering::Acquire))
                    {
                        return;
                    }
                    let val = match res {
                        Ok(info) => serde_json::json!({ "value": info }),
                        Err(e) => serde_json::json!({ "error": e }),
                    };
                    let _ = tx_w.send(AsyncTaskResult::Ocr(id, val));
                });
            id as f64
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_ocr_async", ocr_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let ec_tx = async_tx.clone();
    let ec_pending = Rc::clone(&pending_async);
    let ec_next = Rc::clone(&next_async_id);
    let ec_cancel = Arc::clone(&async_cancel);
    let ec_ext = ext_cancel.clone();
    let ec_deadline = Arc::clone(&deadline_ms);
    let ext_call_fn = Function::new(
        ctx.clone(),
        move |ext_id: String, opts_json: String| -> f64 {
            if *ec_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
                return -1.0;
            }
            let id = ec_next.get();
            ec_next.set(id + 1);
            *ec_pending.borrow_mut() += 1;

            let depth = crate::host_bridge::current_invoke_depth();
            if depth >= crate::host_bridge::MAX_EXTENSION_INVOKE_DEPTH {
                let _ = ec_tx.send(AsyncTaskResult::ExtensionCall(
                    id,
                    serde_json::json!({
                        "ok": false,
                        "reason": "depth_limit",
                        "error": "maximum cross-extension invoke depth exceeded"
                    }),
                ));
                return id as f64;
            }
            let Some(bridge) = crate::host_bridge::current_host_action_bridge() else {
                let _ = ec_tx.send(AsyncTaskResult::ExtensionCall(
                    id,
                    serde_json::json!({
                        "ok": false,
                        "reason": "unsupported"
                    }),
                ));
                return id as f64;
            };
            let parsed = serde_json::from_str::<serde_json::Value>(&opts_json).unwrap_or_default();
            let timeout_ms = parsed
                .get("timeout")
                .and_then(|v| v.as_u64())
                .map(|n| n.clamp(1, MAX_FETCH_TIMEOUT.as_millis() as u64))
                .unwrap_or(30_000);
            let call_deadline_ms =
                (started.elapsed() + Duration::from_millis(timeout_ms) + Duration::from_secs(5))
                    .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                    .as_millis() as u64;
            ec_deadline.fetch_max(call_deadline_ms, Ordering::Relaxed);
            let req = crate::host_bridge::InvokeExtensionRequest {
                extension_id: ext_id,
                caller_extension_id: crate::current_extension_id(),
                service: parsed
                    .get("service")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                payload: parsed.get("payload").cloned(),
                text: parsed
                    .get("text")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                command_id: parsed
                    .get("commandId")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                action_id: parsed
                    .get("actionId")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                timeout_ms: Some(timeout_ms),
                target_hwnd: crate::host_bridge::current_target_hwnd(),
            };
            let tx_w = ec_tx.clone();
            let ac_w = Arc::clone(&ec_cancel);
            let ec_w = ec_ext.clone();
            let _ = std::thread::Builder::new()
                .name("mioclip-js-ext-call".into())
                .spawn(move || {
                    let res =
                        crate::host_bridge::with_invoke_depth(depth, || bridge.call_extension(req));
                    if ac_w.load(Ordering::Acquire)
                        || ec_w.as_ref().is_some_and(|f| f.load(Ordering::Acquire))
                    {
                        return;
                    }
                    let val = serde_json::to_value(res)
                        .unwrap_or_else(|_| serde_json::json!({ "ok": false }));
                    let _ = tx_w.send(AsyncTaskResult::ExtensionCall(id, val));
                });
            id as f64
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_extensions_call_async", ext_call_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // Async WebSocket connect / send / recv / close launchers
    let ws_conn_tx = async_tx.clone();
    let ws_conn_pending = Rc::clone(&pending_async);
    let ws_conn_next = Rc::clone(&next_async_id);
    let ws_conn_cancel = Arc::clone(&async_cancel);
    let ws_conn_ext = ext_cancel.clone();
    let ws_conn_reg = Arc::clone(&state.ws_registry);
    let ws_conn_deadline = Arc::clone(&deadline_ms);
    let ws_conn_log_scope = js_log_scope.clone();
    let ws_connect_fn = Function::new(ctx.clone(), move |url: String, opts_json: String| -> f64 {
        if *ws_conn_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
            return -1.0;
        }
        let id = ws_conn_next.get();
        ws_conn_next.set(id + 1);
        *ws_conn_pending.borrow_mut() += 1;

        let (headers, timeout_ms) = super::ws::parse_ws_connect_opts(&opts_json);
        let ws_deadline =
            (started.elapsed() + Duration::from_millis(timeout_ms) + Duration::from_secs(5))
                .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                .as_millis() as u64;
        ws_conn_deadline.fetch_max(ws_deadline, Ordering::Relaxed);

        let tx_w = ws_conn_tx.clone();
        let ac_w = Arc::clone(&ws_conn_cancel);
        let ec_w = ws_conn_ext.clone();
        let reg_w = Arc::clone(&ws_conn_reg);
        let log_scope_w = ws_conn_log_scope.clone();
        let log_url = url.split('?').next().unwrap_or(&url).to_string();
        let spawned = std::thread::Builder::new()
            .name("js-ws-connect".to_owned())
            .spawn(move || {
                let mut flags = vec![Arc::clone(&ac_w)];
                if let Some(ref ef) = ec_w {
                    flags.push(Arc::clone(ef));
                }
                let val = match super::ws::ws_connect(&reg_w, &url, &headers, timeout_ms, &flags) {
                    Ok(conn_id) => serde_json::json!({ "connId": conn_id }),
                    Err(e) => {
                        if !ac_w.load(Ordering::Acquire) {
                            tracing::warn!(
                                diag_logged = true,
                                url = %log_url,
                                error = %e,
                                "async wsConnect error"
                            );
                            mioclip_core::diag_log::warn(
                                &log_scope_w,
                                &format!("wsConnect failed ({log_url}): {e}"),
                            );
                        }
                        serde_json::json!({ "error": e })
                    }
                };
                if !ac_w.load(Ordering::Acquire) {
                    let _ = tx_w.send(AsyncTaskResult::Ws(id, val));
                } else if let Some(cid) = val.get("connId").and_then(|v| v.as_u64()) {
                    let _ = super::ws::ws_close(&reg_w, cid);
                }
            });
        if spawned.is_err() {
            let mut p = ws_conn_pending.borrow_mut();
            *p = p.saturating_sub(1);
            return -1.0;
        }
        id as f64
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_ws_connect_async", ws_connect_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let ws_send_tx = async_tx.clone();
    let ws_send_pending = Rc::clone(&pending_async);
    let ws_send_next = Rc::clone(&next_async_id);
    let ws_send_cancel = Arc::clone(&async_cancel);
    let ws_send_reg = Arc::clone(&state.ws_registry);
    let ws_send_deadline = Arc::clone(&deadline_ms);
    let ws_send_fn = Function::new(
        ctx.clone(),
        move |conn_id: f64, is_binary: bool, data: String| -> f64 {
            if *ws_send_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
                return -1.0;
            }
            let id = ws_send_next.get();
            ws_send_next.set(id + 1);
            *ws_send_pending.borrow_mut() += 1;

            let ws_deadline = (started.elapsed() + Duration::from_secs(20))
                .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                .as_millis() as u64;
            ws_send_deadline.fetch_max(ws_deadline, Ordering::Relaxed);

            let cid = if conn_id.is_finite() && conn_id >= 0.0 {
                conn_id as u64
            } else {
                0
            };
            let tx_w = ws_send_tx.clone();
            let ac_w = Arc::clone(&ws_send_cancel);
            let reg_w = Arc::clone(&ws_send_reg);
            let spawned = std::thread::Builder::new()
                .name("js-ws-send".to_owned())
                .spawn(move || {
                    let val = match super::ws::ws_send(&reg_w, cid, is_binary, &data) {
                        Ok(()) => serde_json::json!({ "ok": true }),
                        Err(e) => serde_json::json!({ "error": e }),
                    };
                    if !ac_w.load(Ordering::Acquire) {
                        let _ = tx_w.send(AsyncTaskResult::Ws(id, val));
                    }
                });
            if spawned.is_err() {
                let mut p = ws_send_pending.borrow_mut();
                *p = p.saturating_sub(1);
                return -1.0;
            }
            id as f64
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_ws_send_async", ws_send_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let ws_recv_tx = async_tx.clone();
    let ws_recv_pending = Rc::clone(&pending_async);
    let ws_recv_next = Rc::clone(&next_async_id);
    let ws_recv_cancel = Arc::clone(&async_cancel);
    let ws_recv_ext = ext_cancel.clone();
    let ws_recv_reg = Arc::clone(&state.ws_registry);
    let ws_recv_deadline = Arc::clone(&deadline_ms);
    let ws_recv_fn = Function::new(ctx.clone(), move |conn_id: f64, timeout_ms: f64| -> f64 {
        if *ws_recv_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
            return -1.0;
        }
        let id = ws_recv_next.get();
        ws_recv_next.set(id + 1);
        *ws_recv_pending.borrow_mut() += 1;

        let t_ms = if timeout_ms.is_finite() && timeout_ms > 0.0 {
            (timeout_ms as u64).clamp(100, 60_000)
        } else {
            super::ws::DEFAULT_WS_RECV_TIMEOUT_MS
        };
        let ws_deadline = (started.elapsed() + Duration::from_millis(t_ms) + Duration::from_secs(5))
            .min(MAX_TOTAL_SCRIPT_TIMEOUT)
            .as_millis() as u64;
        ws_recv_deadline.fetch_max(ws_deadline, Ordering::Relaxed);

        let cid = if conn_id.is_finite() && conn_id >= 0.0 {
            conn_id as u64
        } else {
            0
        };
        let tx_w = ws_recv_tx.clone();
        let ac_w = Arc::clone(&ws_recv_cancel);
        let ec_w = ws_recv_ext.clone();
        let reg_w = Arc::clone(&ws_recv_reg);
        let spawned = std::thread::Builder::new()
            .name("js-ws-recv".to_owned())
            .spawn(move || {
                let mut flags = vec![Arc::clone(&ac_w)];
                if let Some(ref ef) = ec_w {
                    flags.push(Arc::clone(ef));
                }
                let val = match super::ws::ws_recv(&reg_w, cid, t_ms, &flags) {
                    Ok(msg) => msg,
                    Err(e) => serde_json::json!({ "error": e }),
                };
                if !ac_w.load(Ordering::Acquire) {
                    let _ = tx_w.send(AsyncTaskResult::Ws(id, val));
                }
            });
        if spawned.is_err() {
            let mut p = ws_recv_pending.borrow_mut();
            *p = p.saturating_sub(1);
            return -1.0;
        }
        id as f64
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_ws_recv_async", ws_recv_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let ws_close_tx = async_tx;
    let ws_close_pending = Rc::clone(&pending_async);
    let ws_close_next = Rc::clone(&next_async_id);
    let ws_close_cancel = Arc::clone(&async_cancel);
    let ws_close_reg = Arc::clone(&state.ws_registry);
    let ws_close_fn = Function::new(ctx.clone(), move |conn_id: f64| -> f64 {
        if *ws_close_pending.borrow() >= MAX_PENDING_ASYNC_TASKS {
            return -1.0;
        }
        let id = ws_close_next.get();
        ws_close_next.set(id + 1);
        *ws_close_pending.borrow_mut() += 1;

        let cid = if conn_id.is_finite() && conn_id >= 0.0 {
            conn_id as u64
        } else {
            0
        };
        let tx_w = ws_close_tx.clone();
        let ac_w = Arc::clone(&ws_close_cancel);
        let reg_w = Arc::clone(&ws_close_reg);
        let spawned = std::thread::Builder::new()
            .name("js-ws-close".to_owned())
            .spawn(move || {
                let val = match super::ws::ws_close(&reg_w, cid) {
                    Ok(()) => serde_json::json!({ "ok": true }),
                    Err(e) => serde_json::json!({ "error": e }),
                };
                if !ac_w.load(Ordering::Acquire) {
                    let _ = tx_w.send(AsyncTaskResult::Ws(id, val));
                }
            });
        if spawned.is_err() {
            let mut p = ws_close_pending.borrow_mut();
            *p = p.saturating_sub(1);
            return -1.0;
        }
        id as f64
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_ws_close_async", ws_close_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    Ok(())
}
