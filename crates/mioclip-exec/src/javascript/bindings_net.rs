//! Sync/streaming `fetch`, concurrent `fetchAll`, and batch `downloadAll` bindings.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use rquickjs::{Ctx, Function, Object, Value};

use crate::ExecError;

use super::download::{
    DEFAULT_DOWNLOAD_CONCURRENCY, DEFAULT_DOWNLOAD_TIMEOUT_MS, MAX_DOWNLOAD_BATCH_TASKS,
    MAX_DOWNLOAD_BYTES, MAX_DOWNLOAD_CONCURRENCY, MAX_DOWNLOAD_TIMEOUT, MAX_DOWNLOAD_WAIT,
    MAX_SEGMENT_THREADS, current_cache_dir_quota, current_data_dir_quota,
    current_download_secret_dir, execute_download_with_candidates,
};
use super::http::{
    MAX_STREAM_BODY_BYTES, ParsedFetchOpts, drain_valid_utf8, parse_fetch_opts,
    run_http_request_body, run_http_stream_open,
};
use super::process::allow_foreground_process;
use super::{HTTP_CANCEL_POLL, MAX_TOTAL_SCRIPT_TIMEOUT, SCRIPT_TIMEOUT};

pub(super) fn register_sync_net_bindings<'js>(
    ctx: &Ctx<'js>,
    globals: &Object<'js>,
    deadline_ms: &Arc<AtomicU64>,
    paused_ms: &Arc<AtomicU64>,
    started: Instant,
    js_log_scope: &str,
) -> Result<(), ExecError> {
    let deadline_ms = Arc::clone(deadline_ms);
    let paused_ms = Arc::clone(paused_ms);
    let js_log_scope = js_log_scope.to_owned();

    // 7. Native fetch: handles HTTP requests (sync & streaming) with clamped timeout & preserves 4xx/5xx status
    let fetch_deadline = Arc::clone(&deadline_ms);
    let fetch_log_scope = js_log_scope.clone();
    let fetch_fn = Function::new(
            ctx.clone(),
            move |url: String, opts_json: String| -> String {
                if started.elapsed() >= MAX_TOTAL_SCRIPT_TIMEOUT {
                    return serde_json::json!({
                        "status": 504,
                        "statusText": "Gateway Timeout",
                        "ok": false,
                        "body": "",
                        "error": "Execution deadline exceeded before request could start"
                    })
                    .to_string();
                }

                let log_url = url.split('?').next().unwrap_or(&url).to_string();
                let result = run_http_request_body(&url, parse_fetch_opts(&opts_json), started, &fetch_deadline);
                let post_fetch_deadline_ms = (started.elapsed() + SCRIPT_TIMEOUT)
                    .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                    .as_millis() as u64;
                fetch_deadline.store(post_fetch_deadline_ms, Ordering::Relaxed);
                match result {
                    Ok((status_u16, status_text, is_ok, body)) => {
                        tracing::info!(url = %log_url, status = status_u16, body_len = body.len(), "fetch response received");
                        serde_json::json!({ "status": status_u16, "statusText": status_text, "ok": is_ok, "body": body }).to_string()
                    }
                    Err(e) => {
                        tracing::warn!(diag_logged = true, url = %log_url, error = %e, "fetch transport error");
                        mioclip_core::diag_log::warn(
                            &fetch_log_scope,
                            &format!("fetch failed ({log_url}): {e}"),
                        );
                        serde_json::json!({
                            "status": 500,
                            "statusText": e,
                            "ok": false,
                            "body": "",
                            "error": e
                        })
                        .to_string()
                    }
                }
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_fetch", fetch_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let stream_deadline = Arc::clone(&deadline_ms);
    let stream_log_scope = js_log_scope.clone();
    let fetch_stream_fn = Function::new(
            ctx.clone(),
            move |url: String, opts_json: String, on_chunk: Function<'_>| -> String {
                use std::io::Read as _;
                if started.elapsed() >= MAX_TOTAL_SCRIPT_TIMEOUT {
                    return serde_json::json!({
                        "status": 504,
                        "statusText": "Gateway Timeout",
                        "ok": false,
                        "body": "",
                        "error": "Execution deadline exceeded before request could start"
                    })
                    .to_string();
                }

                let log_url = url.split('?').next().unwrap_or(&url).to_string();
                let (mut resp, idle_timeout) = match run_http_stream_open(&url, parse_fetch_opts(&opts_json), started, &stream_deadline) {
                    Ok(pair) => pair,
                    Err(e) => {
                        tracing::warn!(diag_logged = true, url = %log_url, error = %e, "fetch stream transport error");
                        mioclip_core::diag_log::warn(
                            &stream_log_scope,
                            &format!("stream fetch failed ({log_url}): {e}"),
                        );
                        return serde_json::json!({
                            "status": 500,
                            "statusText": e,
                            "ok": false,
                            "body": "",
                            "error": e
                        })
                        .to_string();
                    }
                };

                let status = resp.status();
                let status_u16 = status.as_u16();
                let status_text = status.canonical_reason().unwrap_or_default().to_string();
                let is_ok = status.is_success();

                enum StreamChunk {
                    Data(Vec<u8>),
                    Eof,
                    Err(String),
                }
                let (tx, rx) = std::sync::mpsc::sync_channel::<StreamChunk>(16);
                std::thread::spawn(move || {
                    let mut reader = resp.body_mut().as_reader();
                    let mut buf = [0u8; 4096];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) => {
                                let _ = tx.send(StreamChunk::Eof);
                                break;
                            }
                            Ok(n) => {
                                if tx.send(StreamChunk::Data(buf[..n].to_vec())).is_err() {
                                    break;
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                            Err(e) => {
                                let _ = tx.send(StreamChunk::Err(e.to_string()));
                                break;
                            }
                        }
                    }
                });

                let mut pending = Vec::<u8>::new();
                let mut full_body = String::new();
                let mut callback_error: Option<String> = None;
                let mut last_data = Instant::now();

                loop {
                    if crate::is_cancelled() {
                        drop(rx);
                        break;
                    }
                    let elapsed = started.elapsed();
                    if elapsed >= MAX_TOTAL_SCRIPT_TIMEOUT {
                        callback_error = Some("Execution deadline exceeded while streaming response".into());
                        break;
                    }
                    let idle_elapsed = last_data.elapsed();
                    if idle_elapsed >= idle_timeout {
                        callback_error = Some(format!(
                            "Stream idle timeout: no data received for {}ms",
                            idle_timeout.as_millis()
                        ));
                        break;
                    }
                    let chunk_deadline = (elapsed + idle_timeout.max(SCRIPT_TIMEOUT) + Duration::from_secs(2))
                        .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                        .as_millis() as u64;
                    stream_deadline.store(chunk_deadline, Ordering::Relaxed);

                    let wait = HTTP_CANCEL_POLL
                        .min(idle_timeout.saturating_sub(idle_elapsed).max(Duration::from_millis(1)));
                    match rx.recv_timeout(wait) {
                        Ok(StreamChunk::Eof) => {
                            let tail = drain_valid_utf8(&mut pending, true);
                            if !tail.is_empty() {
                                if full_body.len() + tail.len() <= MAX_STREAM_BODY_BYTES {
                                    full_body.push_str(&tail);
                                }
                                if let Err(e) = on_chunk.call::<_, Value<'_>>((tail,)) {
                                    let exc = on_chunk.ctx().catch();
                                    let msg = exc
                                        .as_exception()
                                        .and_then(|ex| ex.message())
                                        .unwrap_or_else(|| e.to_string());
                                    callback_error = Some(msg);
                                }
                            }
                            break;
                        }
                        Ok(StreamChunk::Data(bytes)) => {
                            last_data = Instant::now();
                            pending.extend_from_slice(&bytes);
                            let chunk = drain_valid_utf8(&mut pending, false);
                            if chunk.is_empty() {
                                continue;
                            }
                            if full_body.len() + chunk.len() > MAX_STREAM_BODY_BYTES {
                                callback_error = Some("Streaming response exceeded 4 MiB limit".into());
                                break;
                            }
                            full_body.push_str(&chunk);
                            match on_chunk.call::<_, Value<'_>>((chunk,)) {
                                Ok(ret) => {
                                    if ret.as_bool() == Some(false) {
                                        break;
                                    }
                                }
                                Err(e) => {
                                    let exc = on_chunk.ctx().catch();
                                    let msg = exc
                                        .as_exception()
                                        .and_then(|ex| ex.message())
                                        .unwrap_or_else(|| e.to_string());
                                    callback_error = Some(msg);
                                    break;
                                }
                            }
                        }
                        Ok(StreamChunk::Err(e)) => {
                            callback_error = Some(e);
                            break;
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }

                let post_deadline_ms = (started.elapsed() + SCRIPT_TIMEOUT)
                    .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                    .as_millis() as u64;
                stream_deadline.store(post_deadline_ms, Ordering::Relaxed);
                tracing::info!(url = %log_url, status = status_u16, body_len = full_body.len(), "fetch stream completed");

                if let Some(err) = callback_error {
                    mioclip_core::diag_log::warn(
                        &stream_log_scope,
                        &format!("stream fetch failed ({log_url}): {err}"),
                    );
                    serde_json::json!({
                        "status": status_u16,
                        "statusText": status_text,
                        "ok": false,
                        "body": full_body,
                        "error": err
                    })
                    .to_string()
                } else {
                    serde_json::json!({
                        "status": status_u16,
                        "statusText": status_text,
                        "ok": is_ok,
                        "body": full_body
                    })
                    .to_string()
                }
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_fetch_stream", fetch_stream_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 7a2. Native concurrent fetchAll (max 16 concurrent HTTP requests, respects timeoutMs & deadline)
    let fetch_all_deadline = Arc::clone(&deadline_ms);
    let fetch_all_fn = Function::new(
            ctx.clone(),
            move |reqs_json: String, on_result: Function| -> String {
                #[derive(serde::Deserialize)]
                struct BatchReq {
                    url: String,
                    #[serde(default)]
                    method: Option<String>,
                    #[serde(default)]
                    headers: Option<std::collections::HashMap<String, String>>,
                    #[serde(default)]
                    body: Option<String>,
                    #[serde(default, alias = "timeoutMs")]
                    timeout: Option<u64>,
                }
                let reqs: Vec<BatchReq> = match serde_json::from_str(&reqs_json) {
                    Ok(v) => v,
                    Err(e) => {
                        return serde_json::json!([{ "ok": false, "status": 0, "statusText": "", "body": "", "error": e.to_string() }]).to_string();
                    }
                };
                if reqs.is_empty() {
                    return "[]".into();
                }
                let capped = reqs.into_iter().take(16).collect::<Vec<_>>();
                let total = capped.len();
                let max_timeout_ms = capped
                    .iter()
                    .map(|r| r.timeout.unwrap_or(15_000).clamp(500, 60_000))
                    .max()
                    .unwrap_or(15_000);
                let elapsed = started.elapsed();
                let total_remaining = MAX_TOTAL_SCRIPT_TIMEOUT
                    .saturating_sub(elapsed)
                    .max(Duration::from_millis(1));
                let init_deadline_ms = (elapsed
                    + Duration::from_millis(max_timeout_ms).min(total_remaining)
                    + Duration::from_secs(5))
                .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                .as_millis() as u64;
                fetch_all_deadline.fetch_max(init_deadline_ms, Ordering::Relaxed);
                let has_localhost = capped.iter().any(|r| {
                    let u = r.url.trim();
                    u.starts_with("http://127.0.0.1") || u.starts_with("http://localhost")
                });
                if has_localhost {
                    allow_foreground_process();
                }
                const MAX_FETCH_ALL_BODY_BYTES: u64 = 2 * 1024 * 1024;
                let (tx, rx) = std::sync::mpsc::channel::<(usize, serde_json::Value)>();
                let mut handles = Vec::with_capacity(total);
                for (idx, req) in capped.into_iter().enumerate() {
                    let tx_i = tx.clone();
                    let tx_err = tx.clone();
                    let worker_timeout = Duration::from_millis(
                        req.timeout.unwrap_or(15_000).clamp(500, 60_000),
                    )
                    .min(total_remaining);
                    let spawned = std::thread::Builder::new()
                        .name("js-fetch-all".to_owned())
                        .spawn(move || {
                        let agent = crate::http::agent(worker_timeout, false);
                        let method = req
                            .method
                            .as_deref()
                            .unwrap_or("GET")
                            .to_ascii_uppercase();
                        let headers = req.headers.unwrap_or_default();
                        let body = req.body;
                        let resp_val = match method.as_str() {
                            "POST" | "PUT" | "PATCH" => {
                                let mut b = match method.as_str() {
                                    "PUT" => agent.put(&req.url),
                                    "PATCH" => agent.patch(&req.url),
                                    _ => agent.post(&req.url),
                                };
                                for (k, v) in &headers {
                                    b = b.header(k.as_str(), v.as_str());
                                }
                                match b.send(body.as_deref().unwrap_or("")) {
                                    Ok(mut r) => {
                                        let status = r.status().as_u16();
                                        let ok = (200..300).contains(&status);
                                        match r.body_mut().with_config().limit(MAX_FETCH_ALL_BODY_BYTES).read_to_string() {
                                            Ok(text) => serde_json::json!({ "status": status, "statusText": "", "ok": ok, "body": text }),
                                            Err(e) => serde_json::json!({ "status": status, "statusText": "", "ok": false, "body": "", "error": e.to_string() }),
                                        }
                                    }
                                    Err(e) => {
                                        serde_json::json!({ "status": 0, "statusText": "", "ok": false, "body": "", "error": e.to_string() })
                                    }
                                }
                            }
                            "DELETE" => {
                                let mut b = agent.delete(&req.url);
                                for (k, v) in &headers {
                                    b = b.header(k.as_str(), v.as_str());
                                }
                                match b.call() {
                                    Ok(mut r) => {
                                        let status = r.status().as_u16();
                                        let ok = (200..300).contains(&status);
                                        match r.body_mut().with_config().limit(MAX_FETCH_ALL_BODY_BYTES).read_to_string() {
                                            Ok(text) => serde_json::json!({ "status": status, "statusText": "", "ok": ok, "body": text }),
                                            Err(e) => serde_json::json!({ "status": status, "statusText": "", "ok": false, "body": "", "error": e.to_string() }),
                                        }
                                    }
                                    Err(e) => {
                                        serde_json::json!({ "status": 0, "statusText": "", "ok": false, "body": "", "error": e.to_string() })
                                    }
                                }
                            }
                            _ => {
                                let mut b = agent.get(&req.url);
                                for (k, v) in &headers {
                                    b = b.header(k.as_str(), v.as_str());
                                }
                                match b.call() {
                                    Ok(mut r) => {
                                        let status = r.status().as_u16();
                                        let ok = (200..300).contains(&status);
                                        match r.body_mut().with_config().limit(MAX_FETCH_ALL_BODY_BYTES).read_to_string() {
                                            Ok(text) => serde_json::json!({ "status": status, "statusText": "", "ok": ok, "body": text }),
                                            Err(e) => serde_json::json!({ "status": status, "statusText": "", "ok": false, "body": "", "error": e.to_string() }),
                                        }
                                    }
                                    Err(e) => {
                                        serde_json::json!({ "status": 0, "statusText": "", "ok": false, "body": "", "error": e.to_string() })
                                    }
                                }
                            }
                        };
                        let _ = tx_i.send((idx, resp_val));
                    });
                    match spawned {
                        Ok(h) => handles.push(h),
                        Err(e) => {
                            let _ = tx_err.send((
                                idx,
                                serde_json::json!({ "status": 0, "statusText": "", "ok": false, "body": "", "error": e.to_string() }),
                            ));
                        }
                    }
                }
                drop(tx);
                let mut ordered = vec![serde_json::Value::Null; total];
                let mut received = 0usize;
                while received < total {
                    if crate::is_cancelled() || started.elapsed() >= MAX_TOTAL_SCRIPT_TIMEOUT {
                        break;
                    }
                    match rx.recv_timeout(std::time::Duration::from_millis(50)) {
                        Ok((idx, val)) => {
                            received += 1;
                            let val_str = val.to_string();
                            ordered[idx] = val;
                            if let Err(err) =
                                on_result.call::<_, rquickjs::Value>((idx as i32, val_str))
                            {
                                let _ = on_result.ctx().catch();
                                tracing::warn!(idx, error = %err, "fetchAll on_result callback failed");
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                if !crate::is_cancelled() && started.elapsed() < MAX_TOTAL_SCRIPT_TIMEOUT {
                    for h in handles {
                        let _ = h.join();
                    }
                }
                let post_deadline_ms = (started.elapsed() + SCRIPT_TIMEOUT)
                    .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                    .as_millis() as u64;
                fetch_all_deadline.store(post_deadline_ms, Ordering::Relaxed);
                serde_json::Value::Array(ordered).to_string()
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_fetch_all", fetch_all_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 7a3. Native concurrent multi-file binary download with configurable worker pool (1..=8)
    let dl_all_deadline = Arc::clone(&deadline_ms);
    let dl_all_paused_ms = Arc::clone(&paused_ms);
    let dl_all_log_scope = js_log_scope.clone();
    let download_all_fn = Function::new(
        ctx.clone(),
        move |tasks_json: String, opts_json: String, on_result: Function<'_>| -> String {
            #[derive(serde::Deserialize)]
            struct BatchDownloadTask {
                url: String,
                #[serde(alias = "dest", alias = "destPath")]
                path: String,
                #[serde(default)]
                method: Option<String>,
                #[serde(default)]
                headers: Option<std::collections::HashMap<String, String>>,
                #[serde(default)]
                body: Option<String>,
                #[serde(default)]
                timeout: Option<u64>,
                #[serde(default, rename = "idleTimeout", alias = "streamTimeout")]
                idle_timeout: Option<u64>,
                #[serde(default, rename = "maxBytes")]
                max_bytes: Option<u64>,
                #[serde(default)]
                overwrite: Option<bool>,
                #[serde(default)]
                resume: Option<bool>,
                #[serde(default, rename = "useMirror")]
                use_mirror: Option<bool>,
                #[serde(default)]
                threads: Option<usize>,
            }

            let tasks: Vec<BatchDownloadTask> = match serde_json::from_str(&tasks_json) {
                Ok(v) => v,
                Err(e) => {
                    return serde_json::json!([{
                        "status": 0,
                        "statusText": "",
                        "ok": false,
                        "path": "",
                        "bytes": 0,
                        "contentType": "",
                        "cached": false,
                        "error": e.to_string()
                    }])
                    .to_string();
                }
            };
            if tasks.is_empty() {
                return "[]".into();
            }

            let opts_val: serde_json::Value =
                serde_json::from_str(&opts_json).unwrap_or(serde_json::Value::Null);
            let concurrency = opts_val
                .get("concurrency")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).clamp(1, MAX_DOWNLOAD_CONCURRENCY))
                .unwrap_or(DEFAULT_DOWNLOAD_CONCURRENCY);
            let default_overwrite = opts_val
                .get("overwrite")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let default_resume = opts_val
                .get("resume")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let default_use_mirror = opts_val
                .get("useMirror")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let default_threads = opts_val
                .get("threads")
                .and_then(|v| v.as_u64())
                .map(|n| (n as usize).clamp(1, MAX_SEGMENT_THREADS))
                .unwrap_or(1);
            let default_timeout_ms = opts_val
                .get("timeout")
                .and_then(|v| v.as_u64())
                .unwrap_or(DEFAULT_DOWNLOAD_TIMEOUT_MS);
            let default_idle_timeout_ms = opts_val
                .get("idleTimeout")
                .or_else(|| opts_val.get("streamTimeout"))
                .and_then(|v| v.as_u64());
            let default_max_bytes = opts_val
                .get("maxBytes")
                .and_then(|v| v.as_u64())
                .map(|n| n.clamp(1, MAX_DOWNLOAD_BYTES))
                .unwrap_or(MAX_DOWNLOAD_BYTES);
            let mut default_headers = std::collections::HashMap::<String, String>::new();
            if let Some(h_obj) = opts_val.get("headers").and_then(|v| v.as_object()) {
                for (k, v) in h_obj {
                    if let Some(vs) = v.as_str() {
                        default_headers.insert(k.clone(), vs.to_owned());
                    }
                }
            }

            let capped: Vec<(usize, BatchDownloadTask)> = tasks
                .into_iter()
                .take(MAX_DOWNLOAD_BATCH_TASKS)
                .enumerate()
                .collect();
            let total = capped.len();
            let has_localhost = capped.iter().any(|(_, t)| {
                let u = t.url.trim();
                u.starts_with("http://127.0.0.1") || u.starts_with("http://localhost")
            });
            if has_localhost {
                allow_foreground_process();
            }

            let elapsed = started.elapsed();
            let batch_started = Instant::now();
            let init_deadline_ms = (elapsed
                + Duration::from_millis(
                    default_timeout_ms.clamp(1, MAX_DOWNLOAD_TIMEOUT.as_millis() as u64),
                )
                + Duration::from_secs(5))
            .as_millis() as u64;
            dl_all_deadline.fetch_max(init_deadline_ms, Ordering::Relaxed);

            let queue = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from(
                capped,
            )));
            let batch_cancel = Arc::new(AtomicBool::new(false));
            let ext_cancel = crate::current_cancel_flag();
            let data_dir_quota = current_data_dir_quota();
            let cache_dir_quota = current_cache_dir_quota();
            let secret_dir = current_download_secret_dir(data_dir_quota.as_ref());
            let mirror_bridge = crate::host_bridge::current_host_action_bridge();
            let (tx, rx) = std::sync::mpsc::channel::<(usize, serde_json::Value)>();
            let worker_count = concurrency.min(total);
            let mut handles = Vec::with_capacity(worker_count);

            for _ in 0..worker_count {
                let q_w = Arc::clone(&queue);
                let tx_w = tx.clone();
                let batch_c_w = Arc::clone(&batch_cancel);
                let ext_c_w = ext_cancel.clone();
                let def_headers_w = default_headers.clone();
                let quota_w = data_dir_quota.clone();
                let cache_quota_w = cache_dir_quota.clone();
                let secret_dir_w = secret_dir.clone();
                let mirror_bridge_w = mirror_bridge.clone();
                if let Ok(h) = std::thread::Builder::new()
                    .name("js-download-all".to_owned())
                    .spawn(move || {
                    let mut cancel_flags = vec![batch_c_w];
                    if let Some(ec) = ext_c_w {
                        cancel_flags.push(ec);
                    }
                    loop {
                        if cancel_flags.iter().any(|f| f.load(Ordering::Acquire)) {
                            break;
                        }
                        let next = q_w.lock().ok().and_then(|mut q| q.pop_front());
                        let Some((idx, task)) = next else {
                            break;
                        };
                        let mut merged = def_headers_w.clone();
                        if let Some(th) = task.headers {
                            for (k, v) in th {
                                merged.insert(k, v);
                            }
                        }
                        let fetch_opts = ParsedFetchOpts {
                            method: task.method.as_deref().unwrap_or("GET").to_ascii_uppercase(),
                            body: task.body,
                            body_file: None,
                            multipart: None,
                            headers: merged.into_iter().collect(),
                            timeout_ms: task.timeout.unwrap_or(default_timeout_ms),
                            idle_timeout_ms: task.idle_timeout.or(default_idle_timeout_ms),
                            response_type: String::new(),
                            secret_dir: None,
                        };
                        let eff_timeout = Duration::from_millis(
                            fetch_opts
                                .timeout_ms
                                .clamp(1, MAX_DOWNLOAD_TIMEOUT.as_millis() as u64),
                        );
                        let overwrite = task.overwrite.unwrap_or(default_overwrite);
                        let resume = task.resume.unwrap_or(default_resume);
                        let max_bytes = task
                            .max_bytes
                            .map(|n| n.clamp(1, MAX_DOWNLOAD_BYTES))
                            .unwrap_or(default_max_bytes);
                        let use_mirror = task.use_mirror.unwrap_or(default_use_mirror);
                        let threads = task
                            .threads
                            .map(|n| n.clamp(1, MAX_SEGMENT_THREADS))
                            .unwrap_or(default_threads);
                        let candidate_urls: Vec<String> = if use_mirror {
                            mirror_bridge_w
                                .as_ref()
                                .map(|b| b.resolve_mirror_urls(&task.url))
                                .map(|v| {
                                    v.into_iter()
                                        .filter(|s| !s.trim().is_empty())
                                        .collect::<Vec<_>>()
                                })
                                .filter(|v| !v.is_empty())
                                .unwrap_or_else(|| vec![task.url.clone()])
                        } else {
                            vec![task.url.clone()]
                        };
                        let val = match execute_download_with_candidates(
                            &candidate_urls,
                            &task.url,
                            &task.path,
                            &fetch_opts,
                            overwrite,
                            resume,
                            max_bytes,
                            eff_timeout,
                            &cancel_flags,
                            quota_w.as_ref(),
                            cache_quota_w.as_ref(),
                            secret_dir_w.as_deref(),
                            threads,
                            None,
                        ) {
                            Ok(r) => serde_json::json!({
                                "status": r.status,
                                "statusText": r.status_text,
                                "ok": r.ok,
                                "path": r.path,
                                "bytes": r.bytes,
                                "contentType": r.content_type,
                                "cached": r.cached,
                                "resumed": r.resumed
                            }),
                            Err(e) => serde_json::json!({
                                "status": 0,
                                "statusText": "",
                                "ok": false,
                                "path": "",
                                "bytes": 0,
                                "contentType": "",
                                "cached": false,
                                "resumed": false,
                                "error": e
                            }),
                        };
                        if tx_w.send((idx, val)).is_err() {
                            break;
                        }
                    }
                }) {
                    handles.push(h);
                }
            }
            drop(tx);

            let mut ordered = vec![serde_json::Value::Null; total];
            let mut received = 0usize;
            while received < total {
                if crate::is_cancelled() || batch_started.elapsed() >= MAX_DOWNLOAD_WAIT {
                    batch_cancel.store(true, Ordering::Release);
                    break;
                }
                match rx.recv_timeout(HTTP_CANCEL_POLL) {
                    Ok((idx, val)) => {
                        received += 1;
                        let step_deadline_ms =
                            (started.elapsed() + SCRIPT_TIMEOUT).as_millis() as u64;
                        dl_all_deadline.fetch_max(step_deadline_ms, Ordering::Relaxed);
                        if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
                            mioclip_core::diag_log::warn(
                                &dl_all_log_scope,
                                &format!("downloadAll item {idx} failed: {err}"),
                            );
                        }
                        let val_str = val.to_string();
                        ordered[idx] = val;
                        if let Err(err) =
                            on_result.call::<_, rquickjs::Value>((idx as i32, val_str))
                        {
                            let _ = on_result.ctx().catch();
                            tracing::warn!(idx, error = %err, "downloadAll on_result callback failed");
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            batch_cancel.store(true, Ordering::Release);
            if !crate::is_cancelled() && batch_started.elapsed() < MAX_DOWNLOAD_WAIT {
                for h in handles {
                    let _ = h.join();
                }
            }
            dl_all_paused_ms.fetch_add(
                batch_started.elapsed().as_millis() as u64,
                Ordering::AcqRel,
            );
            let post_deadline_ms = (started.elapsed() + SCRIPT_TIMEOUT).as_millis() as u64;
            dl_all_deadline.store(post_deadline_ms, Ordering::Relaxed);

            for slot in &mut ordered {
                if slot.is_null() {
                    *slot = serde_json::json!({
                        "status": 0,
                        "statusText": "",
                        "ok": false,
                        "path": "",
                        "bytes": 0,
                        "contentType": "",
                        "cached": false,
                        "error": "Request cancelled"
                    });
                }
            }
            serde_json::Value::Array(ordered).to_string()
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_download_all", download_all_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    Ok(())
}
