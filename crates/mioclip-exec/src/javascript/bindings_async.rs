//! Asynchronous JS Promise bindings (`sleep`, `fetch`, `download`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::Sender,
};
use std::time::{Duration, Instant};

use rquickjs::{Ctx, Function, Object};

use crate::ExecError;

use super::download::{
    MAX_DOWNLOAD_BYTES, current_cache_dir_quota, current_data_dir_quota,
    current_download_secret_dir, execute_single_download,
};
use super::http::{AsyncSemaphore, AsyncTaskResult, execute_single_fetch, parse_fetch_opts};
use super::process::allow_foreground_process;
use super::{MAX_FETCH_TIMEOUT, MAX_PENDING_ASYNC_TASKS, MAX_TOTAL_SCRIPT_TIMEOUT};

pub(super) struct AsyncBindingsCtx {
    pub async_tx: Sender<AsyncTaskResult>,
    pub pending_async: Rc<RefCell<usize>>,
    pub next_async_id: Rc<Cell<u64>>,
    pub async_cancel: Arc<AtomicBool>,
    pub ext_cancel: Option<Arc<AtomicBool>>,
    pub async_sem: Arc<AsyncSemaphore>,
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
                            tracing::warn!(url = %log_url, error = %e, "async fetch transport error");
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

            if started.elapsed() >= MAX_TOTAL_SCRIPT_TIMEOUT {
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
            let max_bytes = opts_val
                .get("maxBytes")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).clamp(1, MAX_DOWNLOAD_BYTES))
                .unwrap_or(MAX_DOWNLOAD_BYTES);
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
            let spawned = std::thread::Builder::new()
                .name("js-async-download".to_owned())
                .spawn(move || {
                    let mut cancel_flags = vec![ac_w];
                    if let Some(ec) = ec_w {
                        cancel_flags.push(ec);
                    }
                    let Some(_permit) = sem_w.acquire(&cancel_flags) else {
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
                    let val = match execute_single_download(
                        &url,
                        &dest_path,
                        &fetch_opts,
                        overwrite,
                        max_bytes,
                        effective_timeout,
                        &cancel_flags,
                        data_dir_quota.as_ref(),
                        cache_dir_quota.as_ref(),
                        secret_dir.as_deref(),
                    ) {
                        Ok(r) => {
                            tracing::info!(
                                url = %log_url,
                                status = r.status,
                                bytes = r.bytes,
                                cached = r.cached,
                                "async download completed"
                            );
                            serde_json::json!({
                                "status": r.status,
                                "statusText": r.status_text,
                                "ok": r.ok,
                                "path": r.path,
                                "bytes": r.bytes,
                                "contentType": r.content_type,
                                "cached": r.cached
                            })
                        }
                        Err(e) => {
                            tracing::warn!(url = %log_url, error = %e, "async download error");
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
                                "error": e
                            })
                        }
                    };
                    let _ = tx_w.send(AsyncTaskResult::Download(id, val));
                });
            if spawned.is_err() {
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

    Ok(())
}
