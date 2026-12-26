//! HTTP fetch, streaming SSE/chunk handling, UTF-8 draining, and async semaphore.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use super::process::allow_foreground_process;
use super::{
    DEFAULT_FETCH_TIMEOUT_MS, DEFAULT_STREAM_IDLE_TIMEOUT_MS, HTTP_CANCEL_POLL, MAX_FETCH_TIMEOUT,
    MAX_STREAM_IDLE_TIMEOUT, MAX_TOTAL_SCRIPT_TIMEOUT,
};

pub(super) const MAX_STREAM_BODY_BYTES: usize = 4 * 1024 * 1024;

pub(super) const MAX_ASYNC_CONCURRENCY: usize = 8;

pub(super) struct AsyncSemaphore {
    active: std::sync::Mutex<usize>,
    cvar: std::sync::Condvar,
    limit: usize,
}

pub(super) struct AsyncSemaphorePermit<'a>(&'a AsyncSemaphore);

impl Drop for AsyncSemaphorePermit<'_> {
    fn drop(&mut self) {
        if let Ok(mut n) = self.0.active.lock() {
            *n = n.saturating_sub(1);
            self.0.cvar.notify_one();
        }
    }
}

impl AsyncSemaphore {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            active: std::sync::Mutex::new(0),
            cvar: std::sync::Condvar::new(),
            limit: limit.max(1),
        }
    }

    pub(super) fn acquire(
        &self,
        cancel_flags: &[Arc<AtomicBool>],
    ) -> Option<AsyncSemaphorePermit<'_>> {
        let mut active = self.active.lock().ok()?;
        loop {
            if cancel_flags.iter().any(|f| f.load(Ordering::Acquire)) {
                return None;
            }
            if *active < self.limit {
                *active += 1;
                return Some(AsyncSemaphorePermit(self));
            }
            let (guard, _) = self.cvar.wait_timeout(active, HTTP_CANCEL_POLL).ok()?;
            active = guard;
        }
    }
}

pub(super) enum AsyncTaskResult {
    Fetch(u64, serde_json::Value),
    Download(u64, serde_json::Value),
    Sleep(u64),
}

pub(super) struct ParsedFetchOpts {
    pub(super) method: String,
    pub(super) body: Option<String>,
    pub(super) headers: Vec<(String, String)>,
    pub(super) timeout_ms: u64,
    pub(super) idle_timeout_ms: Option<u64>,
}

pub(super) fn parse_fetch_opts(opts_json: &str) -> ParsedFetchOpts {
    let mut method = "GET".to_string();
    let mut body = None;
    let mut headers = Vec::new();
    let mut timeout_ms = DEFAULT_FETCH_TIMEOUT_MS;
    let mut idle_timeout_ms = None;
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(opts_json) {
        if let Some(m) = val.get("method").and_then(|v| v.as_str()) {
            method = m.to_uppercase();
        }
        if let Some(b) = val.get("body").and_then(|v| v.as_str()) {
            body = Some(b.to_string());
        }
        if let Some(t) = val.get("timeout").and_then(|v| v.as_u64()) {
            timeout_ms = t;
        }
        idle_timeout_ms = val
            .get("idleTimeout")
            .or_else(|| val.get("streamTimeout"))
            .and_then(|v| v.as_u64());
        if let Some(h_obj) = val.get("headers").and_then(|v| v.as_object()) {
            for (k, v) in h_obj {
                if let Some(v_str) = v.as_str() {
                    headers.push((k.clone(), v_str.to_string()));
                }
            }
        }
    }
    ParsedFetchOpts {
        method,
        body,
        headers,
        timeout_ms,
        idle_timeout_ms,
    }
}

pub(super) fn build_http_request(
    url: &str,
    opts: &ParsedFetchOpts,
) -> Result<ureq::http::Request<String>, String> {
    let method = match opts.method.as_str() {
        "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" => opts.method.as_str(),
        _ => "GET",
    };
    let mut req = ureq::http::Request::builder().method(method).uri(url);
    for (k, v) in &opts.headers {
        req = req.header(k.as_str(), v.as_str());
    }
    req.body(opts.body.clone().unwrap_or_default())
        .map_err(|e| ureq::Error::from(e).to_string())
}

pub(super) fn run_cancellable_http<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if crate::is_cancelled() {
        return Err("Request cancelled".into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    if let Err(e) = std::thread::Builder::new()
        .name("js-http-worker".to_owned())
        .spawn(move || {
            let _ = tx.send(f());
        })
    {
        return Err(format!("failed to spawn HTTP worker thread: {e}"));
    }
    loop {
        match rx.recv_timeout(HTTP_CANCEL_POLL) {
            Ok(res) => return res,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if crate::is_cancelled() {
                    return Err("Request cancelled".into());
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("HTTP worker terminated unexpectedly".into());
            }
        }
    }
}

pub(super) fn execute_single_fetch(
    url: &str,
    opts: &ParsedFetchOpts,
    effective_timeout: Duration,
) -> Result<(u16, String, bool, String), String> {
    let req = build_http_request(url, opts)?;
    let agent = crate::http::agent(effective_timeout, false);
    let mut resp = agent.run(req).map_err(|e| e.to_string())?;
    let status = resp.status();
    let status_u16 = status.as_u16();
    let status_text = status.canonical_reason().unwrap_or_default().to_string();
    let is_ok = status.is_success();
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    Ok((status_u16, status_text, is_ok, body))
}

pub(super) fn run_http_request_body(
    url: &str,
    opts: ParsedFetchOpts,
    started: Instant,
    deadline_ms: &Arc<AtomicU64>,
) -> Result<(u16, String, bool, String), String> {
    let elapsed = started.elapsed();
    let total_remaining = MAX_TOTAL_SCRIPT_TIMEOUT
        .saturating_sub(elapsed)
        .max(Duration::from_millis(1));
    let effective_timeout = Duration::from_millis(
        opts.timeout_ms
            .clamp(1, MAX_FETCH_TIMEOUT.as_millis() as u64),
    )
    .min(total_remaining);
    let fetch_deadline_ms = (elapsed + effective_timeout + Duration::from_secs(5))
        .min(MAX_TOTAL_SCRIPT_TIMEOUT)
        .as_millis() as u64;
    deadline_ms.fetch_max(fetch_deadline_ms, Ordering::Relaxed);
    let log_url = url.split('?').next().unwrap_or(url);
    if log_url.starts_with("http://127.0.0.1") || log_url.starts_with("http://localhost") {
        allow_foreground_process();
    }
    tracing::info!(url = %log_url, method = %opts.method, timeout_ms = effective_timeout.as_millis(), "executing fetch from JS");

    let url_owned = url.to_owned();
    run_cancellable_http(move || execute_single_fetch(&url_owned, &opts, effective_timeout))
}

pub(super) fn run_http_stream_open(
    url: &str,
    opts: ParsedFetchOpts,
    started: Instant,
    deadline_ms: &Arc<AtomicU64>,
) -> Result<(ureq::http::Response<ureq::Body>, Duration), String> {
    let elapsed = started.elapsed();
    let total_remaining = MAX_TOTAL_SCRIPT_TIMEOUT
        .saturating_sub(elapsed)
        .max(Duration::from_millis(1));
    let response_timeout = Duration::from_millis(
        opts.timeout_ms
            .clamp(1, MAX_FETCH_TIMEOUT.as_millis() as u64),
    )
    .min(total_remaining);
    let idle_timeout = Duration::from_millis(
        opts.idle_timeout_ms
            .unwrap_or(DEFAULT_STREAM_IDLE_TIMEOUT_MS)
            .clamp(1, MAX_STREAM_IDLE_TIMEOUT.as_millis() as u64),
    );
    let fetch_deadline_ms = (elapsed + response_timeout + Duration::from_secs(5))
        .min(MAX_TOTAL_SCRIPT_TIMEOUT)
        .as_millis() as u64;
    deadline_ms.fetch_max(fetch_deadline_ms, Ordering::Relaxed);
    let log_url = url.split('?').next().unwrap_or(url);
    if log_url.starts_with("http://127.0.0.1") || log_url.starts_with("http://localhost") {
        allow_foreground_process();
    }
    tracing::info!(
        url = %log_url,
        method = %opts.method,
        response_timeout_ms = response_timeout.as_millis(),
        idle_timeout_ms = idle_timeout.as_millis(),
        "executing streaming fetch from JS"
    );

    let req = build_http_request(url, &opts)?;
    let resp = run_cancellable_http(move || {
        let agent = crate::http::stream_agent(response_timeout, total_remaining, false);
        agent.run(req).map_err(|e| e.to_string())
    })?;
    Ok((resp, idle_timeout))
}

pub(super) fn drain_valid_utf8(pending: &mut Vec<u8>, flush: bool) -> String {
    let mut out = String::new();
    while !pending.is_empty() {
        match std::str::from_utf8(pending) {
            Ok(valid) => {
                out.push_str(valid);
                pending.clear();
                break;
            }
            Err(err) => {
                let valid_len = err.valid_up_to();
                if valid_len > 0 {
                    out.push_str(std::str::from_utf8(&pending[..valid_len]).unwrap_or_default());
                    pending.drain(..valid_len);
                    continue;
                }
                if let Some(invalid_len) = err.error_len() {
                    out.push('\u{FFFD}');
                    pending.drain(..invalid_len);
                } else if flush {
                    out.push('\u{FFFD}');
                    pending.clear();
                } else {
                    break;
                }
            }
        }
    }
    out
}
