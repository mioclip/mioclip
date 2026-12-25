//! JavaScript action execution using QuickJS engine (rquickjs).
//!
//! Provides an isolated, lightweight JavaScript runtime for executing
//! MioClip and PopClip extensions without Node.js or WebView2 dependencies.

use std::cell::RefCell;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use mioclip_ext::ScriptSource;
use rquickjs::{Context, Function, Runtime, Value};

use crate::{ExecError, Invocation, send};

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

const WEB_POLYFILLS: &str = r##"
(function() {
    if (!globalThis.TextEncoder) {
        globalThis.TextEncoder = function TextEncoder() {
            this.encoding = "utf-8";
        };
        globalThis.TextEncoder.prototype.encode = function(input) {
            var str = input === undefined || input === null ? "" : String(input);
            var bin = unescape(encodeURIComponent(str));
            var out = new Uint8Array(bin.length);
            for (var i = 0; i < bin.length; i++) {
                out[i] = bin.charCodeAt(i);
            }
            return out;
        };
    }

    if (!globalThis.TextDecoder) {
        globalThis.TextDecoder = function TextDecoder() {
            this.encoding = "utf-8";
        };
        globalThis.TextDecoder.prototype.decode = function(bytes) {
            if (!bytes) return "";
            var view = bytes instanceof Uint8Array
                ? bytes
                : (bytes.buffer
                    ? new Uint8Array(bytes.buffer, bytes.byteOffset || 0, bytes.byteLength)
                    : new Uint8Array(bytes));
            var bin = "";
            for (var i = 0; i < view.length; i++) {
                bin += String.fromCharCode(view[i]);
            }
            return decodeURIComponent(escape(bin));
        };
    }

    function decodeQueryPart(str) {
        return decodeURIComponent(String(str).replace(/\+/g, " "));
    }

    function encodeQueryPart(str) {
        return encodeURIComponent(String(str)).replace(/[!'()~]/g, function(ch) {
            return "%" + ch.charCodeAt(0).toString(16).toUpperCase();
        }).replace(/%20/g, "+");
    }

    if (!globalThis.URLSearchParams) {
        globalThis.URLSearchParams = function URLSearchParams(init) {
            this._pairs = [];
            this._onChange = null;
            if (typeof init === "string") {
                this._parse(init);
            } else if (Array.isArray(init)) {
                for (var i = 0; i < init.length; i++) {
                    if (Array.isArray(init[i]) && init[i].length >= 2) {
                        this._pairs.push([String(init[i][0]), String(init[i][1])]);
                    }
                }
            } else if (init && typeof init === "object") {
                var keys = Object.keys(init);
                for (var j = 0; j < keys.length; j++) {
                    this._pairs.push([String(keys[j]), String(init[keys[j]])]);
                }
            }
        };
        globalThis.URLSearchParams.prototype._parse = function(raw) {
            this._pairs = [];
            var q = String(raw || "");
            if (q.charAt(0) === "?") q = q.slice(1);
            if (!q) return;
            var parts = q.split("&");
            for (var i = 0; i < parts.length; i++) {
                if (!parts[i]) continue;
                var eq = parts[i].indexOf("=");
                if (eq < 0) {
                    this._pairs.push([decodeQueryPart(parts[i]), ""]);
                } else {
                    this._pairs.push([decodeQueryPart(parts[i].slice(0, eq)), decodeQueryPart(parts[i].slice(eq + 1))]);
                }
            }
        };
        globalThis.URLSearchParams.prototype._notify = function() {
            if (typeof this._onChange === "function") this._onChange();
        };
        globalThis.URLSearchParams.prototype.append = function(name, value) {
            this._pairs.push([String(name), String(value)]);
            this._notify();
        };
        globalThis.URLSearchParams.prototype.set = function(name, value) {
            var key = String(name), val = String(value), replaced = false, next = [];
            for (var i = 0; i < this._pairs.length; i++) {
                if (this._pairs[i][0] === key) {
                    if (!replaced) {
                        next.push([key, val]);
                        replaced = true;
                    }
                } else {
                    next.push(this._pairs[i]);
                }
            }
            if (!replaced) next.push([key, val]);
            this._pairs = next;
            this._notify();
        };
        globalThis.URLSearchParams.prototype["delete"] = function(name) {
            var key = String(name);
            this._pairs = this._pairs.filter(function(p) { return p[0] !== key; });
            this._notify();
        };
        globalThis.URLSearchParams.prototype.get = function(name) {
            var key = String(name);
            for (var i = 0; i < this._pairs.length; i++) {
                if (this._pairs[i][0] === key) return this._pairs[i][1];
            }
            return null;
        };
        globalThis.URLSearchParams.prototype.getAll = function(name) {
            var key = String(name), out = [];
            for (var i = 0; i < this._pairs.length; i++) {
                if (this._pairs[i][0] === key) out.push(this._pairs[i][1]);
            }
            return out;
        };
        globalThis.URLSearchParams.prototype.has = function(name) {
            return this.get(name) !== null;
        };
        globalThis.URLSearchParams.prototype.keys = function() {
            return this._pairs.map(function(p) { return p[0]; })[Symbol.iterator]();
        };
        globalThis.URLSearchParams.prototype.values = function() {
            return this._pairs.map(function(p) { return p[1]; })[Symbol.iterator]();
        };
        globalThis.URLSearchParams.prototype.entries = function() {
            return this._pairs.map(function(p) { return [p[0], p[1]]; })[Symbol.iterator]();
        };
        globalThis.URLSearchParams.prototype[Symbol.iterator] = globalThis.URLSearchParams.prototype.entries;
        globalThis.URLSearchParams.prototype.forEach = function(cb, thisArg) {
            for (var i = 0; i < this._pairs.length; i++) {
                cb.call(thisArg, this._pairs[i][1], this._pairs[i][0], this);
            }
        };
        globalThis.URLSearchParams.prototype.toString = function() {
            return this._pairs.map(function(p) {
                return encodeQueryPart(p[0]) + "=" + encodeQueryPart(p[1]);
            }).join("&");
        };
    }

    if (!globalThis.URL) {
        function parseUrlParts(raw, base) {
            var input = String(raw || "").trim();
            if (!/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(input)) {
                if (!base) {
                    throw new TypeError("Invalid URL: " + input);
                }
                var b = new globalThis.URL(String(base));
                if (input.indexOf("//") === 0) {
                    input = b.protocol + input;
                } else if (input.charAt(0) === "/") {
                    input = b.origin + input;
                } else if (input.charAt(0) === "?") {
                    input = b.origin + b.pathname + input;
                } else if (input.charAt(0) === "#") {
                    input = b.origin + b.pathname + b.search + input;
                } else {
                    var dir = b.pathname.replace(/[^/]*$/, "");
                    input = b.origin + dir + input;
                }
            }
            var m = input.match(/^([a-zA-Z][a-zA-Z0-9+.-]*:)(\/\/([^/?#]*))?([^?#]*)(\?[^#]*)?(#.*)?$/);
            if (!m) {
                throw new TypeError("Invalid URL: " + input);
            }
            var protocol = m[1].toLowerCase();
            var hasAuthority = !!m[2];
            var auth = m[3] || "";
            var username = "", password = "", host = "", hostname = "", port = "";
            if (hasAuthority) {
                var at = auth.lastIndexOf("@");
                var hostport = at >= 0 ? auth.slice(at + 1) : auth;
                if (at >= 0) {
                    var userinfo = auth.slice(0, at);
                    var uc = userinfo.indexOf(":");
                    username = uc >= 0 ? userinfo.slice(0, uc) : userinfo;
                    password = uc >= 0 ? userinfo.slice(uc + 1) : "";
                }
                host = hostport;
                var hc = hostport.lastIndexOf(":");
                if (hc >= 0 && hostport.indexOf("]") < hc) {
                    hostname = hostport.slice(0, hc);
                    port = hostport.slice(hc + 1);
                } else {
                    hostname = hostport;
                }
            }
            var pathname = m[4] || (hasAuthority ? "/" : "");
            var search = m[5] || "";
            if (search === "?") search = "";
            var hash = m[6] || "";
            if (hash === "#") hash = "";
            return {
                protocol: protocol,
                hasAuthority: hasAuthority,
                username: username,
                password: password,
                host: host,
                hostname: hostname,
                port: port,
                pathname: pathname,
                search: search,
                hash: hash
            };
        }

        globalThis.URL = function URL(input, base) {
            var self = this;
            var state = parseUrlParts(input, base);
            var params = new globalThis.URLSearchParams(state.search);
            params._onChange = function() {
                var q = params.toString();
                state.search = q ? "?" + q : "";
            };

            function formatHref() {
                var auth = "";
                if (state.hasAuthority) {
                    auth = "//";
                    if (state.username || state.password) {
                        auth += state.username + (state.password ? ":" + state.password : "") + "@";
                    }
                    auth += state.host;
                }
                return state.protocol + auth + state.pathname + state.search + state.hash;
            }

            Object.defineProperties(self, {
                protocol: {
                    get: function() { return state.protocol; },
                    set: function(v) { state.protocol = String(v).replace(/:?$/, ":").toLowerCase(); },
                    enumerable: true
                },
                username: {
                    get: function() { return state.username; },
                    set: function(v) { state.username = String(v); },
                    enumerable: true
                },
                password: {
                    get: function() { return state.password; },
                    set: function(v) { state.password = String(v); },
                    enumerable: true
                },
                hostname: {
                    get: function() { return state.hostname; },
                    set: function(v) {
                        state.hostname = String(v);
                        state.host = state.port ? state.hostname + ":" + state.port : state.hostname;
                    },
                    enumerable: true
                },
                port: {
                    get: function() { return state.port; },
                    set: function(v) {
                        state.port = String(v);
                        state.host = state.port ? state.hostname + ":" + state.port : state.hostname;
                    },
                    enumerable: true
                },
                host: {
                    get: function() { return state.host; },
                    set: function(v) {
                        state.host = String(v);
                        var hc = state.host.lastIndexOf(":");
                        if (hc >= 0 && state.host.indexOf("]") < hc) {
                            state.hostname = state.host.slice(0, hc);
                            state.port = state.host.slice(hc + 1);
                        } else {
                            state.hostname = state.host;
                            state.port = "";
                        }
                    },
                    enumerable: true
                },
                origin: {
                    get: function() {
                        return state.hasAuthority ? state.protocol + "//" + state.host : "null";
                    },
                    enumerable: true
                },
                pathname: {
                    get: function() { return state.pathname; },
                    set: function(v) {
                        var s = String(v);
                        state.pathname = s && s.charAt(0) !== "/" && state.hasAuthority ? "/" + s : s;
                    },
                    enumerable: true
                },
                search: {
                    get: function() { return state.search; },
                    set: function(v) {
                        var s = String(v || "");
                        if (s && s.charAt(0) !== "?") s = "?" + s;
                        if (s === "?") s = "";
                        state.search = s;
                        params._parse(s);
                    },
                    enumerable: true
                },
                hash: {
                    get: function() { return state.hash; },
                    set: function(v) {
                        var s = String(v || "");
                        if (s && s.charAt(0) !== "#") s = "#" + s;
                        if (s === "#") s = "";
                        state.hash = s;
                    },
                    enumerable: true
                },
                searchParams: {
                    get: function() { return params; },
                    enumerable: true
                },
                href: {
                    get: formatHref,
                    set: function(v) {
                        state = parseUrlParts(v);
                        params._parse(state.search);
                    },
                    enumerable: true
                }
            });
            self.toString = formatHref;
            self.toJSON = formatHref;
        };
    }
})();
"##;

pub(super) struct JsOutcome {
    pub text: Option<String>,
    pub explicit_show: bool,
    pub show_large: bool,
    pub show_preview: bool,
    pub show_window: crate::BubbleWindowOpts,
    pub show_image: Option<crate::ImagePayload>,
    pub show_card: Option<crate::card::ResultCardDoc>,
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
pub fn run_card_event(
    source: &ScriptSource,
    base: Option<&Path>,
    identifier: Option<&str>,
    event: &crate::card::CardEventPayload,
    inv: &Invocation<'_>,
) -> Result<crate::Effect, ExecError> {
    let raw_script = match source {
        ScriptSource::Inline(code) => code.clone(),
        ScriptSource::File(file_name) => {
            let Some(base_dir) = base else {
                return Err(ExecError::MissingBase);
            };
            let file_path = Path::new(file_name);
            if file_path.is_absolute()
                || file_path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(ExecError::InvalidScriptPath(file_name.clone()));
            }
            let path = base_dir.join(file_name);
            if !path.is_file() {
                return Err(ExecError::MissingScript {
                    name: file_name.clone(),
                });
            }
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
    if let Some(doc) = outcome.show_card {
        return Ok(crate::Effect::ShowCard(Box::new(doc)));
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

fn current_platform() -> &'static str {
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

pub(crate) fn build_input_json(inv: &Invocation<'_>) -> serde_json::Value {
    let urls: Vec<String> = mioclip_ext::detect::find_urls(inv.full_text)
        .into_iter()
        .map(mioclip_ext::detect::normalize_validated_url)
        .collect();
    let emails: Vec<&str> = mioclip_ext::detect::find_emails(inv.full_text);
    let mut paths: Vec<String> = Vec::new();
    let whole_exp = mioclip_ext::detect::expand_path(clean_path_candidate(inv.full_text));
    if !whole_exp.trim().is_empty() && mioclip_ext::detect::path_exists(&whole_exp) {
        paths.push(whole_exp);
    } else if inv.full_text.contains('\n') {
        for line in inv.full_text.lines().take(20) {
            let exp = mioclip_ext::detect::expand_path(clean_path_candidate(line));
            if !exp.trim().is_empty() && mioclip_ext::detect::path_exists(&exp) {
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
    serde_json::json!({
        "appName": inv.app_name,
        "appIdentifier": inv.process,
        "process": inv.process,
        "platform": current_platform(),
        "language": mioclip_ext::user_language(),
        "appVersion": env!("CARGO_PKG_VERSION"),
        "extensionDir": base.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        "dataDir": "",
        "cacheDir": "",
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

const MAX_STREAM_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_DOWNLOAD_BYTES: usize = 20 * 1024 * 1024;
const MAX_DOWNLOAD_BATCH_TASKS: usize = 32;
const DEFAULT_DOWNLOAD_CONCURRENCY: usize = 4;
const MAX_DOWNLOAD_CONCURRENCY: usize = 8;
const MAX_ASYNC_CONCURRENCY: usize = 8;
static NEXT_DOWNLOAD_TMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

struct AsyncSemaphore {
    active: std::sync::Mutex<usize>,
    cvar: std::sync::Condvar,
    limit: usize,
}

struct AsyncSemaphorePermit<'a>(&'a AsyncSemaphore);

impl Drop for AsyncSemaphorePermit<'_> {
    fn drop(&mut self) {
        if let Ok(mut n) = self.0.active.lock() {
            *n = n.saturating_sub(1);
            self.0.cvar.notify_one();
        }
    }
}

impl AsyncSemaphore {
    fn new(limit: usize) -> Self {
        Self {
            active: std::sync::Mutex::new(0),
            cvar: std::sync::Condvar::new(),
            limit: limit.max(1),
        }
    }

    fn acquire(&self, cancel_flags: &[Arc<AtomicBool>]) -> Option<AsyncSemaphorePermit<'_>> {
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

enum AsyncTaskResult {
    Fetch(u64, serde_json::Value),
    Download(u64, serde_json::Value),
    Sleep(u64),
}

struct DownloadResult {
    status: u16,
    status_text: String,
    ok: bool,
    path: String,
    bytes: u64,
    content_type: String,
    cached: bool,
}

struct ParsedFetchOpts {
    method: String,
    body: Option<String>,
    headers: Vec<(String, String)>,
    timeout_ms: u64,
    idle_timeout_ms: Option<u64>,
}

fn parse_fetch_opts(opts_json: &str) -> ParsedFetchOpts {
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

fn build_http_request(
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

fn run_cancellable_http<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if crate::is_cancelled() {
        return Err("Request cancelled".into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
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

fn execute_single_fetch(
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

fn run_http_request_body(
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

fn run_http_stream_open(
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

#[cfg(test)]
thread_local! {
    static TEST_DATA_DIR_QUOTA_OVERRIDE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn current_data_dir_quota() -> Option<(std::path::PathBuf, u64)> {
    let (root, ext_id) = crate::current_data_dir_target()?;
    let dir = crate::storage::extension_data_dir(&root, &ext_id);
    #[cfg(test)]
    let limit = TEST_DATA_DIR_QUOTA_OVERRIDE
        .with(|c| c.get())
        .unwrap_or(crate::storage::MAX_DATA_DIR_BYTES);
    #[cfg(not(test))]
    let limit = crate::storage::MAX_DATA_DIR_BYTES;
    Some((dir, limit))
}

fn current_cache_dir_quota() -> Option<(std::path::PathBuf, u64)> {
    let (root, ext_id) = crate::current_cache_dir_target()?;
    let dir = crate::storage::extension_cache_dir(&root, &ext_id);
    #[cfg(test)]
    let limit = TEST_DATA_DIR_QUOTA_OVERRIDE
        .with(|c| c.get())
        .unwrap_or(crate::storage::MAX_DATA_DIR_BYTES);
    #[cfg(not(test))]
    let limit = crate::storage::MAX_DATA_DIR_BYTES;
    Some((dir, limit))
}

fn current_download_secret_dir(
    data_dir_quota: Option<&(std::path::PathBuf, u64)>,
) -> Option<std::path::PathBuf> {
    if let Some((secret_dir, _)) = crate::current_secret_storage_target() {
        return Some(secret_dir);
    }
    data_dir_quota.and_then(|(dd, _)| dd.parent()?.parent().map(|p| p.join("secret_storage")))
}

#[allow(clippy::too_many_arguments)]
fn execute_single_download(
    url: &str,
    dest_raw: &str,
    fetch_opts: &ParsedFetchOpts,
    overwrite: bool,
    max_bytes: usize,
    effective_timeout: Duration,
    cancel_flags: &[Arc<AtomicBool>],
    data_dir_quota: Option<&(std::path::PathBuf, u64)>,
    cache_dir_quota: Option<&(std::path::PathBuf, u64)>,
    secret_dir: Option<&std::path::Path>,
) -> Result<DownloadResult, String> {
    use std::io::{Read as _, Write as _};

    let trimmed_url = url.trim();
    let low_url = trimmed_url.to_ascii_lowercase();
    if !low_url.starts_with("http://") && !low_url.starts_with("https://") {
        return Err("download url must start with http:// or https://".into());
    }
    let dest_path = crate::fs_ops::resolve_path(dest_raw)?;
    crate::fs_ops::guard_not_protected_secret_path_with(&dest_path, secret_dir)?;
    if dest_path.is_dir() {
        return Err("download destination path is a directory".into());
    }
    let dest_str = dest_path.to_string_lossy().into_owned();

    if !overwrite
        && let Ok(meta) = std::fs::metadata(&dest_path)
        && meta.is_file()
        && meta.len() > 0
    {
        return Ok(DownloadResult {
            status: 0,
            status_text: "Cached".into(),
            ok: true,
            path: dest_str,
            bytes: meta.len(),
            content_type: String::new(),
            cached: true,
        });
    }

    let quota_target = data_dir_quota
        .filter(|(dir, _)| crate::storage::path_is_inside_dir(&dest_path, dir))
        .or_else(|| {
            cache_dir_quota.filter(|(dir, _)| crate::storage::path_is_inside_dir(&dest_path, dir))
        });
    let quota_cap = if let Some((target_dir, max_total_bytes)) = quota_target {
        let existing_dir_bytes = crate::storage::dir_size_bytes(target_dir);
        let existing_file_bytes = std::fs::metadata(&dest_path)
            .ok()
            .filter(|m| m.is_file())
            .map_or(0, |m| m.len());
        let base_used = existing_dir_bytes.saturating_sub(existing_file_bytes);
        if base_used >= *max_total_bytes {
            return Err(format!(
                "extension dataDir quota exceeded ({max_total_bytes} bytes limit)"
            ));
        }
        Some((max_total_bytes.saturating_sub(base_used), *max_total_bytes))
    } else {
        None
    };

    if cancel_flags.iter().any(|f| f.load(Ordering::Acquire)) {
        return Err("Request cancelled".into());
    }

    let req = build_http_request(trimmed_url, fetch_opts)?;
    let agent = crate::http::agent(effective_timeout, false);
    let mut resp = agent.run(req).map_err(|e| e.to_string())?;
    let status = resp.status();
    let status_u16 = status.as_u16();
    let status_text = status.canonical_reason().unwrap_or_default().to_string();
    let is_ok = status.is_success();
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    if !is_ok {
        return Ok(DownloadResult {
            status: status_u16,
            status_text,
            ok: false,
            path: dest_str,
            bytes: 0,
            content_type,
            cached: false,
        });
    }

    crate::fs_ops::ensure_parent_dir(&dest_path)?;
    let file_name = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "invalid download destination file name".to_owned())?;
    let seq = NEXT_DOWNLOAD_TMP_ID.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".{file_name}.mioclip-dl-{}-{seq}", std::process::id());
    let tmp_path = dest_path.with_file_name(tmp_name);

    let write_res: Result<u64, String> = (|| {
        let mut tmp_file = std::fs::File::create(&tmp_path)
            .map_err(|e| format!("failed to create temp download file: {e}"))?;
        let mut reader = resp.body_mut().as_reader();
        let mut buf = [0u8; 16 * 1024];
        let mut written = 0usize;
        loop {
            if cancel_flags.iter().any(|f| f.load(Ordering::Acquire)) {
                return Err("Request cancelled".into());
            }
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    written = written.saturating_add(n);
                    if written > max_bytes {
                        return Err(format!("download exceeds {max_bytes} bytes limit"));
                    }
                    if let Some((rem, total_limit)) = quota_cap
                        && (written as u64) > rem
                    {
                        return Err(format!(
                            "extension dataDir quota exceeded ({total_limit} bytes limit)"
                        ));
                    }
                    tmp_file
                        .write_all(&buf[..n])
                        .map_err(|e| format!("failed to write download file: {e}"))?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("download read failed: {e}")),
            }
        }
        tmp_file
            .flush()
            .map_err(|e| format!("failed to flush download file: {e}"))?;
        drop(tmp_file);
        Ok(written as u64)
    })();

    let bytes = match write_res {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }
    };

    if cancel_flags.iter().any(|f| f.load(Ordering::Acquire)) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err("Request cancelled".into());
    }

    if let Err(e) = std::fs::rename(&tmp_path, &dest_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed to move downloaded file into place: {e}"));
    }

    Ok(DownloadResult {
        status: status_u16,
        status_text,
        ok: true,
        path: dest_str,
        bytes,
        content_type,
        cached: false,
    })
}

fn drain_valid_utf8(pending: &mut Vec<u8>, flush: bool) -> String {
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
            let Some(base_dir) = base else {
                return Err(ExecError::MissingBase);
            };

            // Prevent directory traversal and absolute path escaping
            let file_path = Path::new(file_name);
            if file_path.is_absolute()
                || file_path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(ExecError::InvalidScriptPath(file_name.clone()));
            }

            let path = base_dir.join(file_name);
            if !path.is_file() {
                return Err(ExecError::MissingScript {
                    name: file_name.clone(),
                });
            }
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
    let interrupt_deadline = Arc::clone(&deadline_ms);
    runtime.set_interrupt_handler(Some(Box::new(move || {
        crate::is_cancelled()
            || started.elapsed().as_millis() as u64 > interrupt_deadline.load(Ordering::Relaxed)
    })));

    let context = Context::full(&runtime).map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let js_log_scope = make_js_log_scope(identifier);

    // Track text passed to showText / showSuccess if script doesn't explicitly return
    let last_shown_text: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let explicit_show: Rc<RefCell<bool>> = Rc::new(RefCell::new(false));
    let show_large: Rc<RefCell<bool>> = Rc::new(RefCell::new(false));
    let show_preview: Rc<RefCell<bool>> = Rc::new(RefCell::new(false));
    let show_window: Rc<RefCell<crate::BubbleWindowOpts>> =
        Rc::new(RefCell::new(crate::BubbleWindowOpts::default()));
    let show_image: Rc<RefCell<Option<crate::ImagePayload>>> = Rc::new(RefCell::new(None));
    let offline_ui_model: Rc<RefCell<Option<crate::ui::UiModel>>> = Rc::new(RefCell::new(None));
    let live_ui_emitted: Rc<RefCell<bool>> = Rc::new(RefCell::new(false));
    let show_settings: Rc<RefCell<bool>> = Rc::new(RefCell::new(false));
    let explicit_failure: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    context.with(|ctx| -> Result<JsOutcome, ExecError> {
        let globals = ctx.globals();

        // 1. Native open URL
        let open_url_fn = Function::new(ctx.clone(), |url: String| -> bool {
            crate::open::url(&url).is_ok()
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_open_url", open_url_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 1b. Native open local path (optional reveal in default file manager, non-blocking)
        let open_path_fn = Function::new(ctx.clone(), |path: String, reveal: bool| -> bool {
            if reveal {
                crate::open::reveal_in_default_manager(&path)
            } else {
                crate::open::path_in_default_app(&path)
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_open_path", open_path_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 2. Native key press
        let press_key_fn = Function::new(ctx.clone(), |combo_str: String| -> bool {
            match mioclip_ext::keycombo::parse_step(&combo_str) {
                Ok((step, _warnings)) => {
                    let unresolved = send::play(&[step]);
                    unresolved == 0
                }
                Err(_) => false,
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_press_key", press_key_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // Per-invocation lightweight async task loop state (no Tokio dependency, max 8 concurrent).
        let (async_tx, async_rx) = std::sync::mpsc::channel::<AsyncTaskResult>();
        let pending_async = Rc::new(RefCell::new(0usize));
        let next_async_id = Rc::new(std::cell::Cell::new(1u64));
        let async_cancel = Arc::new(AtomicBool::new(false));
        let async_sem = Arc::new(AsyncSemaphore::new(MAX_ASYNC_CONCURRENCY));
        let ext_cancel = crate::current_cancel_flag();

        // 3. Native sleep (sync for PopClip mioclip.sleep/wait; async Promise for globalThis.sleep)
        let sleep_deadline = Arc::clone(&deadline_ms);
        let sleep_fn = Function::new(ctx.clone(), move |ms: u64| {
            let now = Instant::now();
            let elapsed_ms = now.saturating_duration_since(started).as_millis() as u64;
            let limit_ms = sleep_deadline.load(Ordering::Relaxed);
            if elapsed_ms < limit_ms {
                let target_end = now
                    + Duration::from_millis(ms).min(Duration::from_millis(limit_ms - elapsed_ms));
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
            std::thread::spawn(move || {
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
                std::thread::spawn(move || {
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
                if log_url.starts_with("http://127.0.0.1")
                    || log_url.starts_with("http://localhost")
                {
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
                std::thread::spawn(move || {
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
                id as f64
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_download_async", download_async_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 4. Native clipboard write & read
        let clip_write_fn = Function::new(ctx.clone(), |text: String| -> bool {
            mioclip_core::capture::clipboard::write_text(&text)
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_clip_write", clip_write_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let clip_read_fn = Function::new(ctx.clone(), || -> String {
            mioclip_core::capture::clipboard::read_text().unwrap_or_default()
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_clip_read", clip_read_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 5. Native paste honoring rule-configured paste shortcut
        let paste_shortcut = inv.paste_shortcut;
        let paste_fn = Function::new(ctx.clone(), move |text: String| -> bool {
            if !text.is_empty() {
                mioclip_core::capture::clipboard::write_text(&text);
            }
            let chord = crate::steps::paste_chord(paste_shortcut);
            let unresolved = send::play(&[chord]);
            unresolved == 0
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_paste", paste_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 6. Native run: executes command with concurrent pipe reading to prevent buffer deadlock
        let run_deadline = Arc::clone(&deadline_ms);
        let run_fn = Function::new(
            ctx.clone(),
            move |cmd: String, args_json: String, opts_json: String| -> String {
                if started.elapsed().as_millis() as u64 >= run_deadline.load(Ordering::Relaxed) {
                    return serde_json::json!({
                        "stdout": "",
                        "stderr": "Execution deadline exceeded before process could start",
                        "code": -1
                    })
                    .to_string();
                }

                #[cfg(windows)]
                let show_window = parse_show_window(&opts_json);
                let stdin_text = parse_stdin(&opts_json);
                let mut command = Command::new(&cmd);
                if let Some(cwd) = parse_cwd(&opts_json) {
                    command.current_dir(cwd);
                }
                command.stdin(if stdin_text.is_some() {
                    std::process::Stdio::piped()
                } else {
                    std::process::Stdio::null()
                });
                command.stdout(std::process::Stdio::piped());
                command.stderr(std::process::Stdio::piped());

                #[cfg(windows)]
                if !show_window {
                    use std::os::windows::process::CommandExt;
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    command.creation_flags(CREATE_NO_WINDOW);
                }
                #[cfg(not(windows))]
                crate::shell::apply_unix_path(&mut command);

                if let Ok(args_list) = serde_json::from_str::<Vec<String>>(&args_json) {
                    tracing::info!(cmd = %cmd, args_count = args_list.len(), "executing subprocess from JS");
                    tracing::trace!(cmd = %cmd, args = ?args_list, "subprocess arguments");
                    command.args(args_list);
                } else {
                    tracing::info!(cmd = %cmd, "executing subprocess from JS");
                }

                let mut child = match command.spawn() {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::warn!(cmd = %cmd, error = %e, "failed to spawn subprocess from JS");
                        return serde_json::json!({
                            "stdout": "",
                            "stderr": e.to_string(),
                            "code": -1
                        })
                        .to_string();
                    }
                };

                let stdin_handle = stdin_text.and_then(|text| {
                    child.stdin.take().map(|mut stdin| {
                        std::thread::spawn(move || {
                            use std::io::Write;
                            let _ = stdin.write_all(text.as_bytes());
                        })
                    })
                });

                // Asynchronously drain stdout and stderr to avoid filling the OS pipe buffer
                let stdout_handle = child.stdout.take().map(|mut out| {
                    std::thread::spawn(move || {
                        use std::io::Read;
                        let mut b = Vec::new();
                        let _ = out.read_to_end(&mut b);
                        b
                    })
                });

                let stderr_handle = child.stderr.take().map(|mut err| {
                    std::thread::spawn(move || {
                        use std::io::Read;
                        let mut b = Vec::new();
                        let _ = err.read_to_end(&mut b);
                        b
                    })
                });

                // Poll child process completion with 10ms ticks until deadline
                let status_res = loop {
                    match child.try_wait() {
                        Ok(Some(status)) => break Ok(status),
                        Ok(None) => {
                            if started.elapsed().as_millis() as u64
                                >= run_deadline.load(Ordering::Relaxed)
                            {
                                let _ = child.kill();
                                let _ = child.wait();
                                break Err("Command execution timed out after exceeding 10s script limit".to_string());
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(e) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break Err(e.to_string());
                        }
                    }
                };

                let stdout_bytes = stdout_handle.and_then(|h| h.join().ok()).unwrap_or_default();
                let stderr_bytes = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();
                if let Some(h) = stdin_handle {
                    let _ = h.join();
                }

                match status_res {
                    Ok(status) => {
                        let code = status.code().unwrap_or(-1);
                        tracing::info!(cmd = %cmd, code = code, "subprocess finished");
                        serde_json::json!({
                            "stdout": String::from_utf8_lossy(&stdout_bytes).to_string(),
                            "stderr": String::from_utf8_lossy(&stderr_bytes).to_string(),
                            "code": code
                        })
                        .to_string()
                    }
                    Err(err_msg) => {
                        tracing::warn!(cmd = %cmd, error = %err_msg, "subprocess error");
                        serde_json::json!({
                            "stdout": "",
                            "stderr": err_msg,
                            "code": -1
                        })
                        .to_string()
                    }
                }
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_run", run_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 6b. Native spawn: launches detached GUI/CLI processes without blocking or stealing focus
        let spawn_fn = Function::new(
            ctx.clone(),
            move |cmd: String, args_json: String, opts_json: String| -> String {
                #[cfg(windows)]
                let show_window = parse_show_window(&opts_json);
                let stdin_text = parse_stdin(&opts_json);
                let args_list: Vec<String> =
                    serde_json::from_str::<Vec<String>>(&args_json).unwrap_or_default();
                #[cfg(target_os = "macos")]
                let (program, resolved_args) = {
                    let is_app_dir = Path::new(cmd.trim_end_matches('/')).is_dir();
                    resolve_macos_spawn_command(&cmd, &args_list, is_app_dir)
                };
                #[cfg(not(target_os = "macos"))]
                let (program, resolved_args) = (cmd.clone(), args_list);
                let mut command = Command::new(&program);
                if let Some(cwd) = parse_cwd(&opts_json) {
                    command.current_dir(cwd);
                }
                command.stdin(if stdin_text.is_some() {
                    std::process::Stdio::piped()
                } else {
                    std::process::Stdio::null()
                });
                command.stdout(std::process::Stdio::null());
                command.stderr(std::process::Stdio::null());

                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
                    command.creation_flags(if show_window {
                        CREATE_NEW_CONSOLE
                    } else {
                        CREATE_NO_WINDOW
                    });
                }
                #[cfg(not(windows))]
                crate::shell::apply_unix_path(&mut command);

            if !resolved_args.is_empty() {
                tracing::info!(cmd = %program, args_count = resolved_args.len(), "spawning detached process from JS");
                tracing::trace!(cmd = %program, args = ?resolved_args, "spawn arguments");
                command.args(&resolved_args);
            } else {
                tracing::info!(cmd = %program, "spawning detached process from JS");
            }

            allow_foreground_process();
            match command.spawn() {
                Ok(mut child) => {
                    let pid = child.id();
                    #[cfg(windows)]
                    {
                        if let (Some(text), Some(mut stdin)) = (stdin_text, child.stdin.take()) {
                            std::thread::spawn(move || {
                                use std::io::Write;
                                let _ = stdin.write_all(text.as_bytes());
                            });
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        let stdin_opt = child.stdin.take();
                        let _ = std::thread::Builder::new()
                            .name("reap-js-spawn".to_string())
                            .spawn(move || {
                                if let (Some(text), Some(mut stdin)) = (stdin_text, stdin_opt) {
                                    use std::io::Write;
                                    let _ = stdin.write_all(text.as_bytes());
                                }
                                let _ = child.wait();
                            });
                    }
                    serde_json::json!({
                        "ok": true,
                        "pid": pid,
                        "error": ""
                    })
                    .to_string()
                }
                Err(e) => {
                    tracing::warn!(cmd = %program, error = %e, "failed to spawn detached process from JS");
                    serde_json::json!({
                        "ok": false,
                        "pid": 0,
                        "error": e.to_string()
                    })
                    .to_string()
                }
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_spawn", spawn_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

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
                        tracing::warn!(url = %log_url, error = %e, "fetch transport error");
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
                        tracing::warn!(url = %log_url, error = %e, "fetch stream transport error");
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
                                    callback_error = Some(e.to_string());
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
                                    callback_error = Some(e.to_string());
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
                let (tx, rx) = std::sync::mpsc::channel::<(usize, serde_json::Value)>();
                let mut handles = Vec::with_capacity(total);
                for (idx, req) in capped.into_iter().enumerate() {
                    let tx_i = tx.clone();
                    handles.push(std::thread::spawn(move || {
                        let timeout_ms = req.timeout.unwrap_or(15_000).clamp(500, 60_000);
                        let agent = crate::http::agent(
                            std::time::Duration::from_millis(timeout_ms),
                            false,
                        );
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
                                        match r.body_mut().read_to_string() {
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
                                        match r.body_mut().read_to_string() {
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
                                        match r.body_mut().read_to_string() {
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
                    }));
                }
                drop(tx);
                let mut ordered = vec![serde_json::Value::Null; total];
                let mut received = 0usize;
                while received < total {
                    if crate::is_cancelled() {
                        break;
                    }
                    match rx.recv_timeout(std::time::Duration::from_millis(50)) {
                        Ok((idx, val)) => {
                            received += 1;
                            let val_str = val.to_string();
                            ordered[idx] = val;
                            let _ = on_result.call::<_, rquickjs::Value>((idx as i32, val_str));
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                if !crate::is_cancelled() {
                    for h in handles {
                        let _ = h.join();
                    }
                }
                serde_json::Value::Array(ordered).to_string()
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_fetch_all", fetch_all_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 7a3. Native concurrent multi-file binary download with configurable worker pool (1..=8)
        let dl_all_deadline = Arc::clone(&deadline_ms);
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
                    #[serde(default, rename = "maxBytes")]
                    max_bytes: Option<u64>,
                    #[serde(default)]
                    overwrite: Option<bool>,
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
                let default_timeout_ms = opts_val
                    .get("timeout")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(DEFAULT_FETCH_TIMEOUT_MS);
                let default_max_bytes = opts_val
                    .get("maxBytes")
                    .and_then(|v| v.as_u64())
                    .map(|n| (n as usize).clamp(1, MAX_DOWNLOAD_BYTES))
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
                let total_remaining = MAX_TOTAL_SCRIPT_TIMEOUT
                    .saturating_sub(elapsed)
                    .max(Duration::from_millis(1));
                let init_deadline_ms = (elapsed
                    + Duration::from_millis(
                        default_timeout_ms.clamp(1, MAX_FETCH_TIMEOUT.as_millis() as u64),
                    )
                    .min(total_remaining)
                    + Duration::from_secs(5))
                .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                .as_millis() as u64;
                dl_all_deadline.fetch_max(init_deadline_ms, Ordering::Relaxed);

                let queue = Arc::new(std::sync::Mutex::new(
                    std::collections::VecDeque::from(capped),
                ));
                let batch_cancel = Arc::new(AtomicBool::new(false));
                let ext_cancel = crate::current_cancel_flag();
                let data_dir_quota = current_data_dir_quota();
                let cache_dir_quota = current_cache_dir_quota();
                let secret_dir = current_download_secret_dir(data_dir_quota.as_ref());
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
                    handles.push(std::thread::spawn(move || {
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
                                method: task
                                    .method
                                    .as_deref()
                                    .unwrap_or("GET")
                                    .to_ascii_uppercase(),
                                body: task.body,
                                headers: merged.into_iter().collect(),
                                timeout_ms: task.timeout.unwrap_or(default_timeout_ms),
                                idle_timeout_ms: None,
                            };
                            let eff_timeout = Duration::from_millis(
                                fetch_opts
                                    .timeout_ms
                                    .clamp(1, MAX_FETCH_TIMEOUT.as_millis() as u64),
                            )
                            .min(total_remaining);
                            let overwrite = task.overwrite.unwrap_or(default_overwrite);
                            let max_bytes = task
                                .max_bytes
                                .map(|n| (n as usize).clamp(1, MAX_DOWNLOAD_BYTES))
                                .unwrap_or(default_max_bytes);
                            let val = match execute_single_download(
                                &task.url,
                                &task.path,
                                &fetch_opts,
                                overwrite,
                                max_bytes,
                                eff_timeout,
                                &cancel_flags,
                                quota_w.as_ref(),
                                cache_quota_w.as_ref(),
                                secret_dir_w.as_deref(),
                            ) {
                                Ok(r) => serde_json::json!({
                                    "status": r.status,
                                    "statusText": r.status_text,
                                    "ok": r.ok,
                                    "path": r.path,
                                    "bytes": r.bytes,
                                    "contentType": r.content_type,
                                    "cached": r.cached
                                }),
                                Err(e) => serde_json::json!({
                                    "status": 0,
                                    "statusText": "",
                                    "ok": false,
                                    "path": "",
                                    "bytes": 0,
                                    "contentType": "",
                                    "cached": false,
                                    "error": e
                                }),
                            };
                            if tx_w.send((idx, val)).is_err() {
                                break;
                            }
                        }
                    }));
                }
                drop(tx);

                let mut ordered = vec![serde_json::Value::Null; total];
                let mut received = 0usize;
                while received < total {
                    if crate::is_cancelled() || started.elapsed() >= MAX_TOTAL_SCRIPT_TIMEOUT {
                        batch_cancel.store(true, Ordering::Release);
                        break;
                    }
                    match rx.recv_timeout(HTTP_CANCEL_POLL) {
                        Ok((idx, val)) => {
                            received += 1;
                            let step_deadline_ms = (started.elapsed() + SCRIPT_TIMEOUT)
                                .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                                .as_millis() as u64;
                            dl_all_deadline.fetch_max(step_deadline_ms, Ordering::Relaxed);
                            if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
                                mioclip_core::diag_log::warn(
                                    &dl_all_log_scope,
                                    &format!("downloadAll item {idx} failed: {err}"),
                                );
                            }
                            let val_str = val.to_string();
                            ordered[idx] = val;
                            let _ = on_result.call::<_, rquickjs::Value>((idx as i32, val_str));
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                batch_cancel.store(true, Ordering::Release);
                for h in handles {
                    let _ = h.join();
                }
                let post_deadline_ms = (started.elapsed() + SCRIPT_TIMEOUT)
                    .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                    .as_millis() as u64;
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

        // 7b. Native fs (minimal cross-platform UTF-8 text I/O)
        let fs_exists_fn = Function::new(ctx.clone(), |path: String| -> String {
            match crate::fs_ops::exists(&path) {
                Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        let fs_read_fn = Function::new(ctx.clone(), |path: String| -> String {
            match crate::fs_ops::read_text(&path) {
                Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        let fs_write_fn = Function::new(ctx.clone(), |path: String, content: String| -> String {
            match crate::fs_ops::write_text(&path, &content) {
                Ok(()) => serde_json::json!({ "ok": true }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        let fs_append_fn =
            Function::new(ctx.clone(), |path: String, content: String| -> String {
                match crate::fs_ops::append_text(&path, &content) {
                    Ok(()) => serde_json::json!({ "ok": true }).to_string(),
                    Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
                }
            })
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_fs_exists", fs_exists_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_fs_read_text", fs_read_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_fs_write_text", fs_write_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_fs_append_text", fs_append_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 7c. Native storage (per-extension local KV cache with TTL + syncable JSON store + OS-encrypted secret store)
        type MemStorageMap = std::collections::BTreeMap<String, (serde_json::Value, Option<u64>)>;
        let mem_local: Rc<RefCell<MemStorageMap>> =
            Rc::new(RefCell::new(std::collections::BTreeMap::new()));
        let mem_sync: Rc<RefCell<MemStorageMap>> =
            Rc::new(RefCell::new(std::collections::BTreeMap::new()));
        let mem_secret: Rc<RefCell<MemStorageMap>> =
            Rc::new(RefCell::new(std::collections::BTreeMap::new()));
        let now_secs = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        };
        let storage_target = |scope: &str| match scope {
            "sync" => crate::current_sync_storage_target(),
            "secret" => crate::current_secret_storage_target(),
            _ => crate::current_storage_target(),
        };
        let mem_for = |scope: &str,
                       local: &Rc<RefCell<MemStorageMap>>,
                       sync: &Rc<RefCell<MemStorageMap>>,
                       secret: &Rc<RefCell<MemStorageMap>>| match scope {
            "sync" => Rc::clone(sync),
            "secret" => Rc::clone(secret),
            _ => Rc::clone(local),
        };
        let (ml_get, ms_get, msec_get) = (
            Rc::clone(&mem_local),
            Rc::clone(&mem_sync),
            Rc::clone(&mem_secret),
        );
        let st_get_fn = Function::new(ctx.clone(), move |scope: String, key: String| -> String {
            let res = if let Some((dir, ext_id)) = storage_target(&scope) {
                if scope == "secret" {
                    crate::storage::secret_get(&dir, &ext_id, &key)
                } else {
                    crate::storage::get(&dir, &ext_id, &key)
                }
            } else {
                let target_mem = mem_for(&scope, &ml_get, &ms_get, &msec_get);
                let mut map = target_mem.borrow_mut();
                let now = now_secs();
                map.retain(|_, (_, exp)| exp.is_none_or(|e| e > now));
                Ok(map
                    .get(&key)
                    .map(|(v, _)| v.clone())
                    .unwrap_or(serde_json::Value::Null))
            };
            match res {
                Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        let (ml_all, ms_all, msec_all) = (
            Rc::clone(&mem_local),
            Rc::clone(&mem_sync),
            Rc::clone(&mem_secret),
        );
        let st_get_all_fn = Function::new(ctx.clone(), move |scope: String| -> String {
            let res = if let Some((dir, ext_id)) = storage_target(&scope) {
                if scope == "secret" {
                    crate::storage::secret_get_all(&dir, &ext_id).map(serde_json::Value::Object)
                } else {
                    crate::storage::get_all(&dir, &ext_id).map(serde_json::Value::Object)
                }
            } else {
                let target_mem = mem_for(&scope, &ml_all, &ms_all, &msec_all);
                let mut map = target_mem.borrow_mut();
                let now = now_secs();
                map.retain(|_, (_, exp)| exp.is_none_or(|e| e > now));
                let mut obj = serde_json::Map::with_capacity(map.len());
                for (k, (v, _)) in map.iter() {
                    obj.insert(k.clone(), v.clone());
                }
                Ok(serde_json::Value::Object(obj))
            };
            match res {
                Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        let (ml_set, ms_set, msec_set) = (
            Rc::clone(&mem_local),
            Rc::clone(&mem_sync),
            Rc::clone(&mem_secret),
        );
        let st_set_fn = Function::new(
            ctx.clone(),
            move |scope: String, key: String, value_json: String, ttl_secs: f64| -> String {
                let val: serde_json::Value = match serde_json::from_str(&value_json) {
                    Ok(v) => v,
                    Err(e) => {
                        return serde_json::json!({ "ok": false, "error": e.to_string() })
                            .to_string();
                    }
                };
                let ttl = if scope == "local" && ttl_secs.is_finite() && ttl_secs >= 0.0 {
                    Some(ttl_secs.floor() as u64)
                } else {
                    None
                };
                let res = if let Some((dir, ext_id)) = storage_target(&scope) {
                    if scope == "secret" {
                        crate::storage::secret_set(&dir, &ext_id, &key, val)
                    } else {
                        crate::storage::set(&dir, &ext_id, &key, val, ttl)
                    }
                } else {
                    let target_mem = mem_for(&scope, &ml_set, &ms_set, &msec_set);
                    let mut map = target_mem.borrow_mut();
                    if ttl == Some(0) {
                        map.remove(&key);
                    } else {
                        map.insert(key, (val, ttl.map(|s| now_secs().saturating_add(s))));
                    }
                    Ok(())
                };
                match res {
                    Ok(()) => serde_json::json!({ "ok": true }).to_string(),
                    Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
                }
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        let (ml_sm, ms_sm, msec_sm) = (
            Rc::clone(&mem_local),
            Rc::clone(&mem_sync),
            Rc::clone(&mem_secret),
        );
        let st_set_many_fn = Function::new(
            ctx.clone(),
            move |scope: String, entries_json: String, ttl_secs: f64| -> String {
                let entries: serde_json::Map<String, serde_json::Value> =
                    match serde_json::from_str(&entries_json) {
                        Ok(serde_json::Value::Object(m)) => m,
                        Ok(_) => {
                            return serde_json::json!({
                                "ok": false,
                                "error": "storage.set object argument must be a plain JSON object"
                            })
                            .to_string();
                        }
                        Err(e) => {
                            return serde_json::json!({ "ok": false, "error": e.to_string() })
                                .to_string();
                        }
                    };
                let ttl = if scope == "local" && ttl_secs.is_finite() && ttl_secs >= 0.0 {
                    Some(ttl_secs.floor() as u64)
                } else {
                    None
                };
                let res = if let Some((dir, ext_id)) = storage_target(&scope) {
                    if scope == "secret" {
                        crate::storage::secret_set_many(&dir, &ext_id, &entries)
                    } else {
                        crate::storage::set_many(&dir, &ext_id, &entries, ttl)
                    }
                } else {
                    let target_mem = mem_for(&scope, &ml_sm, &ms_sm, &msec_sm);
                    let mut map = target_mem.borrow_mut();
                    let exp = ttl.map(|s| now_secs().saturating_add(s));
                    for (k, v) in entries {
                        if ttl == Some(0) {
                            map.remove(&k);
                        } else {
                            map.insert(k, (v, exp));
                        }
                    }
                    Ok(())
                };
                match res {
                    Ok(()) => serde_json::json!({ "ok": true }).to_string(),
                    Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
                }
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        let (ml_rm, ms_rm, msec_rm) = (
            Rc::clone(&mem_local),
            Rc::clone(&mem_sync),
            Rc::clone(&mem_secret),
        );
        let st_rm_fn = Function::new(ctx.clone(), move |scope: String, key: String| -> String {
            let res = if let Some((dir, ext_id)) = storage_target(&scope) {
                if scope == "secret" {
                    crate::storage::secret_remove(&dir, &ext_id, &key)
                } else {
                    crate::storage::remove(&dir, &ext_id, &key)
                }
            } else {
                let target_mem = mem_for(&scope, &ml_rm, &ms_rm, &msec_rm);
                Ok(target_mem.borrow_mut().remove(&key).is_some())
            };
            match res {
                Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        let (ml_clr, ms_clr, msec_clr) = (
            Rc::clone(&mem_local),
            Rc::clone(&mem_sync),
            Rc::clone(&mem_secret),
        );
        let st_clr_fn = Function::new(ctx.clone(), move |scope: String| -> String {
            let res = if let Some((dir, ext_id)) = storage_target(&scope) {
                if scope == "secret" {
                    crate::storage::secret_clear(&dir, &ext_id)
                } else {
                    crate::storage::clear(&dir, &ext_id)
                }
            } else {
                let target_mem = mem_for(&scope, &ml_clr, &ms_clr, &msec_clr);
                target_mem.borrow_mut().clear();
                Ok(())
            };
            match res {
                Ok(()) => serde_json::json!({ "ok": true }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        let (ml_keys, ms_keys, msec_keys) = (
            Rc::clone(&mem_local),
            Rc::clone(&mem_sync),
            Rc::clone(&mem_secret),
        );
        let st_keys_fn = Function::new(ctx.clone(), move |scope: String| -> String {
            let res = if let Some((dir, ext_id)) = storage_target(&scope) {
                if scope == "secret" {
                    crate::storage::secret_keys(&dir, &ext_id)
                } else {
                    crate::storage::keys(&dir, &ext_id)
                }
            } else {
                let target_mem = mem_for(&scope, &ml_keys, &ms_keys, &msec_keys);
                let mut map = target_mem.borrow_mut();
                let now = now_secs();
                map.retain(|_, (_, exp)| exp.is_none_or(|e| e > now));
                Ok(map.keys().cloned().collect())
            };
            match res {
                Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_storage_get", st_get_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_storage_get_all", st_get_all_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_storage_set", st_set_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_storage_set_many", st_set_many_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_storage_remove", st_rm_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_storage_clear", st_clr_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_storage_keys", st_keys_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 8. Native showText and showFailure recorders
        let shown_slot = Rc::clone(&last_shown_text);
        let explicit_show_slot = Rc::clone(&explicit_show);
        let large_slot = Rc::clone(&show_large);
        let preview_slot = Rc::clone(&show_preview);
        let win_slot = Rc::clone(&show_window);
        let can_paste = inv.can_paste;
        let show_text_fn = Function::new(
            ctx.clone(),
            move |text: String,
                  is_explicit: bool,
                  large: bool,
                  preview: bool,
                  win_json: String|
                  -> String {
                *shown_slot.borrow_mut() = Some(text.clone());
                if is_explicit && !text.is_empty() {
                    let window = parse_window_opts(&win_json);
                    *explicit_show_slot.borrow_mut() = true;
                    *large_slot.borrow_mut() = large;
                    *preview_slot.borrow_mut() = preview;
                    *win_slot.borrow_mut() = window.clone();
                    crate::emit_live_show(
                        text.clone(),
                        preview && can_paste,
                        large,
                        preview,
                        window,
                    );
                }
                text
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_show_text", show_text_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let failure_slot = Rc::clone(&explicit_failure);
        let show_failure_fn = Function::new(ctx.clone(), move |msg: String| {
            *failure_slot.borrow_mut() = Some(msg);
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_show_failure", show_failure_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let show_image_slot = Rc::clone(&show_image);
        let show_image_fn = Function::new(
            ctx.clone(),
            move |src: String,
                  caption: String,
                  width: f64,
                  height: f64,
                  win_json: String|
                  -> bool {
                match crate::media::resolve_image_source(&src) {
                    Ok(resolved) => {
                        let w = if width.is_finite() && width > 0.0 {
                            width.round().clamp(120.0, 640.0) as u16
                        } else {
                            220
                        };
                        let h = if height.is_finite() && height > 0.0 {
                            height.round().clamp(120.0, 640.0) as u16
                        } else {
                            w
                        };
                        let (svg, data_uri, file_path) = match resolved {
                            crate::media::ResolvedImage::Svg(s) => (Some(s), None, None),
                            crate::media::ResolvedImage::DataUri(u) => (None, Some(u), None),
                            crate::media::ResolvedImage::FilePath(p) => (None, None, Some(p)),
                        };
                        let window = parse_window_opts(&win_json);
                        *show_image_slot.borrow_mut() = Some(crate::ImagePayload {
                            svg,
                            data_uri,
                            file_path,
                            caption,
                            width: w,
                            height: h,
                            window,
                        });
                        true
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "mioclip.showImage rejected media");
                        false
                    }
                }
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_show_image", show_image_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let dispatch_ui: Rc<dyn Fn(crate::ui::UiUpdate, bool) -> bool> = {
            let model_slot = Rc::clone(&offline_ui_model);
            let live_flag = Rc::clone(&live_ui_emitted);
            Rc::new(move |update, ignore_missing_single| {
                if crate::has_live_card() {
                    *live_flag.borrow_mut() = true;
                    crate::emit_live_card(update, ignore_missing_single);
                    return true;
                }
                match update {
                    crate::ui::UiUpdate::Replace { doc } => match crate::ui::UiModel::from_doc(*doc) {
                        Ok(model) => {
                            *model_slot.borrow_mut() = Some(model);
                            true
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "mioclip.showUI rejected UI document");
                            false
                        }
                    },
                    other => {
                        let mut guard = model_slot.borrow_mut();
                        let Some(model) = guard.as_mut() else {
                            return false;
                        };
                        match model.apply_update(other, ignore_missing_single) {
                            Ok(_) => true,
                            Err(e) => {
                                tracing::warn!(error = %e, "mioclip UI update rejected");
                                false
                            }
                        }
                    }
                }
            })
        };

        let dispatch_show = Rc::clone(&dispatch_ui);
        let show_card_fn = Function::new(ctx.clone(), move |json_str: String| -> bool {
            match crate::ui::parse_card_doc_json(&json_str) {
                Ok(doc) => dispatch_show(crate::ui::UiUpdate::replace(doc), false),
                Err(e) => {
                    tracing::warn!(error = %e, "mioclip.showUI rejected UI document");
                    false
                }
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_show_ui", show_card_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let dispatch_patch = Rc::clone(&dispatch_ui);
        let patch_card_fn =
            Function::new(ctx.clone(), move |id: String, patch_json: String| -> bool {
                match crate::ui::normalize_single_patch_json(&id, &patch_json) {
                    Ok(ops) if ops.is_empty() => true,
                    Ok(ops) => dispatch_patch(
                        crate::ui::UiUpdate::batch(ops, crate::ui::BatchMode::Atomic),
                        true,
                    ),
                    Err(e) => {
                        tracing::warn!(id = %id, error = %e, "mioclip.patchUI rejected patch");
                        false
                    }
                }
            })
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_patch_ui", patch_card_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let dispatch_batch = Rc::clone(&dispatch_ui);
        let patch_batch_fn = Function::new(
            ctx.clone(),
            move |ops_json: String, opts_json: String| -> bool {
                let opts = (!opts_json.trim().is_empty()).then_some(opts_json.as_str());
                match crate::ui::normalize_batch_json(&ops_json, opts) {
                    Ok(upd) => dispatch_batch(upd, false),
                    Err(e) => {
                        tracing::warn!(error = %e, "mioclip.patchUI batch rejected");
                        false
                    }
                }
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_patch_ui_batch", patch_batch_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let dispatch_state = Rc::clone(&dispatch_ui);
        let set_state_fn = Function::new(
            ctx.clone(),
            move |val_json: String, merge: bool| -> bool {
                if val_json.len() > crate::ui::MAX_UPDATE_JSON_BYTES {
                    tracing::warn!("mioclip.setUIState rejected oversized payload");
                    return false;
                }
                let Ok(value) = serde_json::from_str::<serde_json::Value>(&val_json) else {
                    tracing::warn!("mioclip.setUIState invalid JSON");
                    return false;
                };
                dispatch_state(
                    crate::ui::UiUpdate::single_op(crate::ui::UiOp::SetState { value, merge }),
                    false,
                )
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_set_ui_state", set_state_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let dispatch_toast = Rc::clone(&dispatch_ui);
        let toast_fn = Function::new(
            ctx.clone(),
            move |message: String, tone: String, duration_ms: f64| -> bool {
                let tone_opt = (!tone.trim().is_empty()).then_some(tone);
                let dur_opt = (duration_ms.is_finite() && duration_ms > 0.0)
                    .then_some(duration_ms.round().clamp(800.0, 10_000.0) as u32);
                dispatch_toast(
                    crate::ui::UiUpdate::single_op(crate::ui::UiOp::Toast {
                        message,
                        tone: tone_opt,
                        duration_ms: dur_opt,
                    }),
                    false,
                )
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_toast", toast_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let dispatch_push = Rc::clone(&dispatch_ui);
        let push_ui_fn = Function::new(ctx.clone(), move |json_str: String| -> bool {
            match crate::ui::parse_card_doc_json(&json_str) {
                Ok(doc) => dispatch_push(
                    crate::ui::UiUpdate::single_op(crate::ui::UiOp::PushView {
                        doc: Box::new(doc),
                    }),
                    false,
                ),
                Err(e) => {
                    tracing::warn!(error = %e, "mioclip.pushUI rejected UI document");
                    false
                }
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_push_ui", push_ui_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let dispatch_pop = Rc::clone(&dispatch_ui);
        let pop_ui_fn = Function::new(ctx.clone(), move || -> bool {
            dispatch_pop(crate::ui::UiUpdate::single_op(crate::ui::UiOp::PopView), false)
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_pop_ui", pop_ui_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let dispatch_pop_replace = Rc::clone(&dispatch_ui);
        let pop_ui_replace_fn = Function::new(ctx.clone(), move |json_str: String| -> bool {
            match crate::ui::parse_card_doc_json(&json_str) {
                Ok(doc) => dispatch_pop_replace(
                    crate::ui::UiUpdate::single_op(crate::ui::UiOp::PopAndReplace {
                        doc: Box::new(doc),
                    }),
                    false,
                ),
                Err(e) => {
                    tracing::warn!(error = %e, "mioclip.popUI(doc) rejected UI document");
                    false
                }
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_pop_ui_replace", pop_ui_replace_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let settings_slot = Rc::clone(&show_settings);
        let show_settings_fn = Function::new(ctx.clone(), move || {
            *settings_slot.borrow_mut() = true;
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_show_settings", show_settings_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 8b. Native openHtml: write a self-contained HTML preview file and open in browser
        let open_html_fn = Function::new(ctx.clone(), |html: String| -> bool {
            open_temp_html(&html)
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_open_html", open_html_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        // 9. Native logger: routes console.log/warn/error to tracing + bounded diagnostic log
        let log_quota = Rc::new(std::cell::Cell::new((0usize, 0usize, false)));
        let console_scope = js_log_scope.clone();
        let log_fn = Function::new(ctx.clone(), move |level: String, msg: String| {
            let diag_level = match level.as_str() {
                "error" => {
                    tracing::error!(target: "mioclip_js", "{msg}");
                    "ERROR"
                }
                "warn" => {
                    tracing::warn!(target: "mioclip_js", "{msg}");
                    "WARN"
                }
                "debug" => {
                    tracing::info!(target: "mioclip_js", "{msg}");
                    "DEBUG"
                }
                _ => {
                    tracing::info!(target: "mioclip_js", "{msg}");
                    "INFO"
                }
            };
            if !matches!(diag_level, "WARN" | "ERROR") && !mioclip_core::diag_log::is_verbose() {
                return;
            }
            let (count, bytes, warned) = log_quota.get();
            if count >= MAX_JS_LOG_ENTRIES_PER_RUN
                || bytes.saturating_add(msg.len()) > MAX_JS_LOG_BYTES_PER_RUN
            {
                if !warned {
                    log_quota.set((count, bytes, true));
                    mioclip_core::diag_log::warn(
                        &console_scope,
                        "console log quota exceeded for this run; further console output suppressed",
                    );
                }
                return;
            }
            log_quota.set((count + 1, bytes.saturating_add(msg.len()), false));
            mioclip_core::diag_log::log_entry(diag_level, &console_scope, &msg);
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_log", log_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let ensure_data_dir_fn = Function::new(ctx.clone(), || -> String {
            let Some((root, ext_id)) = crate::current_data_dir_target() else {
                return String::new();
            };
            let dir = crate::storage::extension_data_dir(&root, &ext_id);
            if let Err(e) = std::fs::create_dir_all(&dir) {
                tracing::warn!(error = %e, path = %dir.display(), "failed to create extension dataDir");
                return String::new();
            }
            dir.to_string_lossy().into_owned()
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_ensure_data_dir", ensure_data_dir_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

        let ensure_cache_dir_fn = Function::new(ctx.clone(), || -> String {
            let Some((root, ext_id)) = crate::current_cache_dir_target() else {
                return String::new();
            };
            let dir = crate::storage::extension_cache_dir(&root, &ext_id);
            if let Err(e) = std::fs::create_dir_all(&dir) {
                tracing::warn!(error = %e, path = %dir.display(), "failed to create extension cacheDir");
                return String::new();
            }
            dir.to_string_lossy().into_owned()
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
        globals
            .set("__mioclip_native_ensure_cache_dir", ensure_cache_dir_fn)
            .map_err(|e| ExecError::JavaScript(e.to_string()))?;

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

        let bootstrap_code = format!(
            r#"
// Base64 helpers (btoa / atob)
(function() {{
    var b64chars = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";
    globalThis.btoa = globalThis.btoa || function(input) {{
        var str = String(input);
        var output = "";
        for (var block, charCode, idx = 0, map = b64chars;
            str.charAt(idx | 0) || (map = "=", idx % 1);
            output += map.charAt(63 & block >> 8 - idx % 1 * 8)) {{
            charCode = str.charCodeAt(idx += 3/4);
            if (charCode > 0xFF) {{
                throw new Error("InvalidCharacterError: String contains characters outside Latin1 range");
            }}
            block = block << 8 | charCode;
        }}
        return output;
    }};
    globalThis.atob = globalThis.atob || function(input) {{
        var str = String(input).replace(/=+$/, "");
        if (str.length % 4 == 1) {{
            throw new Error("InvalidCharacterError: String is not correctly encoded");
        }}
        for (var bc = 0, bs, buffer, idx = 0, output = "";
            buffer = str.charAt(idx++);
            ~buffer && (bs = bc % 4 ? bs * 64 + buffer : buffer,
                bc++ % 4) ? output += String.fromCharCode(255 & bs >> (-2 * bc & 6)) : 0
        ) {{
            buffer = b64chars.indexOf(buffer);
        }}
        return output;
    }};

    function formatLogArgs(args) {{
        return Array.prototype.slice.call(args).map(function(arg) {{
            if (typeof arg === "object" && arg !== null) {{
                try {{ return JSON.stringify(arg); }} catch(e) {{ return String(arg); }}
            }}
            return String(arg);
        }}).join(" ");
    }}

    globalThis.console = globalThis.console || {{
        log: function() {{ __mioclip_native_log("debug", formatLogArgs(arguments)); }},
        debug: function() {{ __mioclip_native_log("debug", formatLogArgs(arguments)); }},
        info: function() {{ __mioclip_native_log("info", formatLogArgs(arguments)); }},
        warn: function() {{ __mioclip_native_log("warn", formatLogArgs(arguments)); }},
        error: function() {{ __mioclip_native_log("error", formatLogArgs(arguments)); }}
    }};
    globalThis.print = function() {{
        __mioclip_native_log("info", formatLogArgs(arguments));
    }};
    globalThis.__mioclip_make_storage = function(scope, allowTtl) {{
        return {{
            get: function(key) {{
                var raw = (arguments.length === 0 || key === undefined || key === null)
                    ? __mioclip_native_storage_get_all(scope)
                    : __mioclip_native_storage_get(scope, String(key));
                var res = JSON.parse(raw);
                if (!res.ok) throw new Error(res.error || "storage.get failed");
                return res.value;
            }},
            set: function(keyOrObj, value, opts) {{
                if (keyOrObj && typeof keyOrObj === "object" && !Array.isArray(keyOrObj)) {{
                    var batchTtl = (allowTtl && value && typeof value === "object" && typeof value.ttl === "number")
                        ? value.ttl : -1;
                    var batchRes = JSON.parse(__mioclip_native_storage_set_many(scope, JSON.stringify(keyOrObj), batchTtl));
                    if (!batchRes.ok) throw new Error(batchRes.error || "storage.set failed");
                    return true;
                }}
                var ttl = (allowTtl && opts && typeof opts === "object" && typeof opts.ttl === "number")
                    ? opts.ttl : -1;
                var encoded = typeof value === "undefined" ? "null" : JSON.stringify(value);
                var res = JSON.parse(__mioclip_native_storage_set(scope, String(keyOrObj), encoded, ttl));
                if (!res.ok) throw new Error(res.error || "storage.set failed");
                return true;
            }},
            remove: function(key) {{
                var res = JSON.parse(__mioclip_native_storage_remove(scope, String(key)));
                if (!res.ok) throw new Error(res.error || "storage.remove failed");
                return !!res.value;
            }},
            clear: function() {{
                var res = JSON.parse(__mioclip_native_storage_clear(scope));
                if (!res.ok) throw new Error(res.error || "storage.clear failed");
                return true;
            }},
            keys: function() {{
                var res = JSON.parse(__mioclip_native_storage_keys(scope));
                if (!res.ok) throw new Error(res.error || "storage.keys failed");
                return res.value;
            }}
        }};
    }};
    globalThis.__mioclip_window_opts = function(o) {{
        if (!o || typeof o !== "object" || !o.window || typeof o.window !== "object") return "";
        var src = o.window;
        var w = {{}};
        var any = false;
        if (typeof src.movable === "boolean") {{ w.movable = src.movable; any = true; }}
        if (typeof src.closeOnBlur === "boolean") {{ w.closeOnBlur = src.closeOnBlur; any = true; }}
        if (typeof src.alwaysOnTop === "boolean") {{ w.alwaysOnTop = src.alwaysOnTop; any = true; }}
        if (typeof src.rememberPosition === "boolean" || typeof src.rememberPosition === "string") {{
            w.rememberPosition = src.rememberPosition; any = true;
        }}
        if (typeof src.showCopy === "boolean") {{ w.showCopy = src.showCopy; any = true; }}
        if (typeof src.showPin === "boolean") {{ w.showPin = src.showPin; any = true; }}
        if (typeof src.showSettings === "boolean") {{ w.showSettings = src.showSettings; any = true; }}
        return any ? JSON.stringify(w) : "";
    }};
}})();

// MioClip & PopClip runtime objects
globalThis.mioclip = {{
    input: {input_json},
    context: {context_json},
    modifiers: {modifiers_json},
    options: __mioclip_options_obj,
    item: {item_json},
    actionIdentifier: {identifier_json},
    process: {process_json},
    copyText: function(text) {{
        return __mioclip_native_clip_write(String(text));
    }},
    pasteText: function(text) {{
        if (typeof text !== "undefined" && text !== null) {{
            return __mioclip_native_paste(String(text));
        }}
        return __mioclip_native_paste("");
    }},
    copy: function(text) {{
        return __mioclip_native_clip_write(String(text));
    }},
    paste: function(text) {{
        if (typeof text !== "undefined" && text !== null) {{
            return __mioclip_native_paste(String(text));
        }}
        return __mioclip_native_paste("");
    }},
    readClipboard: function() {{
        return __mioclip_native_clip_read();
    }},
    openUrl: function(url) {{
        return __mioclip_native_open_url(String(url));
    }},
    openPath: function(path, opts) {{
        var reveal = !!(opts && typeof opts === "object" && opts.reveal);
        return __mioclip_native_open_path(String(path), reveal);
    }},
    openHtml: function(html) {{
        return __mioclip_native_open_html(String(html));
    }},
    pressKey: function(combo) {{
        return __mioclip_native_press_key(String(combo));
    }},
    showText: function(text, opts) {{
        var o = (opts && typeof opts === "object") ? opts : null;
        var large = !!(o && o.style === "large");
        var preview = !!(o && o.preview);
        return __mioclip_native_show_text(String(text), true, large, preview, __mioclip_window_opts(o));
    }},
    showSuccess: function(text) {{
        if (typeof text !== "undefined" && text !== null) {{
            __mioclip_native_show_text(String(text), false, false, false, "");
        }}
    }},
    showFailure: function(text) {{
        __mioclip_native_show_failure(typeof text !== "undefined" && text !== null ? String(text) : "");
    }},
    showSettings: function() {{
        __mioclip_native_show_settings();
    }},
    showImage: function(src, opts) {{
        var o = (opts && typeof opts === "object") ? opts : null;
        var caption = (o && typeof o.caption !== "undefined" && o.caption !== null) ? String(o.caption) : "";
        var w = (o && typeof o.width === "number") ? o.width : 0;
        var h = (o && typeof o.height === "number") ? o.height : 0;
        return !!__mioclip_native_show_image(String(src || ""), caption, w, h, __mioclip_window_opts(o));
    }},
    showUI: function(doc) {{
        if (!doc || typeof doc !== "object") return false;
        return !!__mioclip_native_show_ui(JSON.stringify(doc));
    }},
    patchUI: function(idOrOps, patchOrOpts) {{
        if (Array.isArray(idOrOps)) {{
            var optsStr = (patchOrOpts && typeof patchOrOpts === "object") ? JSON.stringify(patchOrOpts) : "";
            return !!__mioclip_native_patch_ui_batch(JSON.stringify(idOrOps), optsStr);
        }}
        if (!idOrOps || !patchOrOpts || typeof patchOrOpts !== "object") return false;
        return !!__mioclip_native_patch_ui(String(idOrOps), JSON.stringify(patchOrOpts));
    }},
    setUIState: function(value, opts) {{
        var merge = !(opts && typeof opts === "object" && opts.merge === false);
        return !!__mioclip_native_set_ui_state(JSON.stringify(value === undefined ? null : value), merge);
    }},
    toast: function(message, tone, durationMs) {{
        if (tone && typeof tone === "object") {{
            durationMs = tone.durationMs;
            tone = tone.tone;
        }}
        return !!__mioclip_native_toast(String(message == null ? "" : message), tone ? String(tone) : "", Number(durationMs) || 0);
    }},
    pushUI: function(doc) {{
        if (!doc || typeof doc !== "object") return false;
        return !!__mioclip_native_push_ui(JSON.stringify(doc));
    }},
    popUI: function(doc) {{
        if (doc && typeof doc === "object") {{
            return !!__mioclip_native_pop_ui_replace(JSON.stringify(doc));
        }}
        return !!__mioclip_native_pop_ui();
    }},
    ui: {{
        row: function(children, opts) {{ return Object.assign({{ type: "row", children: children || [] }}, opts || {{}}); }},
        col: function(children, opts) {{ return Object.assign({{ type: "col", children: children || [] }}, opts || {{}}); }},
        canvas: function(children, opts) {{ return Object.assign({{ type: "canvas", children: children || [] }}, opts || {{}}); }},
        scroll: function(children, opts) {{ return Object.assign({{ type: "scroll", children: children || [] }}, opts || {{}}); }},
        group: function(id, title, a, b) {{
            if (Array.isArray(a)) return {{ type: "group", id: String(id), title: String(title || ""), children: a }};
            return Object.assign({{ type: "group", id: String(id), title: String(title || ""), children: b || [] }}, a || {{}});
        }},
        tabs: function(id, value, tabs, opts) {{
            return Object.assign({{ type: "tabs", id: String(id), value: String(value == null ? "" : value), tabs: tabs || [] }}, opts || {{}});
        }},
        listItem: function(opts) {{
            if (typeof opts === "string") return {{ type: "listItem", title: opts }};
            return Object.assign({{ type: "listItem" }}, opts || {{}});
        }},
        text: function(text, opts) {{ return Object.assign({{ type: "text", text: String(text == null ? "" : text) }}, opts || {{}}); }},
        markdown: function(text, opts) {{ return Object.assign({{ type: "markdown", text: String(text == null ? "" : text) }}, opts || {{}}); }},
        icon: function(name, opts) {{ return Object.assign({{ type: "icon", name: String(name || "") }}, opts || {{}}); }},
        image: function(src, opts) {{ return Object.assign({{ type: "image", src: String(src || "") }}, opts || {{}}); }},
        progress: function(a, b) {{
            if (typeof a === "number") return Object.assign({{ type: "progress", value: a }}, b || {{}});
            return Object.assign({{ type: "progress" }}, a || {{}});
        }},
        divider: function(opts) {{ return Object.assign({{ type: "divider" }}, opts || {{}}); }},
        spacer: function(size, opts) {{
            if (size && typeof size === "object") return Object.assign({{ type: "spacer" }}, size);
            return Object.assign(typeof size === "number" ? {{ type: "spacer", size: size }} : {{ type: "spacer" }}, opts || {{}});
        }},
        button: function(opts) {{ return Object.assign({{ type: "button" }}, opts || {{}}); }},
        menu: function(a, b) {{
            if (Array.isArray(a)) return Object.assign({{ type: "menu", items: a }}, b || {{}});
            return Object.assign({{ type: "menu" }}, a || {{}});
        }},
        select: function(id, value, options, opts) {{ return Object.assign({{ type: "select", id: String(id), value: String(value == null ? "" : value), options: options || [] }}, opts || {{}}); }},
        toggle: function(id, checked, opts) {{ return Object.assign({{ type: "toggle", id: String(id), checked: !!checked }}, opts || {{}}); }},
        input: function(id, value, opts) {{ return Object.assign({{ type: "input", id: String(id), value: String(value == null ? "" : value) }}, opts || {{}}); }}
    }},
    fetchAll: function(reqs, onEach) {{
        var raw = __mioclip_native_fetch_all(JSON.stringify(reqs || []), function(idx, itemRaw) {{
            if (typeof onEach === "function") {{
                var r = JSON.parse(itemRaw);
                onEach(idx, {{
                    status: r.status,
                    statusText: r.statusText,
                    ok: r.ok,
                    data: r.body,
                    error: r.error,
                    text: function() {{ return r.body; }},
                    json: function() {{ return JSON.parse(r.body); }}
                }});
            }}
        }});
        var arr = JSON.parse(raw);
        return arr.map(function(r) {{
            if (!r) return null;
            return {{
                status: r.status,
                statusText: r.statusText,
                ok: r.ok,
                data: r.body,
                error: r.error,
                text: function() {{ return r.body; }},
                json: function() {{ return JSON.parse(r.body); }}
            }};
        }});
    }},
    sleep: function(ms) {{
        __mioclip_native_sleep(Number(ms) || 0);
    }},
    wait: function(ms) {{
        __mioclip_native_sleep(Number(ms) || 0);
    }},
    btoa: function(str) {{
        return globalThis.btoa(str);
    }},
    atob: function(b64) {{
        return globalThis.atob(b64);
    }},
    clipboard: {{
        read: function() {{
            return __mioclip_native_clip_read();
        }},
        write: function(text) {{
            return __mioclip_native_clip_write(String(text));
        }},
        get text() {{
            return __mioclip_native_clip_read();
        }},
        set text(val) {{
            __mioclip_native_clip_write(String(val));
        }}
    }},
    run: function(cmd, args, opts) {{
        return JSON.parse(__mioclip_native_run(String(cmd), JSON.stringify(args || []), JSON.stringify(opts || {{}})));
    }},
    spawn: function(cmd, args, opts) {{
        return JSON.parse(__mioclip_native_spawn(String(cmd), JSON.stringify(args || []), JSON.stringify(opts || {{}})));
    }},
    fs: {{
        exists: function(path) {{
            var res = JSON.parse(__mioclip_native_fs_exists(String(path)));
            if (!res.ok) throw new Error(res.error || "fs.exists failed");
            return !!res.value;
        }},
        readText: function(path) {{
            var res = JSON.parse(__mioclip_native_fs_read_text(String(path)));
            if (!res.ok) throw new Error(res.error || "fs.readText failed");
            return res.value;
        }},
        writeText: function(path, content) {{
            var res = JSON.parse(__mioclip_native_fs_write_text(String(path), String(content)));
            if (!res.ok) throw new Error(res.error || "fs.writeText failed");
            return true;
        }},
        appendText: function(path, content) {{
            var res = JSON.parse(__mioclip_native_fs_append_text(String(path), String(content)));
            if (!res.ok) throw new Error(res.error || "fs.appendText failed");
            return true;
        }}
    }},
    storage: Object.assign(__mioclip_make_storage("local", true), {{
        sync: __mioclip_make_storage("sync", false),
        secret: __mioclip_make_storage("secret", false)
    }}),
    fetch: function(url, opts) {{
        if (opts && typeof opts === "object" && typeof opts.onChunk === "function") {{
            var onChunk = opts.onChunk;
            var copy = Object.assign({{}}, opts);
            delete copy.onChunk;
            var rawRes = __mioclip_native_fetch_stream(String(url || ""), JSON.stringify(copy), onChunk);
            var sres = JSON.parse(rawRes);
            if (sres.error) {{
                return Promise.reject(new Error(sres.error));
            }}
            return Promise.resolve({{
                status: sres.status,
                statusText: sres.statusText,
                ok: sres.ok,
                data: sres.body,
                text: function() {{ return sres.body; }},
                json: function() {{ return JSON.parse(sres.body); }}
            }});
        }}
        return new Promise(function(resolve, reject) {{
            var id = __mioclip_native_fetch_async(String(url || ""), JSON.stringify(opts || {{}}));
            if (id < 0) {{ reject(new Error("Too many pending async tasks (limit: 64)")); return; }}
            __mioclip_pending_tasks[id] = {{ resolve: resolve, reject: reject }};
        }});
    }},
    download: function(url, destPath, opts) {{
        return new Promise(function(resolve, reject) {{
            var id = __mioclip_native_download_async(String(url || ""), String(destPath || ""), JSON.stringify(opts || {{}}));
            if (id < 0) {{ reject(new Error("Too many pending async tasks (limit: 64)")); return; }}
            __mioclip_pending_tasks[id] = {{ resolve: resolve, reject: reject }};
        }});
    }},
    downloadAll: function(tasks, onEach, opts) {{
        var cb = typeof onEach === "function" ? onEach : null;
        var options = (opts && typeof opts === "object")
            ? opts
            : ((onEach && typeof onEach === "object" && !cb) ? onEach : {{}});
        var raw = __mioclip_native_download_all(
            JSON.stringify(tasks || []),
            JSON.stringify(options),
            function(idx, itemRaw) {{
                if (cb) {{
                    var r = JSON.parse(itemRaw);
                    cb(idx, {{
                        status: r.status,
                        statusText: r.statusText || "",
                        ok: !!r.ok,
                        path: r.path || "",
                        bytes: r.bytes || 0,
                        contentType: r.contentType || "",
                        cached: !!r.cached,
                        error: r.error || ""
                    }});
                }}
            }}
        );
        return JSON.parse(raw).map(function(r) {{
            return {{
                status: r.status,
                statusText: r.statusText || "",
                ok: !!r.ok,
                path: r.path || "",
                bytes: r.bytes || 0,
                contentType: r.contentType || "",
                cached: !!r.cached,
                error: r.error || ""
            }};
        }});
    }}
}};

globalThis.fetch = globalThis.mioclip.fetch;
globalThis.mioclip.pasteboard = globalThis.mioclip.clipboard;
globalThis.mioclip.run.supportsStdin = true;
globalThis.mioclip.spawn.supportsStdin = true;

(function() {{
    var __cachedDataDir = null;
    Object.defineProperty(globalThis.mioclip.context, "dataDir", {{
        enumerable: true,
        configurable: true,
        get: function() {{
            if (__cachedDataDir === null) {{
                __cachedDataDir = __mioclip_native_ensure_data_dir();
            }}
            return __cachedDataDir;
        }}
    }});
    var __cachedCacheDir = null;
    Object.defineProperty(globalThis.mioclip.context, "cacheDir", {{
        enumerable: true,
        configurable: true,
        get: function() {{
            if (__cachedCacheDir === null) {{
                __cachedCacheDir = __mioclip_native_ensure_cache_dir();
            }}
            return __cachedCacheDir;
        }}
    }});
}})();

// PopClip standard specification alignment
globalThis.popclip = {{
    input: Object.assign({{}}, globalThis.mioclip.input, {{
        text: globalThis.mioclip.input.fullText
    }}),
    context: globalThis.mioclip.context,
    modifiers: globalThis.mioclip.modifiers,
    options: globalThis.mioclip.options,
    clipboard: globalThis.mioclip.clipboard,
    pasteboard: globalThis.mioclip.clipboard,
    pressKey: globalThis.mioclip.pressKey,
    run: globalThis.mioclip.run,
    spawn: globalThis.mioclip.spawn,
    fs: globalThis.mioclip.fs,
    storage: globalThis.mioclip.storage,
    fetch: globalThis.mioclip.fetch,
    readClipboard: globalThis.mioclip.readClipboard,
    copy: globalThis.mioclip.copy,
    paste: globalThis.mioclip.paste,
    copyText: globalThis.mioclip.copyText,
    pasteText: globalThis.mioclip.pasteText,
    openUrl: globalThis.mioclip.openUrl,
    openPath: globalThis.mioclip.openPath,
    openHtml: globalThis.mioclip.openHtml,
    showText: globalThis.mioclip.showText,
    showSuccess: globalThis.mioclip.showSuccess,
    showFailure: globalThis.mioclip.showFailure,
    showSettings: globalThis.mioclip.showSettings,
    showImage: globalThis.mioclip.showImage,
    showUI: globalThis.mioclip.showUI,
    patchUI: globalThis.mioclip.patchUI,
    setUIState: globalThis.mioclip.setUIState,
    toast: globalThis.mioclip.toast,
    pushUI: globalThis.mioclip.pushUI,
    popUI: globalThis.mioclip.popUI,
    fetchAll: globalThis.mioclip.fetchAll,
    ui: globalThis.mioclip.ui
}};

// PopClip global pasteboard object
globalThis.pasteboard = globalThis.mioclip.clipboard;

// PopClip-compatible XMLHttpRequest shim (supports axios and legacy XHR extensions)
globalThis.XMLHttpRequest = globalThis.XMLHttpRequest || (function() {{
    function XHR() {{
        this.readyState = 0;
        this.status = 0;
        this.statusText = "";
        this.responseText = "";
        this.response = "";
        this.responseType = "";
        this.timeout = 0;
        this.onreadystatechange = null;
        this.onload = null;
        this.onerror = null;
        this.ontimeout = null;
        this._method = "GET";
        this._url = "";
        this._headers = {{}};
        this._respHeaders = {{}};
        this._listeners = {{}};
        this._aborted = false;
    }}
    XHR.UNSENT = 0; XHR.OPENED = 1; XHR.HEADERS_RECEIVED = 2; XHR.LOADING = 3; XHR.DONE = 4;
    XHR.prototype._emit = function(type, evt) {{
        var fn = this["on" + type];
        if (typeof fn === "function") fn.call(this, evt || {{ target: this }});
        var list = this._listeners[type] || [];
        for (var i = 0; i < list.length; i++) list[i].call(this, evt || {{ target: this }});
    }};
    XHR.prototype.addEventListener = function(type, fn) {{
        if (typeof fn !== "function") return;
        (this._listeners[type] = this._listeners[type] || []).push(fn);
    }};
    XHR.prototype.removeEventListener = function(type, fn) {{
        var list = this._listeners[type];
        if (!list) return;
        this._listeners[type] = list.filter(function(x) {{ return x !== fn; }});
    }};
    XHR.prototype.open = function(method, url) {{
        this._method = String(method || "GET").toUpperCase();
        this._url = String(url || "");
        this._headers = {{}};
        this._respHeaders = {{}};
        this._aborted = false;
        this.readyState = 1;
        this._emit("readystatechange");
    }};
    XHR.prototype.setRequestHeader = function(name, value) {{
        this._headers[String(name)] = String(value);
    }};
    XHR.prototype.getResponseHeader = function(name) {{
        var key = String(name || "").toLowerCase();
        return Object.prototype.hasOwnProperty.call(this._respHeaders, key) ? this._respHeaders[key] : null;
    }};
    XHR.prototype.getAllResponseHeaders = function() {{
        var keys = Object.keys(this._respHeaders);
        return keys.map(function(k) {{ return k + ": " + this._respHeaders[k]; }}, this).join("\r\n");
    }};
    XHR.prototype.abort = function() {{
        this._aborted = true;
        this.readyState = 4;
        this._emit("abort");
    }};
    XHR.prototype.send = function(body) {{
        if (this._aborted) return;
        var opts = {{ method: this._method, headers: this._headers }};
        if (body !== undefined && body !== null && this._method !== "GET" && this._method !== "HEAD") {{
            opts.body = String(body);
        }}
        if (this.timeout > 0) opts.timeout = this.timeout;
        try {{
            var raw = __mioclip_native_fetch(this._url, JSON.stringify(opts));
            if (this._aborted) return;
            var res = JSON.parse(raw);
            if (res.error) {{
                this.readyState = 4;
                this.status = 0;
                this._emit("readystatechange");
                var errMsg = String(res.error).toLowerCase();
                if (errMsg.indexOf("timed out") >= 0 || errMsg.indexOf("timeout") >= 0) {{
                    this._emit("timeout");
                }} else {{
                    this._emit("error", {{ message: res.error, target: this }});
                }}
                return;
            }}
            this.status = res.status || 0;
            this.statusText = res.statusText || "";
            this.responseText = res.body || "";
            this.response = this.responseType === "json" ? JSON.parse(this.responseText || "null") : this.responseText;
            this._respHeaders = {{}};
            if (res.headers && typeof res.headers === "object") {{
                Object.keys(res.headers).forEach(function(k) {{
                    this._respHeaders[k.toLowerCase()] = String(res.headers[k]);
                }}, this);
            }}
            this.readyState = 2;
            this._emit("readystatechange");
            this.readyState = 4;
            this._emit("readystatechange");
            this._emit("load");
        }} catch (e) {{
            this.readyState = 4;
            this._emit("readystatechange");
            this._emit("error", {{ message: String(e), target: this }});
        }}
    }};
    return XHR;
}})();

var __mioclip_pending_tasks = Object.create(null);
globalThis.__mioclip_resolve_task = function(id, kind, rawJson) {{
    var entry = __mioclip_pending_tasks[id];
    if (!entry) return;
    delete __mioclip_pending_tasks[id];
    if (kind === "sleep") {{
        entry.resolve();
        return;
    }}
    var res = JSON.parse(rawJson);
    if (res.error) {{
        entry.reject(new Error(res.error));
        return;
    }}
    if (kind === "fetch") {{
        entry.resolve({{
            status: res.status,
            statusText: res.statusText,
            ok: res.ok,
            data: res.body,
            text: function() {{ return res.body; }},
            json: function() {{ return JSON.parse(res.body); }}
        }});
    }} else if (kind === "download") {{
        entry.resolve({{
            status: res.status,
            statusText: res.statusText,
            ok: !!res.ok,
            path: res.path,
            bytes: res.bytes,
            contentType: res.contentType || "",
            cached: !!res.cached
        }});
    }}
}};

globalThis.sleep = function(ms) {{
    return new Promise(function(resolve, reject) {{
        var id = __mioclip_native_sleep_async(Number(ms) || 0);
        if (id < 0) {{ reject(new Error("Too many pending async tasks (limit: 64)")); return; }}
        __mioclip_pending_tasks[id] = {{ resolve: resolve, reject: reject }};
    }});
}};
"#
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
                if started.elapsed() >= MAX_TOTAL_SCRIPT_TIMEOUT {
                    async_cancel.store(true, Ordering::Release);
                    return Err(ExecError::JavaScript(
                        "Execution deadline exceeded while awaiting async operation".into(),
                    ));
                }
                match async_rx.recv_timeout(HTTP_CANCEL_POLL) {
                    Ok(task_res) => {
                        let mut p = pending_async.borrow_mut();
                        *p = p.saturating_sub(1);
                        drop(p);
                        let step_deadline_ms = (started.elapsed() + SCRIPT_TIMEOUT)
                            .min(MAX_TOTAL_SCRIPT_TIMEOUT)
                            .as_millis() as u64;
                        deadline_ms.fetch_max(step_deadline_ms, Ordering::Relaxed);
                        let (id, kind, payload) = match task_res {
                            AsyncTaskResult::Fetch(id, v) => (id, "fetch", v.to_string()),
                            AsyncTaskResult::Download(id, v) => (id, "download", v.to_string()),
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
            // active channel, do NOT emit a duplicate final Effect::ShowCard snapshot.
            show_card: if *live_ui_emitted.borrow() {
                None
            } else {
                offline_ui_model.borrow().as_ref().map(crate::ui::UiModel::to_doc)
            },
            show_settings: *show_settings.borrow(),
            failure_status,
        })
    })
}

fn open_temp_html(html: &str) -> bool {
    const MAX_PREVIEW_HTML_BYTES: usize = 512 * 1024;
    const MAX_PREVIEW_FILES: usize = 20;
    if html.trim().is_empty() || html.len() > MAX_PREVIEW_HTML_BYTES {
        return false;
    }
    let dir = std::env::temp_dir().join("mioclip-preview");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    if let Ok(read) = std::fs::read_dir(&dir) {
        let mut entries: Vec<_> = read
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                let mtime = meta.modified().ok()?;
                Some((mtime, e.path()))
            })
            .collect();
        if entries.len() >= MAX_PREVIEW_FILES {
            entries.sort_by_key(|(t, _)| *t);
            let remove_n = entries.len().saturating_sub(MAX_PREVIEW_FILES - 1);
            for (_, p) in entries.into_iter().take(remove_n) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = dir.join(format!("preview-{stamp}.html"));
    if std::fs::write(&path, html.as_bytes()).is_err() {
        return false;
    }
    crate::open::url(&path.to_string_lossy()).is_ok()
}

fn allow_foreground_process() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        if let Err(e) = AllowSetForegroundWindow(ASFW_ANY) {
            tracing::warn!(error = %e, "AllowSetForegroundWindow(ASFW_ANY) failed");
            #[cfg(debug_assertions)]
            eprintln!("[mioclip] AllowSetForegroundWindow(ASFW_ANY) failed in js: {e}");
        }
    }
}

fn parse_stdin(opts_json: &str) -> Option<String> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(opts_json) else {
        return None;
    };
    val.get("stdin").and_then(|v| v.as_str()).map(str::to_owned)
}

#[allow(dead_code)]
fn resolve_macos_spawn_command(
    cmd: &str,
    args: &[String],
    is_app_bundle_dir: bool,
) -> (String, Vec<String>) {
    let trimmed = cmd.trim_end_matches('/');
    if is_app_bundle_dir && trimmed.to_ascii_lowercase().ends_with(".app") {
        let mut out = Vec::with_capacity(args.len() + 3);
        out.push("-a".to_owned());
        out.push(trimmed.to_owned());
        if !args.is_empty() {
            out.push("--args".to_owned());
            out.extend(args.iter().cloned());
        }
        return ("open".to_owned(), out);
    }
    (cmd.to_owned(), args.to_vec())
}

fn parse_cwd(opts_json: &str) -> Option<String> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(opts_json) else {
        return None;
    };
    let raw = val.get("cwd").and_then(|v| v.as_str())?;
    let cleaned = clean_path_candidate(raw);
    if cleaned.is_empty() {
        return None;
    }
    let expanded = mioclip_ext::detect::expand_path(cleaned);
    (!expanded.trim().is_empty()).then_some(expanded)
}

#[cfg(windows)]
fn parse_show_window(opts_json: &str) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(opts_json) else {
        return false;
    };
    val.get("showWindow")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| {
            !val.get("hideWindow")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::Invocation;
    use mioclip_ext::keycombo::Modifiers;
    use std::collections::HashMap;

    static TEST_CLIPBOARD_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn test_inv<'a>(
        full: &'a str,
        matched: &'a str,
        options: &'a HashMap<String, String>,
    ) -> Invocation<'a> {
        Invocation {
            full_text: full,
            matched,
            html: None,
            markdown: None,
            options,
            boolean_options: None,
            number_options: None,
            item: None,
            modifiers: Modifiers::default(),
            can_paste: true,
            can_cut: true,
            app_name: "test",
            process: "test.exe",
            copy_shortcut: Default::default(),
            paste_shortcut: Default::default(),
            paste_settle_ms: None,
        }
    }

    #[test]
    fn javascript_basic_transform() {
        let options = HashMap::new();
        let inv = test_inv("HELLO WORLD", "HELLO WORLD", &options);
        let code = ScriptSource::Inline("return mioclip.input.text.toLowerCase();".into());
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("hello world".into()));
    }

    #[test]
    fn javascript_boolean_options_conversion() {
        let mut options = HashMap::new();
        options.insert("enable_flag".into(), "1".into());
        options.insert("disable_flag".into(), "0".into());
        options.insert("custom_str".into(), "hello".into());

        let inv = test_inv("text", "text", &options);
        let code = ScriptSource::Inline(
            r#"
            if (mioclip.options.enable_flag === true && mioclip.options.disable_flag === false) {
                return "bool_ok:" + mioclip.options.custom_str;
            }
            return "bool_fail";
            "#
            .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("bool_ok:hello".into()));
    }

    #[test]
    fn javascript_show_text_fallback_when_no_explicit_return() {
        let options = HashMap::new();
        let inv = test_inv("sample", "sample", &options);
        let code = ScriptSource::Inline(
            r#"
            popclip.showText("Calculated: 42");
            "#
            .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("Calculated: 42".into()));
    }

    #[test]
    fn javascript_show_failure_reports_error() {
        let options = HashMap::new();
        let inv = test_inv("sample", "sample", &options);
        let code = ScriptSource::Inline(
            r#"
            popclip.showFailure("Invalid format");
            "#
            .into(),
        );
        let res = run(&code, None, None, &inv);
        assert!(matches!(res, Err(ExecError::JavaScript(msg)) if msg.contains("Invalid format")));
    }

    #[test]
    #[ignore = "touches real system clipboard and synthesises keystrokes"]
    fn javascript_popclip_alignment() {
        let _lock = TEST_CLIPBOARD_MUTEX
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let options = HashMap::new();
        let inv = test_inv("Full Selection Text", "Selection", &options);
        let code = ScriptSource::Inline(
            r#"
            popclip.copyText("copied_via_popclip");
            const fromPasteboard = pasteboard.text;
            popclip.pasteText("pasted_via_popclip");
            return popclip.input.text + " | " + popclip.input.matchedText + " | " + fromPasteboard;
            "#
            .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(
            res,
            Some("Full Selection Text | Selection | copied_via_popclip".into())
        );
    }

    #[test]
    fn javascript_async_and_top_level_await() {
        let options = HashMap::new();
        let inv = test_inv("async test", "async test", &options);
        let code = ScriptSource::Inline(
            r#"
            const res = await Promise.resolve("async_result");
            return res.toUpperCase();
            "#
            .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("ASYNC_RESULT".into()));
    }

    #[test]
    fn javascript_btoa_and_atob() {
        let options = HashMap::new();
        let inv = test_inv("Hello", "Hello", &options);
        let code = ScriptSource::Inline(
            r#"
            const encoded = mioclip.btoa(mioclip.input.text);
            const decoded = mioclip.atob(encoded);
            return encoded + " | " + decoded;
            "#
            .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("SGVsbG8= | Hello".into()));
    }

    #[test]
    fn javascript_text_encoder_and_decoder_utf8() {
        let options = HashMap::new();
        let inv = test_inv("你好a", "你好a", &options);
        let code = ScriptSource::Inline(
            r#"
            const bytes = new TextEncoder().encode(mioclip.input.text);
            const roundtrip = new TextDecoder().decode(bytes);
            return bytes.length + "|" + roundtrip;
            "#
            .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("7|你好a".into()));
    }

    #[test]
    fn javascript_url_and_search_params() {
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let code = ScriptSource::Inline(
            r#"
            const u = new URL("https://example.com/p?utm_source=x&id=42#h");
            u.searchParams.delete("utm_source");
            return u.pathname + "|" + u.searchParams.get("id") + "|" + u.toString();
            "#
            .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("/p|42|https://example.com/p?id=42#h".into()));
    }

    #[test]
    fn javascript_run_command_returns_contract() {
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let run_call = if cfg!(windows) {
            r#"mioclip.run("cmd", ["/c", "echo", "mioclip_cli_test"])"#
        } else {
            r#"mioclip.run("/bin/echo", ["mioclip_cli_test"])"#
        };
        let code = ScriptSource::Inline(format!(
            r#"
            const res = {run_call};
            if (res.code === 0) {{
                return res.stdout.trim();
            }}
            return "failed: " + res.stderr;
            "#
        ));
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("mioclip_cli_test".into()));
    }

    #[test]
    fn javascript_spawn_detached_returns_pid() {
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let (spawn_call, run_call) = if cfg!(windows) {
            (
                r#"mioclip.spawn("cmd", ["/c", "exit", "0"], { hideWindow: true })"#,
                r#"mioclip.run("cmd", ["/c", "echo", "ok"], { showWindow: false })"#,
            )
        } else {
            (
                r#"mioclip.spawn("/usr/bin/true", [], { hideWindow: true })"#,
                r#"mioclip.run("/bin/echo", ["ok"], { showWindow: false })"#,
            )
        };
        let code = ScriptSource::Inline(format!(
            r#"
            const s = {spawn_call};
            const r = {run_call};
            return s.ok && s.pid > 0 && r.code === 0 && r.stdout.trim() === "ok" ? "spawn_ok" : "fail";
            "#
        ));
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("spawn_ok".into()));
    }

    #[test]
    fn javascript_run_large_output_no_deadlock() {
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        // Generate substantial output to ensure large stdout streams do not deadlock an un-drained pipe.
        let run_call = if cfg!(windows) {
            r#"mioclip.run("cmd", ["/c", "dir", "C:\\Windows\\System32"])"#
        } else {
            r#"mioclip.run("/bin/ls", ["-la", "/usr/bin"])"#
        };
        let code = ScriptSource::Inline(format!(
            r#"
            const res = {run_call};
            return res.code === 0 && res.stdout.length > 1000 ? "large_output_ok" : "fail";
            "#
        ));
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("large_output_ok".into()));
    }

    #[test]
    #[ignore = "touches real system clipboard and synthesises keystrokes"]
    fn javascript_clipboard_three_functions() {
        let _lock = TEST_CLIPBOARD_MUTEX
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let code = ScriptSource::Inline(
            r#"
            mioclip.copy("written_data");
            const r1 = mioclip.readClipboard();
            const pasteOk = mioclip.paste("pasted_data");
            const r2 = mioclip.readClipboard();
            return r1 + " | " + r2 + " | " + (pasteOk ? "ok" : "fail");
            "#
            .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("written_data | pasted_data | ok".into()));
    }

    #[test]
    fn javascript_coerces_non_string_returns() {
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let code = ScriptSource::Inline("return 42 + 8;".into());
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("50".into()));
    }

    #[test]
    fn javascript_script_file_resolution() {
        let tmp = std::env::temp_dir().join(format!("mioclip_js_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let script_path = tmp.join("action.js");
        std::fs::write(&script_path, "return 'from_file:' + mioclip.input.text;").unwrap();

        let options = HashMap::new();
        let inv = test_inv("sample", "sample", &options);
        let source = ScriptSource::File("action.js".into());
        let res = run(&source, Some(&tmp), None, &inv).unwrap();
        assert_eq!(res, Some("from_file:sample".into()));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn javascript_rejects_parent_traversal() {
        let tmp = std::env::temp_dir().join(format!("mioclip_esc_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);

        let options = HashMap::new();
        let inv = test_inv("sample", "sample", &options);
        let source = ScriptSource::File("../secret.js".into());
        let res = run(&source, Some(&tmp), None, &inv);
        assert!(matches!(res, Err(ExecError::InvalidScriptPath(..))));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn javascript_show_text_sets_explicit_show_flag() {
        let options = HashMap::new();
        let inv = test_inv("文本", "文本", &options);
        let shown = run_outcome(
            &ScriptSource::Inline("mioclip.showText('wén běn');".into()),
            None,
            None,
            &inv,
        )
        .unwrap();
        assert_eq!(shown.text.as_deref(), Some("wén běn"));
        assert!(shown.explicit_show);

        let plain = run_outcome(
            &ScriptSource::Inline("return 'foo';".into()),
            None,
            None,
            &inv,
        )
        .unwrap();
        assert_eq!(plain.text.as_deref(), Some("foo"));
        assert!(!plain.explicit_show);
    }

    #[test]
    fn javascript_global_fetch_alias_exists() {
        let options = HashMap::new();
        let inv = test_inv("sample", "sample", &options);
        let code = ScriptSource::Inline(
            "return typeof fetch === 'function' && fetch === mioclip.fetch ? 'ok' : 'missing';"
                .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("ok".into()));
    }

    #[test]
    fn javascript_typed_options_preserve_numeric_strings() {
        let options = HashMap::from([("flag".into(), "1".into()), ("rate".into(), "0".into())]);
        let bool_opts = std::collections::HashSet::from(["flag".into()]);
        let inv = Invocation {
            boolean_options: Some(&bool_opts),
            ..test_inv("sample", "sample", &options)
        };
        let code = ScriptSource::Inline(
            "return (typeof mioclip.options.flag) + ':' + mioclip.options.flag + '|' + (typeof mioclip.options.rate) + ':' + mioclip.options.rate;"
                .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("boolean:true|string:0".into()));
    }

    #[test]
    fn javascript_run_and_spawn_support_utf8_stdin() {
        let options = HashMap::new();
        let inv = test_inv("sample", "sample", &options);
        let run_call = if cfg!(windows) {
            r#"mioclip.run(
                "powershell.exe",
                [
                    "-NoProfile",
                    "-Command",
                    "[Console]::InputEncoding=[Text.Encoding]::UTF8;[Console]::OutputEncoding=[Text.Encoding]::UTF8;[Console]::In.ReadToEnd()"
                ],
                { stdin: "你好 Sotto" }
            )"#
        } else {
            r#"mioclip.run("/bin/cat", [], { stdin: "你好 Sotto" })"#
        };
        let code = ScriptSource::Inline(format!(
            r#"
            if (mioclip.run.supportsStdin !== true || mioclip.spawn.supportsStdin !== true) {{
                return "missing_flag";
            }}
            const res = {run_call};
            return res.code === 0 ? res.stdout.trim() : ("err:" + res.stderr);
            "#
        ));
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("你好 Sotto".into()));
    }

    #[test]
    fn javascript_receives_mioclip_item_and_escapes_single_pass_templates() {
        let options = HashMap::new();
        let item = serde_json::json!({
            "icon": "",
            "content": "time={{time}}, raw=\\{{time}}, esc=\\\\{{time}}, keep={{unknown}}, text={{text}}"
        });
        let inv = Invocation {
            item: Some(&item),
            ..test_inv("{{time}}", "{{time}}", &options)
        };
        let code = ScriptSource::Inline(
            r#"
            const vars = {
                time: () => "12:34:56",
                text: () => mioclip.input.text,
            };
            const tpl = String(mioclip.item.content || "");
            const out = tpl.replace(/(\\*)(\{\{([a-zA-Z0-9_]+)(?::([^}]*))?\}\})/g, (m, slashes, token, name, arg) => {
                if (slashes.length % 2 === 1) {
                    return slashes.slice(0, -1) + token;
                }
                const prefix = slashes.slice(0, slashes.length / 2);
                const fn = Object.prototype.hasOwnProperty.call(vars, name) ? vars[name] : null;
                if (!fn) {
                    return prefix + token;
                }
                return prefix + String(fn(arg));
            });
            return out;
            "#
            .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(
            res,
            Some(
                "time=12:34:56, raw={{time}}, esc=\\12:34:56, keep={{unknown}}, text={{time}}"
                    .into()
            )
        );
    }

    #[test]
    fn javascript_number_options_coerce_to_js_numbers() {
        let options = HashMap::from([
            ("port".into(), "8080".into()),
            ("text".into(), "8080".into()),
        ]);
        let num_opts = std::collections::HashSet::from(["port".into()]);
        let inv = Invocation {
            number_options: Some(&num_opts),
            ..test_inv("sample", "sample", &options)
        };
        let code = ScriptSource::Inline(
            "return (typeof mioclip.options.port) + ':' + (mioclip.options.port + 1) + '|' + (typeof mioclip.options.text);"
                .into(),
        );
        let res = run(&code, None, None, &inv).unwrap();
        assert_eq!(res, Some("number:8081|string".into()));
    }

    #[test]
    fn snippets_extension_real_script_expands_tokens_and_escapes_cleanly() {
        let cfg_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../mioclip-extensions/extensions/Snippets.mioclipext/Config.yaml");
        if !cfg_path.exists() {
            return;
        }
        let raw = std::fs::read_to_string(&cfg_path).expect("read Snippets Config.yaml");
        let js_section = raw
            .split_once("javascript: |")
            .expect("Snippets Config.yaml must contain javascript: |")
            .1;
        let js_lines: Vec<&str> = js_section
            .lines()
            .skip(1)
            .filter_map(|line| line.strip_prefix("      "))
            .collect();
        let script = ScriptSource::Inline(js_lines.join("\n"));

        let item = serde_json::json!({
            "content": "[{{date}} {{time:HH:mm}} {{week}}] {{text:trim}} | {{date:+1d}} | {{date:-1d}} | {{uuid:short}} | {{rand:6}} | \\{{time}} | \\\\{{time}} | \\\\\\{{time}} | {{unknown}}"
        });
        let options = HashMap::new();
        let inv = Invocation {
            item: Some(&item),
            ..test_inv("  {{time}}  ", "  {{time}}  ", &options)
        };
        let out = run(&script, None, None, &inv)
            .expect("Snippets script should execute")
            .expect("Snippets script should return text");

        let parts: Vec<&str> = out.split(" | ").collect();
        assert_eq!(parts.len(), 9, "unexpected output: {out}");
        assert!(
            parts[0].contains("] {{time}}"),
            "text:trim should not re-interpolate {{{{time}}}}: {out}"
        );
        assert!(parts[0].contains(" W"), "expected ISO week Wxx: {out}");
        assert_eq!(parts[1].len(), 10, "expected YYYY-MM-DD for +1d: {out}");
        assert_eq!(parts[2].len(), 10, "expected YYYY-MM-DD for -1d: {out}");
        assert_ne!(parts[1], parts[2], "+1d and -1d must differ: {out}");
        assert_eq!(parts[3].len(), 8, "expected 8-char short uuid: {out}");
        assert!(
            parts[4].len() == 6 && parts[4].chars().all(|c| c.is_ascii_digit()),
            "expected 6 random digits: {out}"
        );
        assert_eq!(parts[5], "{{time}}", "1 backslash escapes token");
        assert!(
            parts[6].starts_with('\\') && parts[6] != "\\{{time}}",
            "2 backslashes emit literal backslash + expanded token: {}",
            parts[6]
        );
        assert_eq!(
            parts[7], "\\{{time}}",
            "3 backslashes emit 1 literal backslash + literal token"
        );
        assert_eq!(parts[8], "{{unknown}}", "unknown token stays verbatim");
    }

    #[test]
    fn javascript_exposes_input_data_context_modifiers_and_show_text_options() {
        let options = HashMap::new();
        let inv = Invocation {
            html: Some("<b>Hi</b>"),
            markdown: Some("**Hi**"),
            modifiers: Modifiers {
                shift: true,
                alt: true,
                ..Default::default()
            },
            app_name: "Chrome",
            ..test_inv(
                "visit https://example.com mail a@b.co",
                "visit https://example.com mail a@b.co",
                &options,
            )
        };
        let out = run_outcome(
            &ScriptSource::Inline(
                r#"
const info = {
  urls: popclip.input.data.urls,
  emails: popclip.input.data.emails,
  html: popclip.input.html,
  md: popclip.input.markdown,
  shift: popclip.modifiers.shift,
  alt: popclip.modifiers.alt,
  app: popclip.context.appName,
  fmt: popclip.context.hasFormatting
};
popclip.showText(JSON.stringify(info), { style: "large", preview: true });
"#
                .into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
        assert!(out.explicit_show);
        assert!(out.show_large);
        assert!(out.show_preview);
        let parsed: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
        assert_eq!(parsed["urls"][0], "https://example.com");
        assert_eq!(parsed["emails"][0], "a@b.co");
        assert_eq!(parsed["html"], "<b>Hi</b>");
        assert_eq!(parsed["md"], "**Hi**");
        assert_eq!(parsed["shift"], true);
        assert_eq!(parsed["alt"], true);
        assert_eq!(parsed["app"], "Chrome");
        assert_eq!(parsed["fmt"], true);
    }

    #[test]
    fn javascript_cooperative_cancel_and_xhr_shim_work() {
        let options = HashMap::new();
        let inv = test_inv("hi", "hi", &options);
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let res = crate::with_cancel(flag, || {
            run_outcome(
                &ScriptSource::Inline("while (true) {}".into()),
                None,
                None,
                &inv,
            )
        });
        assert!(matches!(res, Err(ExecError::Cancelled)));

        let out = run_outcome(
            &ScriptSource::Inline(
                r#"
const xhr = new XMLHttpRequest();
const states = [];
xhr.onreadystatechange = () => states.push(xhr.readyState);
xhr.open("POST", "https://example.invalid");
xhr.setRequestHeader("X-Test", "1");
xhr.abort();
xhr.send("body");
return JSON.stringify({ states, readyState: xhr.readyState, hasGlobal: typeof XMLHttpRequest === "function", hasOpenHtml: typeof mioclip.openHtml === "function" });
"#
                .into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
        assert_eq!(parsed["states"], serde_json::json!([1]));
        assert_eq!(parsed["readyState"], 4);
        assert_eq!(parsed["hasGlobal"], true);
        assert_eq!(parsed["hasOpenHtml"], true);
    }

    #[test]
    fn javascript_show_settings_bare_failure_and_preview_pastable() {
        let options = HashMap::new();
        let inv = Invocation {
            can_paste: true,
            ..test_inv("hello", "hello", &options)
        };
        let make_action = |src: &str| mioclip_ext::CompiledAction {
            identifier: None,
            title: "Test".into(),
            icon: None,
            kind: mioclip_ext::runtime::CompiledKind::JavaScript {
                source: ScriptSource::Inline(src.into()),
            },
            matcher: mioclip_ext::Matcher::default(),
            before: None,
            after: None,
            restore_pasteboard: false,
            stay_visible: false,
            capture_html: false,
            from_option: None,
            icon_field: None,
            title_field: None,
            submenu_option: None,
            auto_unwrap: true,
            base: None,
            submenu: Vec::new(),
        };

        assert_eq!(
            crate::run(&make_action("popclip.showSettings();"), &inv).unwrap(),
            crate::Effect::ShowSettings
        );
        assert_eq!(
            crate::run(&make_action("popclip.showFailure();"), &inv).unwrap(),
            crate::Effect::ShowStatus { ok: false }
        );
        assert_eq!(
            crate::run(
                &make_action(r#"popclip.showText("hello", { preview: true });"#),
                &inv
            )
            .unwrap(),
            crate::Effect::ShowResult {
                text: "hello".into(),
                pastable: true,
                large: false,
                preview: true,
                window: Default::default(),
            }
        );
    }

    #[test]
    fn javascript_sequential_sleeps_are_relative_to_call_time() {
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let code =
            ScriptSource::Inline("mioclip.sleep(45); mioclip.sleep(45); return 'ok';".into());
        let start = Instant::now();
        let res = run(&code, None, None, &inv).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(res, Some("ok".into()));
        assert!(
            elapsed >= Duration::from_millis(75),
            "expected sequential sleeps to wait >= 75ms, got {elapsed:?}"
        );
    }

    #[test]
    fn javascript_exposes_open_path_context_metadata_and_run_cwd() {
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let temp = std::env::temp_dir();
        let temp_json = serde_json::to_string(&temp.to_string_lossy().into_owned()).unwrap();
        let (pwd_cmd, pwd_args) = if cfg!(windows) {
            ("cmd", r#"["/c", "cd"]"#)
        } else {
            ("/bin/pwd", "[]")
        };
        let code = ScriptSource::Inline(format!(
            r#"const runRes = mioclip.run("{pwd_cmd}", {pwd_args}, {{ cwd: {temp_json} }});
            return JSON.stringify({{
                hasOpenPath: typeof mioclip.openPath === "function" && typeof popclip.openPath === "function",
                hasRevealFn: typeof mioclip.revealInFolder !== "undefined",
                missingOpen: mioclip.openPath("C:\\this\\does\\not\\exist\\mioclip.bin"),
                missingReveal: mioclip.openPath("C:\\this\\does\\not\\exist\\mioclip.bin", {{ reveal: true }}),
                platform: mioclip.context.platform,
                hasLanguage: typeof mioclip.context.language === "string",
                appVersion: mioclip.context.appVersion,
                runCode: runRes.code,
                runCwd: runRes.stdout.trim()
            }});"#
        ));
        let res = run(&code, None, None, &inv).unwrap().unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&res).unwrap();
        assert_eq!(parsed["hasOpenPath"], true);
        assert_eq!(parsed["hasRevealFn"], false);
        assert_eq!(parsed["missingOpen"], false);
        assert_eq!(parsed["missingReveal"], false);
        assert_eq!(parsed["platform"], current_platform());
        assert_eq!(parsed["hasLanguage"], true);
        assert!(!parsed["appVersion"].as_str().unwrap().is_empty());
        assert_eq!(parsed["runCode"], 0);
        let canon_expected = std::fs::canonicalize(&temp).unwrap_or_else(|_| temp.clone());
        let actual_raw = parsed["runCwd"].as_str().unwrap();
        let canon_actual = std::fs::canonicalize(std::path::Path::new(actual_raw))
            .unwrap_or_else(|_| std::path::PathBuf::from(actual_raw));
        let expected_dir = canon_expected
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        let actual_dir = canon_actual
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        assert_eq!(actual_dir, expected_dir);
    }

    #[test]
    fn javascript_streaming_fetch_preserves_split_utf8_and_emits_live_show() {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let phrase = "你好世界";
                let bytes = phrase.as_bytes();
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                );
                stream.write_all(header.as_bytes()).unwrap();
                // Split inside the first 3-byte Chinese character.
                stream.write_all(&bytes[..2]).unwrap();
                stream.flush().unwrap();
                std::thread::sleep(Duration::from_millis(15));
                stream.write_all(&bytes[2..]).unwrap();
                stream.flush().unwrap();
            }
        });

        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let updates = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let u_cb = Arc::clone(&updates);
        let cb: crate::LiveShowCallback = Arc::new(move |text, _, _, _, _| {
            u_cb.lock().unwrap().push(text);
        });
        let code = ScriptSource::Inline(format!(
            r#"let acc = "";
            const res = await mioclip.fetch("http://{addr}/stream", {{
                onChunk: (chunk) => {{
                    acc += chunk;
                    mioclip.showText(acc, {{ preview: true }});
                }}
            }});
            return res.text();"#
        ));
        let full = crate::with_live_show(cb, || run(&code, None, None, &inv).unwrap()).unwrap();
        assert_eq!(full, "你好世界");
        assert!(
            updates.lock().unwrap().last().map(String::as_str) == Some("你好世界"),
            "updates: {:?}",
            *updates.lock().unwrap()
        );

        let abort_code = ScriptSource::Inline(format!(
            r#"let calls = 0;
            mioclip.fetch("http://{addr}/stream", {{
                onChunk: () => {{ calls += 1; return false; }}
            }});
            return String(calls);"#
        ));
        let calls = run(&abort_code, None, None, &inv).unwrap().unwrap();
        assert_eq!(calls, "1");
        server.join().unwrap();
    }

    #[test]
    fn javascript_fs_and_storage_round_trip() {
        let root = std::env::temp_dir().join(format!("mioclip_js_fs_st_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let note = root.join("notes").join("today.md");
        let note_json = serde_json::to_string(&note.to_string_lossy().into_owned()).unwrap();
        let storage_dir = root.join("storage");
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);

        let write_code = ScriptSource::Inline(format!(
            r#"mioclip.fs.writeText({note_json}, "A\n");
            mioclip.fs.appendText({note_json}, "中文\n");
            mioclip.storage.set("tok", {{ access: "xyz" }}, {{ ttl: 60 }});
            return JSON.stringify({{
                exists: mioclip.fs.exists({note_json}),
                content: mioclip.fs.readText({note_json}),
                hasPrimary: typeof mioclip.modifiers.primary === "boolean"
            }});"#
        ));
        let r1 = crate::with_storage_scope(Some(storage_dir.clone()), "ext.demo".into(), || {
            run(&write_code, None, Some("ext.demo"), &inv).unwrap()
        })
        .unwrap();
        let v1: serde_json::Value = serde_json::from_str(&r1).unwrap();
        assert_eq!(v1["exists"], true);
        assert_eq!(v1["content"], "A\n中文\n");
        assert_eq!(v1["hasPrimary"], true);

        let read_code = ScriptSource::Inline(
            r#"const tok = mioclip.storage.get("tok");
            const removed = mioclip.storage.remove("tok");
            const after = mioclip.storage.get("tok");
            return JSON.stringify({ tok, removed, after });"#
                .into(),
        );
        let r2 = crate::with_storage_scope(Some(storage_dir), "ext.demo".into(), || {
            run(&read_code, None, Some("ext.demo"), &inv).unwrap()
        })
        .unwrap();
        let v2: serde_json::Value = serde_json::from_str(&r2).unwrap();
        assert_eq!(v2["tok"]["access"], "xyz");
        assert_eq!(v2["removed"], true);
        assert!(v2["after"].is_null());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn javascript_storage_sync_nested_json_and_isolation() {
        let root = std::env::temp_dir().join(format!("mioclip_js_sync_st_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let local_dir = root.join("local-storage");
        let sync_dir = root.join("sync-storage");
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);

        let write_code = ScriptSource::Inline(
            r#"
            mioclip.storage.set("tok", { access: "local-only" });
            mioclip.storage.sync.set({
                prefs: { defaultTarget: "zh-CN", nested: { enabled: true } },
                vocab: [{ word: "ephemeral", tags: ["GRE"] }]
            });
            popclip.storage.sync.set("extra", [1, 2, 3]);
            return "ok";
            "#
            .into(),
        );
        let r1 = crate::with_extension_scope(
            Some(local_dir.clone()),
            Some(sync_dir.clone()),
            None,
            "com.demo.sync".into(),
            || run(&write_code, None, Some("com.demo.sync"), &inv).unwrap(),
        )
        .unwrap();
        assert_eq!(r1, "ok");

        let read_code = ScriptSource::Inline(
            r#"
            const localTok = mioclip.storage.get("tok");
            const syncTok = mioclip.storage.sync.get("tok");
            const allSync = mioclip.storage.sync.get();
            const keys = mioclip.storage.sync.keys();
            const removed = mioclip.storage.sync.remove("extra");
            const afterKeys = popclip.storage.sync.keys();
            mioclip.storage.sync.clear();
            const emptyAll = mioclip.storage.sync.get();
            return JSON.stringify({ localTok, syncTok, allSync, keys, removed, afterKeys, emptyAll });
            "#
            .into(),
        );
        let r2 = crate::with_extension_scope(
            Some(local_dir),
            Some(sync_dir),
            None,
            "com.demo.sync".into(),
            || run(&read_code, None, Some("com.demo.sync"), &inv).unwrap(),
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&r2).unwrap();
        assert_eq!(v["localTok"]["access"], "local-only");
        assert!(v["syncTok"].is_null());
        assert_eq!(v["allSync"]["prefs"]["defaultTarget"], "zh-CN");
        assert_eq!(v["allSync"]["vocab"][0]["word"], "ephemeral");
        assert_eq!(v["allSync"]["extra"], serde_json::json!([1, 2, 3]));
        assert_eq!(v["keys"], serde_json::json!(["extra", "prefs", "vocab"]));
        assert_eq!(v["removed"], true);
        assert_eq!(v["afterKeys"], serde_json::json!(["prefs", "vocab"]));
        assert_eq!(v["emptyAll"], serde_json::json!({}));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn javascript_extension_dir_and_lazy_data_dir() {
        let root = std::env::temp_dir().join(format!("mioclip_js_dirs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ext_base = root.join("Demo.mioclipext");
        let data_root = root.join("local-data");
        let expected_data_dir = crate::storage::extension_data_dir(&data_root, "com.example.demo");
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);

        // 1. Not reading dataDir must NOT create it on disk.
        let idle_code = ScriptSource::Inline("return mioclip.context.extensionDir;".into());
        let ext_dir_out = crate::with_extension_scope(
            None,
            None,
            Some(data_root.clone()),
            "com.example.demo".into(),
            || run(&idle_code, Some(&ext_base), Some("com.example.demo"), &inv).unwrap(),
        )
        .unwrap();
        assert_eq!(ext_dir_out, ext_base.to_string_lossy().into_owned());
        assert!(!expected_data_dir.exists());

        // 2. Reading dataDir lazily creates the unique directory and allows fs writes inside it.
        let access_code = ScriptSource::Inline(
            r#"const d = mioclip.context.dataDir;
            const d2 = popclip.context.dataDir;
            mioclip.fs.writeText(d + "/cache.txt", "ok");
            return JSON.stringify({ d, d2, exists: mioclip.fs.exists(d + "/cache.txt") });"#
                .into(),
        );
        let out = crate::with_extension_scope(
            None,
            None,
            Some(data_root),
            "com.example.demo".into(),
            || {
                run(
                    &access_code,
                    Some(&ext_base),
                    Some("com.example.demo"),
                    &inv,
                )
                .unwrap()
            },
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["d"], expected_data_dir.to_string_lossy().into_owned());
        assert_eq!(v["d2"], v["d"]);
        assert_eq!(v["exists"], true);
        assert!(expected_data_dir.is_dir());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn javascript_show_image_supports_svg_and_rejects_invalid() {
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let code = ScriptSource::Inline(
            r##"const ok = mioclip.showImage('<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="#000"/></svg>', { caption: 'QR', width: 240 });
            const bad = mioclip.showImage('<svg><script>alert(1)</script></svg>');
            return JSON.stringify({ ok, bad });"##
                .into(),
        );
        let out = run_outcome(&code, None, None, &inv).unwrap();
        let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["bad"], false);
        let img = out.show_image.expect("show_image populated");
        assert!(img.svg.is_some());
        assert!(img.data_uri.is_none());
        assert_eq!(img.caption, "QR");
        assert_eq!((img.width, img.height), (240, 240));
    }

    #[test]
    fn new_catalog_extensions_run_cleanly_in_quickjs() {
        let ext_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../mioclip-extensions/extensions");
        if !ext_root.is_dir() {
            return;
        }

        let load_actions = |folder: &str| {
            let dir = ext_root.join(folder);
            let loaded = mioclip_ext::config::load_package(&dir).unwrap();
            let built = mioclip_ext::model::Extension::from_value(&loaded.value).unwrap();
            let compiled = mioclip_ext::compile_extension_in(&built.extension, Some(&dir)).unwrap();
            let mut flat = Vec::new();
            for act in compiled.actions {
                match act.kind {
                    mioclip_ext::CompiledKind::Submenu { items } => {
                        for item in items {
                            if !matches!(item.kind, mioclip_ext::CompiledKind::Separator) {
                                flat.push(item);
                            }
                        }
                    }
                    _ => flat.push(act),
                }
            }
            (dir, flat)
        };

        let run_js = |dir: &std::path::Path,
                      act: &mioclip_ext::CompiledAction,
                      text: &str,
                      opts: &[(&str, &str)]| {
            let mioclip_ext::CompiledKind::JavaScript { source } = &act.kind else {
                panic!("expected JavaScript action for {}", act.title);
            };
            let mut map = HashMap::new();
            for (k, v) in opts {
                map.insert((*k).to_owned(), (*v).to_owned());
            }
            let inv = test_inv(text, text, &map);
            run_outcome(source, Some(dir), act.identifier.as_deref(), &inv)
                .unwrap_or_else(|e| panic!("{} failed: {e}", act.title))
        };

        // 1. PanguSpacing
        let (dir, acts) = load_actions("PanguSpacing.mioclipext");
        assert_eq!(
            run_js(
                &dir,
                &acts[0],
                "使用MioClip在Windows11上运行`fooBar`和https://example.com/a中文",
                &[("normalize_punctuation", "0")],
            )
            .text
            .as_deref(),
            Some("使用 MioClip 在 Windows11 上运行 `fooBar` 和 https://example.com/a 中文")
        );
        assert_eq!(
            run_js(
                &dir,
                &acts[0],
                "你好,世界!",
                &[("normalize_punctuation", "1")]
            )
            .text
            .as_deref(),
            Some("你好，世界！")
        );

        // 2. QuickGenerators (UUID, NanoID, password, ISO, Unix)
        let (dir, acts) = load_actions("QuickGenerators.mioclipext");
        let uuid = run_js(&dir, &acts[0], "", &[]).text.unwrap();
        assert_eq!(uuid.len(), 36);
        assert_eq!(uuid.chars().nth(14), Some('4'));
        assert_eq!(run_js(&dir, &acts[1], "", &[]).text.unwrap().len(), 21);
        assert_eq!(
            run_js(&dir, &acts[2], "", &[("password_length", "20")])
                .text
                .unwrap()
                .len(),
            20
        );
        let iso = run_js(&dir, &acts[3], "", &[]).text.unwrap();
        assert!(iso.ends_with('Z') && iso.contains('T'));
        let unix = run_js(&dir, &acts[4], "", &[]).text.unwrap();
        assert!(unix.parse::<u64>().unwrap() > 1_700_000_000);

        // 3. TableToMarkdown
        let (dir, acts) = load_actions("TableToMarkdown.mioclipext");
        assert_eq!(
            run_js(
                &dir,
                &acts[0],
                "Name\tScore\nAlice\t100",
                &[("alignment", "left")]
            )
            .text
            .as_deref(),
            Some("| Name | Score |\n| --- | --- |\n| Alice | 100 |")
        );
        assert_eq!(
            run_js(
                &dir,
                &acts[0],
                "\"A, B\",C|D\n1,2",
                &[("alignment", "center")],
            )
            .text
            .as_deref(),
            Some("| A, B | C\\|D |\n| :---: | :---: |\n| 1 | 2 |")
        );
        assert_eq!(
            run_js(
                &dir,
                &acts[0],
                "K,V\na,\"x\"\"y\"",
                &[("alignment", "right")]
            )
            .text
            .as_deref(),
            Some("| K | V |\n| ---: | ---: |\n| a | x\"y |")
        );

        // 4. MakeLink (URL-selected path works regardless of clipboard contents/lock)
        let (dir, acts) = load_actions("MakeLink.mioclipext");
        let md = run_js(
            &dir,
            &acts[0],
            "https://mioclip.github.io",
            &[("format", "markdown")],
        )
        .text
        .unwrap();
        assert!(md.ends_with("](https://mioclip.github.io)") && md.starts_with('['));
        let html = run_js(
            &dir,
            &acts[0],
            "https://mioclip.github.io",
            &[("format", "html")],
        )
        .text
        .unwrap();
        assert!(
            html.starts_with(r#"<a href="https://mioclip.github.io">"#) && html.ends_with("</a>")
        );

        // 5. PreviewImage
        let (dir, acts) = load_actions("PreviewImage.mioclipext");
        let svg_out = run_js(
            &dir,
            &acts[1],
            r##"<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="#000"/></svg>"##,
            &[],
        );
        assert!(svg_out.show_image.and_then(|i| i.svg).is_some());
        let uri_out = run_js(
            &dir,
            &acts[2],
            "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
            &[],
        );
        assert!(uri_out.show_image.and_then(|i| i.data_uri).is_some());

        // 6. Barcode
        let (dir, acts) = load_actions("Barcode.mioclipext");
        let b128 = run_js(&dir, &acts[0], "MIOCLIP-123", &[])
            .show_image
            .unwrap();
        assert!(b128.svg.as_deref().unwrap().contains("<rect"));
        assert!(b128.caption.contains("Code 128"));
        let bean = run_js(&dir, &acts[0], "690123456789", &[])
            .show_image
            .unwrap();
        assert!(bean.svg.as_deref().unwrap().contains("<rect"));
        assert!(bean.caption.contains("EAN-13 · 6901234567892"));

        // 7. CronExplain
        let (dir, acts) = load_actions("CronExplain.mioclipext");
        let c1 = run_js(&dir, &acts[0], "0 9 * * 1-5", &[]);
        assert!(c1.explicit_show && c1.show_preview);
        assert!(c1.text.as_deref().unwrap().contains("09:00"));
        let c2 = run_js(&dir, &acts[0], "@daily", &[]);
        assert!(c2.text.as_deref().unwrap().contains("0 0 * * *"));

        // 8. JSONConvert
        let (dir, acts) = load_actions("JSONConvert.mioclipext");
        let ts = run_js(
            &dir,
            &acts[0],
            r#"{"id":1,"name":"Mio"}"#,
            &[("outputMode", "preview"), ("rootName", "User")],
        );
        assert!(
            ts.text
                .as_deref()
                .unwrap()
                .contains("export interface User")
        );
        let yml = run_js(
            &dir,
            &acts[1],
            r#"{"name":"Mio","tags":["rust","nsh"]}"#,
            &[("outputMode", "preview")],
        );
        assert!(yml.text.as_deref().unwrap().contains("name: Mio"));
        let js = run_js(
            &dir,
            &acts[2],
            "name: Mio\ncount: 3\nok: true\n",
            &[("outputMode", "preview")],
        );
        assert!(js.text.as_deref().unwrap().contains("\"count\": 3"));
    }

    #[test]
    fn show_card_patch_card_and_concurrent_fetch_all_work() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 512];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.contains("/b") { "beta" } else { "alpha" };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let script = format!(
            r#"
const ui = mioclip.ui;
mioclip.showUI({{
  title: "Multi",
  frameless: true,
  header: ui.row([
    ui.select("to", "zh-CN", [{{ label: "中文", value: "zh-CN" }}]),
    ui.toggle("speak", true)
  ]),
  blocks: [
    ui.group("a", "A", {{ status: "loading" }}, []),
    ui.group("b", "B", {{ status: "loading" }}, []),
    ui.tabs("mode", "dict", [
      {{ id: "dict", label: "Dict", children: [ui.listItem({{ id: "li1", title: "Hello", subtitle: "Sub", trailing: "1x", copy: "Hello" }})] }},
      {{ id: "ai", label: "AI", children: [ui.spacer({{ id: "sp", hidden: true }})] }}
    ])
  ]
}});
const seen = [];
const all = mioclip.fetchAll([
  {{ url: "http://{addr}/a" }},
  {{ url: "http://{addr}/b" }}
], (idx, res) => {{
  seen.push(idx + ":" + res.text());
  mioclip.patchUI(idx === 0 ? "a" : "b", {{
    status: "ok",
    children: [ui.markdown("**" + res.text() + "**")]
  }});
}});
return seen.length + "|" + all.map(r => r.text()).join(",");
"#
        );
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let ev_cb = std::sync::Arc::clone(&events);
        let opts = HashMap::new();
        let inv = test_inv("hello", "hello", &opts);
        let out = crate::with_live_card(
            std::sync::Arc::new(move |u, _ign| ev_cb.lock().unwrap().push(u)),
            || run_outcome(&ScriptSource::Inline(script), None, None, &inv).expect("card script"),
        );
        server.join().unwrap();
        assert_eq!(out.text.as_deref(), Some("2|alpha,beta"));
        // Single-authority commit: when live channel is active, no duplicate Effect::ShowCard snapshot.
        assert!(out.show_card.is_none());
        let evs = events.lock().unwrap();
        assert_eq!(evs.len(), 3); // 1 replace + 2 atomic mixed patches
        assert!(matches!(evs[0], crate::ui::UiUpdate::Replace { .. }));
        assert!(matches!(evs[1], crate::ui::UiUpdate::Batch { .. }));
        assert!(matches!(evs[2], crate::ui::UiUpdate::Batch { .. }));
        // Verify offline run populates show_card via the same pure-Rust UiModel.
        let offline = run_outcome(
            &ScriptSource::Inline(
                r#"
const ui = mioclip.ui;
mioclip.showUI({ title: "Offline", frameless: true, blocks: [ui.group("a", "A", { status: "loading" }, []), ui.tabs("mode", "dict", [{ id: "dict", label: "Dict", children: [] }])] });
mioclip.patchUI("a", { status: "ok", children: [ui.markdown("**ok**")] });
"#
                .into(),
            ),
            None,
            None,
            &inv,
        )
        .expect("offline card script");
        let doc = offline.show_card.expect("offline show_card doc");
        assert!(doc.frameless);
        assert_eq!(doc.blocks.len(), 2);
        assert!(matches!(doc.blocks[0], crate::card::CardNode::Group { .. }));
        assert!(matches!(doc.blocks[1], crate::card::CardNode::Tabs { .. }));
    }

    #[test]
    fn show_text_image_and_card_forward_window_opts() {
        let opts = HashMap::new();
        let inv = test_inv("hello", "hello", &opts);

        let txt = run_outcome(
            &ScriptSource::Inline(
                r#"mioclip.showText("detached note", { preview: true, window: { closeOnBlur: false, showCopy: false } });"#.into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
        assert!(txt.explicit_show && txt.show_preview);
        assert!(txt.show_window.is_movable());
        assert!(!txt.show_window.is_close_on_blur());
        assert!(!txt.show_window.is_always_on_top());
        assert_eq!(txt.show_window.show_copy, Some(false));

        let img = run_outcome(
            &ScriptSource::Inline(
                r#"mioclip.showImage('<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>', { window: { alwaysOnTop: true, showPin: false } });"#.into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
        let img_payload = img.show_image.expect("image payload");
        assert!(img_payload.window.is_movable());
        assert!(!img_payload.window.is_close_on_blur());
        assert!(img_payload.window.is_always_on_top());
        assert_eq!(img_payload.window.show_pin, Some(false));

        let card = run_outcome(
            &ScriptSource::Inline(
                r#"mioclip.showUI({ window: { movable: true, closeOnBlur: false, alwaysOnTop: false, showCopy: false }, blocks: [] });"#.into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
        let doc = card.show_card.expect("card doc");
        assert!(doc.window.is_movable());
        assert!(!doc.window.is_close_on_blur());
        assert!(!doc.window.is_always_on_top());
        assert_eq!(doc.window.show_copy, Some(false));

        let rem_txt = run_outcome(
            &ScriptSource::Inline(
                r#"mioclip.showText("remembered", { preview: true, window: { rememberPosition: "main" } });"#.into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
        assert_eq!(rem_txt.show_window.remember_position_key(), Some("main"));

        let img_rem = run_outcome(
            &ScriptSource::Inline(
                r#"mioclip.showImage('<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>', { window: { rememberPosition: true } });"#.into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
        let img_p = img_rem.show_image.expect("remembered image");
        assert_eq!(img_p.window.remember_position_key(), Some("default"));
    }

    #[test]
    fn fetch_enforces_timeout_on_stalled_server() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind stalled server");
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((_stream, _)) = listener.accept() {
                std::thread::sleep(Duration::from_secs(3));
            }
        });

        let opts = HashMap::new();
        let inv = test_inv("hello", "hello", &opts);
        let src = format!(
            r#"
            try {{
                await mioclip.fetch("http://{addr}/stall", {{ timeout: 150 }});
                return "unexpected-ok";
            }} catch (e) {{
                return "ERR:" + String(e);
            }}
            "#
        );
        let t0 = Instant::now();
        let out = run_outcome(&ScriptSource::Inline(src), None, None, &inv).unwrap();
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "expected prompt timeout, took {elapsed:?}"
        );
        assert!(
            out.text.as_deref().unwrap_or("").starts_with("ERR:"),
            "expected timeout error, got {:?}",
            out.text
        );
        drop(handle);
    }

    #[test]
    fn fetch_stream_enforces_idle_timeout_after_initial_chunk() {
        use std::io::Write as _;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind stream stall server");
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 1024];
                let _ = std::io::Read::read(&mut stream, &mut req);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n",
                );
                let _ = stream.flush();
                std::thread::sleep(Duration::from_secs(3));
            }
        });

        let opts = HashMap::new();
        let inv = test_inv("hello", "hello", &opts);
        let src = format!(
            r#"
            var got = "";
            try {{
                await mioclip.fetch("http://{addr}/stream", {{
                    timeout: 1500,
                    idleTimeout: 180,
                    onChunk: function(c) {{ got += c; }}
                }});
                return "unexpected-ok:" + got;
            }} catch (e) {{
                return got + "|" + String(e);
            }}
            "#
        );
        let t0 = Instant::now();
        let out = run_outcome(&ScriptSource::Inline(src), None, None, &inv).unwrap();
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "expected prompt idle timeout, took {elapsed:?}"
        );
        let text = out.text.unwrap_or_default();
        assert!(
            text.starts_with("hello|") && text.contains("Stream idle timeout"),
            "unexpected result: {text}"
        );
        drop(handle);
    }

    #[test]
    fn fetch_stream_resets_idle_timeout_on_each_chunk() {
        use std::io::Write as _;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind chunked server");
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 1024];
                let _ = std::io::Read::read(&mut stream, &mut req);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\n\r\n",
                );
                let _ = stream.flush();
                for part in ["a", "b", "c", "d"] {
                    let _ = stream.write_all(format!("1\r\n{part}\r\n").as_bytes());
                    let _ = stream.flush();
                    std::thread::sleep(Duration::from_millis(80));
                }
                let _ = stream.write_all(b"0\r\n\r\n");
                let _ = stream.flush();
            }
        });

        let opts = HashMap::new();
        let inv = test_inv("hello", "hello", &opts);
        let src = format!(
            r#"
            var got = "";
            var res = await mioclip.fetch("http://{addr}/chunks", {{
                timeout: 1500,
                idleTimeout: 200,
                onChunk: function(c) {{ got += c; }}
            }});
            return got + ":" + res.status;
            "#
        );
        let out = run_outcome(&ScriptSource::Inline(src), None, None, &inv).unwrap();
        assert_eq!(out.text.as_deref(), Some("abcd:200"));
        handle.join().unwrap();
    }

    #[test]
    fn fetch_stream_honors_cancel_promptly() {
        use std::net::TcpListener;
        use std::sync::atomic::AtomicBool;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind cancel server");
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((_stream, _)) = listener.accept() {
                std::thread::sleep(Duration::from_secs(3));
            }
        });

        let flag = Arc::new(AtomicBool::new(false));
        let flag_flip = Arc::clone(&flag);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            flag_flip.store(true, Ordering::Release);
        });

        let opts = HashMap::new();
        let inv = test_inv("hello", "hello", &opts);
        let src = format!(
            r#"await mioclip.fetch("http://{addr}/cancel", {{ timeout: 5000, onChunk: function() {{}} }});"#
        );
        let t0 = Instant::now();
        let err = crate::with_cancel(flag, || {
            run_outcome(&ScriptSource::Inline(src), None, None, &inv)
        })
        .err()
        .expect("expected Cancelled error");
        let elapsed = t0.elapsed();
        assert!(
            matches!(err, ExecError::Cancelled),
            "expected Cancelled, got {err:?}"
        );
        assert!(
            elapsed < Duration::from_secs(1),
            "expected prompt cancel, took {elapsed:?}"
        );
        drop(handle);
    }

    #[test]
    fn js_console_log_enforces_per_run_quota_against_flood() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let log_path = std::env::temp_dir()
            .join(format!("mioclip_js_quota_{nanos}"))
            .join("diagnostic.log");
        mioclip_core::diag_log::init_for_path(log_path.clone());
        mioclip_core::diag_log::set_verbose(true);

        let opts = HashMap::new();
        let inv = test_inv("hello", "hello", &opts);
        let src = r#"
            for (var i = 0; i < 300; i++) {
                console.log("loop-msg-" + i);
            }
            return "done";
        "#;
        let out = run_outcome(
            &ScriptSource::Inline(src.into()),
            None,
            Some("flood.ext"),
            &inv,
        )
        .unwrap();
        assert_eq!(out.text.as_deref(), Some("done"));
        mioclip_core::diag_log::flush_log_file(&log_path);
        mioclip_core::diag_log::set_verbose(false);

        let content = std::fs::read_to_string(&log_path).unwrap();
        assert!(content.contains("console log quota exceeded for this run"));
        let logged = content.matches("loop-msg-").count();
        assert!(
            logged <= MAX_JS_LOG_ENTRIES_PER_RUN,
            "expected <= {MAX_JS_LOG_ENTRIES_PER_RUN} logged lines, got {logged}"
        );
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
    }

    #[test]
    fn ui_engine_v2_js_apis_batch_state_toast_progress_and_view_stack() {
        let opts = HashMap::new();
        let inv = test_inv("hello", "hello", &opts);
        let script = r#"
const ui = mioclip.ui;
mioclip.showUI({
  title: "Engine V2",
  state: { turn: 0 },
  blocks: [
    ui.col([], { id: "chat" }),
    ui.input("prompt", "hi"),
    ui.progress(0.25, { id: "prog", label: "25%" })
  ]
});
// Atomic failure rolls back prompt + turn.
const failAccepted = mioclip.patchUI([
  { op: "patchNode", id: "prompt", patch: { value: "" } },
  { op: "setState", value: { turn: 1 }, merge: true },
  { op: "patchNode", id: "missing", patch: { text: "boom" } }
]);
// BestEffort skips missing op and commits valid ones.
const beAccepted = mioclip.patchUI([
  { op: "appendChildren", id: "chat", children: [ui.text("msg1", { id: "m1" })] },
  { op: "patchNode", id: "missing", patch: { text: "skip" } },
  { op: "patchNode", id: "prog", patch: { value: null } }
], { mode: "bestEffort" });
const stOk = mioclip.setUIState({ turn: 2, tag: "ok" });
const toastOk = mioclip.toast("已保存", "success", 1200);
const pushOk = mioclip.pushUI({ title: "Detail", blocks: [ui.text("subpage")] });
const popOk = mioclip.popUI();
return [failAccepted, beAccepted, stOk, toastOk, pushOk, popOk].join(",");
"#;
        // Offline mode: executes directly through pure-Rust UiModel.
        let offline = run_outcome(&ScriptSource::Inline(script.into()), None, None, &inv).unwrap();
        assert_eq!(
            offline.text.as_deref(),
            Some("false,true,true,true,true,true")
        );
        let doc = offline.show_card.expect("offline show_card");
        assert_eq!(doc.state["turn"], 2);
        assert_eq!(doc.state["tag"], "ok");
        // Prompt was NOT cleared by the failed atomic batch!
        let crate::ui::CardNode::Input { value, .. } = &doc.blocks[1] else {
            panic!("expected input");
        };
        assert_eq!(value, "hi");
        // Progress value was cleared to None (indeterminate) by bestEffort patch.
        let crate::ui::CardNode::Progress { value: pv, .. } = &doc.blocks[2] else {
            panic!("expected progress");
        };
        assert_eq!(*pv, None);

        // Online live mode: emits strictly via live channel with NO duplicate show_card snapshot.
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_cb = std::sync::Arc::clone(&seen);
        let live = crate::with_live_card(
            std::sync::Arc::new(move |u, _ign| seen_cb.lock().unwrap().push(u)),
            || run_outcome(&ScriptSource::Inline(script.into()), None, None, &inv).unwrap(),
        );
        assert!(live.show_card.is_none());
        let evs = seen.lock().unwrap();
        assert_eq!(evs.len(), 7); // showUI + 2 batches + setState + toast + pushUI + popUI
        assert!(matches!(evs[0], crate::ui::UiUpdate::Replace { .. }));
        assert!(matches!(evs[4], crate::ui::UiUpdate::Batch { .. }));
    }

    #[test]
    fn javascript_download_caches_binary_image_and_enforces_limits() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        // Valid 1x1 transparent PNG (67 bytes).
        const PNG_1X1: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let img_hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&img_hits);
        let server = std::thread::spawn(move || {
            for _ in 0..3 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                if first_line.starts_with("GET /img.png ") {
                    hits_srv.fetch_add(1, Ordering::SeqCst);
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        PNG_1X1.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(PNG_1X1);
                } else if first_line.starts_with("GET /missing ") {
                    let body = b"not found";
                    let hdr = format!(
                        "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(body);
                } else if first_line.starts_with("GET /big.bin ") {
                    let body = vec![0u8; 2048];
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&body);
                }
                let _ = stream.flush();
            }
        });

        let root = std::env::temp_dir().join(format!("mioclip_js_dl_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_root = root.join("local-data");
        let base_url = format!("http://127.0.0.1:{}", addr.port());
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let script = format!(
            r#"const dir = mioclip.context.dataDir;
            const imgPath = dir + "/a.png";
            const r1 = await mioclip.download("{base_url}/img.png", imgPath, {{ overwrite: false }});
            const r2 = await mioclip.download("{base_url}/img.png", imgPath, {{ overwrite: false }});
            const rMiss = await mioclip.download("{base_url}/missing", dir + "/miss.png");
            let bigErr = "";
            try {{
                await mioclip.download("{base_url}/big.bin", dir + "/big.bin", {{ maxBytes: 512 }});
            }} catch (e) {{
                bigErr = String(e.message || e);
            }}
            let schemeErr = "";
            try {{
                await mioclip.download("file:///etc/passwd", dir + "/bad.txt");
            }} catch (e) {{
                schemeErr = String(e.message || e);
            }}
            mioclip.showUI({{ blocks: [mioclip.ui.image(r1.path)] }});
            return JSON.stringify({{ r1, r2, rMiss, bigErr, schemeErr }});"#
        );

        let outcome = crate::with_extension_scope(
            None,
            None,
            Some(data_root.clone()),
            "com.example.dl".into(),
            || run_outcome(&ScriptSource::Inline(script), None, None, &inv).unwrap(),
        );
        let _ = server.join();

        let v: serde_json::Value = serde_json::from_str(outcome.text.as_deref().unwrap()).unwrap();
        assert_eq!(v["r1"]["ok"], true);
        assert_eq!(v["r1"]["status"], 200);
        assert_eq!(v["r1"]["cached"], false);
        assert_eq!(v["r1"]["contentType"], "image/png");
        assert_eq!(v["r1"]["bytes"], PNG_1X1.len() as u64);

        assert_eq!(v["r2"]["ok"], true);
        assert_eq!(v["r2"]["status"], 0);
        assert_eq!(v["r2"]["cached"], true);
        assert_eq!(v["r2"]["bytes"], PNG_1X1.len() as u64);
        assert_eq!(
            img_hits.load(Ordering::SeqCst),
            1,
            "second download with overwrite: false must hit local cache"
        );

        let saved_path = v["r1"]["path"].as_str().unwrap();
        assert_eq!(std::fs::read(saved_path).unwrap(), PNG_1X1);

        assert_eq!(v["rMiss"]["ok"], false);
        assert_eq!(v["rMiss"]["status"], 404);
        assert_eq!(v["rMiss"]["bytes"], 0);

        assert!(v["bigErr"].as_str().unwrap().contains("exceeds"));
        assert!(v["schemeErr"].as_str().unwrap().contains("http"));

        let ext_dir = crate::storage::extension_data_dir(&data_root, "com.example.dl");
        assert!(!ext_dir.join("miss.png").exists());
        assert!(!ext_dir.join("big.bin").exists());
        let leftovers: Vec<_> = std::fs::read_dir(&ext_dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".mioclip-dl-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "no leftover temp download files allowed"
        );

        let card = outcome.show_card.expect("expected ShowCard");
        assert!(matches!(
            &card.blocks[0],
            crate::ui::CardNode::Image {
                file_path: Some(_),
                ..
            }
        ));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn javascript_download_all_concurrent_pool_and_cache() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        const PNG_1X1: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let img_hits = Arc::new(AtomicUsize::new(0));
        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&img_hits);
        let cur_srv = Arc::clone(&in_flight);
        let max_srv = Arc::clone(&max_in_flight);

        let server = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..5 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let hits_w = Arc::clone(&hits_srv);
                let cur_w = Arc::clone(&cur_srv);
                let max_w = Arc::clone(&max_srv);
                workers.push(std::thread::spawn(move || {
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    if first_line.starts_with("GET /img/") {
                        hits_w.fetch_add(1, Ordering::SeqCst);
                        let now = cur_w.fetch_add(1, Ordering::SeqCst) + 1;
                        max_w.fetch_max(now, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(60));
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            PNG_1X1.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(PNG_1X1);
                        let _ = stream.flush();
                        cur_w.fetch_sub(1, Ordering::SeqCst);
                    } else {
                        let body = b"missing";
                        let hdr = format!(
                            "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(body);
                        let _ = stream.flush();
                    }
                }));
            }
            for w in workers {
                let _ = w.join();
            }
        });

        let root = std::env::temp_dir().join(format!("mioclip_js_dl_all_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_root = root.join("local-data");
        let base_url = format!("http://127.0.0.1:{}", addr.port());
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let script = format!(
            r#"const dir = mioclip.context.dataDir;
            const tasks = [
                {{ url: "{base_url}/img/1.png", path: dir + "/1.png" }},
                {{ url: "{base_url}/img/2.png", path: dir + "/2.png" }},
                {{ url: "{base_url}/img/3.png", path: dir + "/3.png" }},
                {{ url: "{base_url}/img/4.png", path: dir + "/4.png" }},
                {{ url: "{base_url}/missing", path: dir + "/miss.png" }}
            ];
            const cbIdx = [];
            const first = mioclip.downloadAll(tasks, function(idx, res) {{
                cbIdx.push({{ idx, ok: res.ok, status: res.status }});
            }}, {{ concurrency: 2, overwrite: false }});
            const second = mioclip.downloadAll(tasks.slice(0, 4), {{ concurrency: 2, overwrite: false }});
            return JSON.stringify({{ cbCount: cbIdx.length, first, second }});"#
        );

        let outcome = crate::with_extension_scope(
            None,
            None,
            Some(data_root.clone()),
            "com.example.dlall".into(),
            || run_outcome(&ScriptSource::Inline(script), None, None, &inv).unwrap(),
        );
        let _ = server.join();

        let v: serde_json::Value = serde_json::from_str(outcome.text.as_deref().unwrap()).unwrap();
        assert_eq!(v["cbCount"], 5);
        assert_eq!(img_hits.load(Ordering::SeqCst), 4);
        assert!(
            max_in_flight.load(Ordering::SeqCst) <= 2,
            "concurrency cap 2 must be respected"
        );
        assert_eq!(
            max_in_flight.load(Ordering::SeqCst),
            2,
            "expected real parallel downloads (max_in_flight=2)"
        );

        let ext_dir = crate::storage::extension_data_dir(&data_root, "com.example.dlall");
        for i in 0..4 {
            assert_eq!(v["first"][i]["ok"], true);
            assert_eq!(v["first"][i]["cached"], false);
            assert_eq!(v["first"][i]["status"], 200);
            assert_eq!(
                std::fs::read(ext_dir.join(format!("{}.png", i + 1))).unwrap(),
                PNG_1X1
            );

            assert_eq!(v["second"][i]["ok"], true);
            assert_eq!(v["second"][i]["cached"], true);
            assert_eq!(v["second"][i]["status"], 0);
        }
        assert_eq!(v["first"][4]["ok"], false);
        assert_eq!(v["first"][4]["status"], 404);
        assert!(!ext_dir.join("miss.png").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn javascript_promise_all_and_race_run_fetch_download_sleep_concurrently() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        const PNG_1X1: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let cur_srv = Arc::clone(&in_flight);
        let max_srv = Arc::clone(&max_in_flight);

        let _server = std::thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let cur_w = Arc::clone(&cur_srv);
                let max_w = Arc::clone(&max_srv);
                std::thread::spawn(move || {
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    if first_line.starts_with("GET /slow ") {
                        std::thread::sleep(Duration::from_millis(1200));
                        let body = b"slow";
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(body);
                    } else if first_line.starts_with("GET /img.png ") {
                        let now = cur_w.fetch_add(1, Ordering::SeqCst) + 1;
                        max_w.fetch_max(now, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(80));
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            PNG_1X1.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(PNG_1X1);
                        cur_w.fetch_sub(1, Ordering::SeqCst);
                    } else {
                        let now = cur_w.fetch_add(1, Ordering::SeqCst) + 1;
                        max_w.fetch_max(now, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(80));
                        let body = if first_line.starts_with("GET /f1 ") {
                            b"one"
                        } else {
                            b"two"
                        };
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(body);
                        cur_w.fetch_sub(1, Ordering::SeqCst);
                    }
                    let _ = stream.flush();
                });
            }
        });

        let root = std::env::temp_dir().join(format!("mioclip_js_promise_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_root = root.join("local-data");
        let base_url = format!("http://127.0.0.1:{}", addr.port());
        let options = HashMap::new();
        let inv = test_inv("test", "test", &options);
        let script = format!(
            r#"const imgPath = mioclip.context.dataDir + "/p.png";
            const [r1, r2, dl] = await Promise.all([
                mioclip.fetch("{base_url}/f1"),
                mioclip.fetch("{base_url}/f2"),
                mioclip.download("{base_url}/img.png", imgPath, {{ overwrite: false }})
            ]);
            const raceStart = Date.now();
            const winner = await Promise.race([
                mioclip.fetch("{base_url}/slow").then(function() {{ return "slow"; }}),
                sleep(60).then(function() {{ return "timeout"; }})
            ]);
            const raceMs = Date.now() - raceStart;
            return JSON.stringify({{
                t1: r1.text(),
                t2: r2.text(),
                dlOk: dl.ok,
                dlBytes: dl.bytes,
                winner,
                raceMs
            }});"#
        );

        let outcome = crate::with_extension_scope(
            None,
            None,
            Some(data_root.clone()),
            "com.example.promise".into(),
            || run_outcome(&ScriptSource::Inline(script), None, None, &inv).unwrap(),
        );
        let v: serde_json::Value = serde_json::from_str(outcome.text.as_deref().unwrap()).unwrap();
        assert_eq!(v["t1"], "one");
        assert_eq!(v["t2"], "two");
        assert_eq!(v["dlOk"], true);
        assert_eq!(v["dlBytes"], PNG_1X1.len() as u64);
        assert_eq!(v["winner"], "timeout");
        assert!(
            v["raceMs"].as_u64().unwrap_or(9999) < 700,
            "Promise.race should finish quickly without waiting for slow fetch, got {}ms",
            v["raceMs"]
        );
        assert!(
            max_in_flight.load(Ordering::SeqCst) >= 2,
            "expected Promise.all to execute fetch/download in parallel (max_in_flight={})",
            max_in_flight.load(Ordering::SeqCst)
        );
        let ext_dir = crate::storage::extension_data_dir(&data_root, "com.example.promise");
        assert_eq!(std::fs::read(ext_dir.join("p.png")).unwrap(), PNG_1X1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn download_enforces_extension_data_dir_quota_and_cleans_temp_file() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let body = vec![0xABu8; 48];
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });

        let root = std::env::temp_dir().join(format!("mioclip_dl_quota_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_root = root.join("data");
        let options = HashMap::new();
        let inv = test_inv("hi", "hi", &options);
        let script = format!(
            r#"
var dir = mioclip.context.dataDir;
var r1 = await mioclip.download("http://{addr}/1.bin", dir + "/1.bin");
var r2 = null;
try {{
    r2 = await mioclip.download("http://{addr}/2.bin", dir + "/2.bin");
}} catch (e) {{
    r2 = {{ ok: false, error: String(e && e.message ? e.message : e) }};
}}
return JSON.stringify({{ r1, r2 }});
"#
        );

        TEST_DATA_DIR_QUOTA_OVERRIDE.with(|c| c.set(Some(64)));
        let outcome = crate::with_extension_scope(
            None,
            None,
            Some(data_root.clone()),
            "com.example.quota".into(),
            || run_outcome(&ScriptSource::Inline(script), None, None, &inv).unwrap(),
        );
        TEST_DATA_DIR_QUOTA_OVERRIDE.with(|c| c.set(None));
        let _ = server.join();

        let v: serde_json::Value = serde_json::from_str(outcome.text.as_deref().unwrap()).unwrap();
        assert_eq!(v["r1"]["ok"], true);
        assert_eq!(v["r1"]["bytes"], 48);
        assert_eq!(v["r2"]["ok"], false);
        assert!(
            v["r2"]["error"]
                .as_str()
                .unwrap_or("")
                .contains("dataDir quota exceeded"),
            "expected quota exceeded error, got {}",
            v["r2"]
        );

        let ext_dir = crate::storage::extension_data_dir(&data_root, "com.example.quota");
        let names: Vec<String> = std::fs::read_dir(&ext_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["1.bin".to_string()]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn javascript_secret_storage_isolated_and_encrypted_and_fs_blocked() {
        let root = std::env::temp_dir().join(format!("mioclip_js_secret_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let local_root = root.join("local");
        let storage_dir = local_root.join("storage");
        let secret_dir = local_root.join("secret_storage");
        let secrets_json = local_root.join("secrets.json");
        std::fs::create_dir_all(&local_root).unwrap();
        std::fs::write(&secrets_json, r#"{"host":{"apiKey":"host-secret"}}"#).unwrap();

        let options = HashMap::new();
        let inv = test_inv("hi", "hi", &options);
        let target_a = secret_dir
            .join("com.example.a.json")
            .to_string_lossy()
            .replace('\\', "\\\\");
        let host_secrets = secrets_json.to_string_lossy().replace('\\', "\\\\");

        let write_a = format!(
            r#"
mioclip.storage.secret.set("creds", {{ token: "tok-alpha-999" }});
const got = mioclip.storage.secret.get("creds");
const keys = mioclip.storage.secret.keys();
let errReadSecret = "", errExistsSecret = "", errWriteHost = "";
try {{ mioclip.fs.readText("{target_a}"); }} catch (e) {{ errReadSecret = String(e.message || e); }}
try {{ mioclip.fs.exists("{target_a}"); }} catch (e) {{ errExistsSecret = String(e.message || e); }}
try {{ mioclip.fs.writeText("{host_secrets}", "x"); }} catch (e) {{ errWriteHost = String(e.message || e); }}
return JSON.stringify({{ got, keys, errReadSecret, errExistsSecret, errWriteHost }});
"#
        );
        let out_a = crate::with_extension_scope_full(
            Some(storage_dir.clone()),
            None,
            Some(secret_dir.clone()),
            Some(local_root.join("data")),
            "com.example.a".into(),
            || run_outcome(&ScriptSource::Inline(write_a), None, None, &inv).unwrap(),
        );
        let va: serde_json::Value = serde_json::from_str(out_a.text.as_deref().unwrap()).unwrap();
        assert_eq!(va["got"]["token"], "tok-alpha-999");
        assert_eq!(va["keys"], serde_json::json!(["creds"]));
        assert!(
            va["errReadSecret"]
                .as_str()
                .unwrap_or("")
                .contains("protected secret storage is denied")
        );
        assert!(
            va["errExistsSecret"]
                .as_str()
                .unwrap_or("")
                .contains("protected secret storage is denied")
        );
        assert!(
            va["errWriteHost"]
                .as_str()
                .unwrap_or("")
                .contains("protected secret storage is denied")
        );

        #[cfg(target_os = "windows")]
        {
            let raw = std::fs::read_to_string(secret_dir.join("com.example.a.json")).unwrap();
            assert!(!raw.contains("tok-alpha-999"));
            assert!(raw.contains(mioclip_core::secret::DPAPI_SCOPED_PREFIX));
        }

        // Extension B cannot read Extension A's secret via API or fs.
        let read_b = format!(
            r#"
const got = mioclip.storage.secret.get("creds");
let errReadA = "";
try {{ mioclip.fs.readText("{target_a}"); }} catch (e) {{ errReadA = String(e.message || e); }}
return JSON.stringify({{ got, errReadA }});
"#
        );
        let out_b = crate::with_extension_scope_full(
            Some(storage_dir),
            None,
            Some(secret_dir.clone()),
            Some(local_root.join("data")),
            "com.example.b".into(),
            || run_outcome(&ScriptSource::Inline(read_b), None, None, &inv).unwrap(),
        );
        let vb: serde_json::Value = serde_json::from_str(out_b.text.as_deref().unwrap()).unwrap();
        assert!(vb["got"].is_null());
        assert!(
            vb["errReadA"]
                .as_str()
                .unwrap_or("")
                .contains("protected secret storage is denied")
        );

        // Worker-thread download and downloadAll MUST also reject protected secret paths.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut s, _)) = listener.accept() {
                    let mut buf = [0u8; 512];
                    let _ = std::io::Read::read(&mut s, &mut buf);
                    let _ = std::io::Write::write_all(
                        &mut s,
                        b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nevil",
                    );
                }
            }
        });
        let secret_file_path = secret_dir.join("com.example.a.json");
        let before_bytes = std::fs::read(&secret_file_path).unwrap();
        let target_escaped = target_a.clone();
        let host_escaped = host_secrets.replace('\\', "/");
        let dl_script = format!(
            r#"
let errOne = "";
try {{ await mioclip.download("http://{addr}/x", "{target_escaped}", {{ overwrite: true }}); }} catch (e) {{ errOne = String(e.message || e); }}
const batch = mioclip.downloadAll([
  {{ url: "http://{addr}/y", path: "{target_escaped}", overwrite: true }},
  {{ url: "http://{addr}/z", path: "{host_escaped}", overwrite: true }}
]);
return JSON.stringify({{ errOne, b0: batch[0], b1: batch[1] }});
"#
        );
        let dl_out = crate::with_extension_scope_full(
            Some(local_root.join("storage")),
            None,
            Some(secret_dir.clone()),
            Some(local_root.join("data")),
            "com.example.a".into(),
            || run_outcome(&ScriptSource::Inline(dl_script), None, None, &inv).unwrap(),
        );
        drop(srv);
        let vd: serde_json::Value = serde_json::from_str(dl_out.text.as_deref().unwrap()).unwrap();
        assert!(
            vd["errOne"]
                .as_str()
                .unwrap_or("")
                .contains("protected secret storage is denied")
        );
        assert_eq!(vd["b0"]["ok"], false);
        assert!(
            vd["b0"]["error"]
                .as_str()
                .unwrap_or("")
                .contains("protected secret storage is denied")
        );
        assert_eq!(vd["b1"]["ok"], false);
        assert!(
            vd["b1"]["error"]
                .as_str()
                .unwrap_or("")
                .contains("protected secret storage is denied")
        );
        assert_eq!(std::fs::read(&secret_file_path).unwrap(), before_bytes);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ui_menu_helper_emits_valid_card_menu_json() {
        let opts = HashMap::new();
        let inv = test_inv("hi", "hi", &opts);
        let code = ScriptSource::Inline(
            r#"
const m1 = mioclip.ui.menu([
  { id: "a", label: "复制", copy: "hi" },
  { divider: true },
  { id: "b", label: "上拉", action: "do_b" }
], { id: "more", placement: "top" });
const m2 = mioclip.ui.menu({ id: "more2", label: "更多", items: [{ id: "c", label: "项", action: "do_c" }] });
return JSON.stringify({ blocks: [m1, m2] });
"#
            .to_owned(),
        );
        let out = run_outcome(&code, None, None, &inv).unwrap();
        let doc = crate::ui::parse_card_doc_json(out.text.as_deref().unwrap()).unwrap();
        assert_eq!(doc.blocks.len(), 2);
        assert!(matches!(doc.blocks[0], crate::ui::CardNode::Menu { .. }));
        assert!(matches!(doc.blocks[1], crate::ui::CardNode::Menu { .. }));
    }

    #[test]
    fn async_pending_task_cap_rejects_excess_without_spawning() {
        let opts = HashMap::new();
        let inv = test_inv("", "", &opts);
        let code = ScriptSource::Inline(
            r#"
const tasks = [];
for (let i = 0; i < 70; i++) {
  tasks.push(sleep(30));
}
const settled = await Promise.allSettled(tasks);
const fulfilled = settled.filter(r => r.status === "fulfilled").length;
const rejected = settled.filter(r => r.status === "rejected");
const sampleError = rejected.length > 0 ? String(rejected[0].reason.message || rejected[0].reason) : "";
return JSON.stringify({ fulfilled, rejectedCount: rejected.length, sampleError });
"#
            .to_owned(),
        );
        let out = run_outcome(&code, None, None, &inv).unwrap();
        let val: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
        assert_eq!(val["fulfilled"], 64);
        assert_eq!(val["rejectedCount"], 6);
        assert!(
            val["sampleError"]
                .as_str()
                .unwrap_or("")
                .contains("Too many pending async tasks (limit: 64)")
        );
    }
}

#[cfg(test)]
mod cross_platform_tests {
    use super::resolve_macos_spawn_command;

    #[test]
    fn macos_spawn_uses_open_for_app_bundles() {
        let (prog, args) = resolve_macos_spawn_command("/Applications/Bob.app/", &[], true);
        assert_eq!(prog, "open");
        assert_eq!(args, vec!["-a", "/Applications/Bob.app"]);

        let (prog, args) = resolve_macos_spawn_command(
            "/Applications/Demo.app",
            &["--translate".into(), "hi".into()],
            true,
        );
        assert_eq!(prog, "open");
        assert_eq!(
            args,
            vec![
                "-a",
                "/Applications/Demo.app",
                "--args",
                "--translate",
                "hi"
            ]
        );

        let (prog, args) =
            resolve_macos_spawn_command("/opt/homebrew/bin/jq", &[".".into()], false);
        assert_eq!(prog, "/opt/homebrew/bin/jq");
        assert_eq!(args, vec!["."]);
    }
}
