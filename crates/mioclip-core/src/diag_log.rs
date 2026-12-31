//! Always-on bounded diagnostic logger stored under `<local_dir>/diagnostic.log` (with one
//! rotated previous non-empty session retained as `diagnostic.prev.log`).
//!
//! Defenses against bloat and runaway extension loops:
//! 1. Fresh log per app launch (rotating the last non-empty session to `diagnostic.prev.log`),
//!    with a strict 5 MiB cap per file (≤ 10 MiB total across current + previous; drops the
//!    file handle once hit so later writes are O(1) no-ops with zero disk I/O).
//! 2. Per-scope sliding-window rate limiting (`60` entries per `10s`) with a single summary
//!    warning when a window rolls over, plus a bounded scope table (`256` scopes max).
//! 3. Consecutive identical-entry collapsing within each scope (`... (repeated N times)`).
//! 4. Per-entry UTF-8-safe truncation (`1024 B` INFO/DEBUG, `4096 B` WARN/ERROR) and
//!    automatic redaction of URL credentials, sensitive query keys, and `Bearer` tokens.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// Hard per-session size limit for `diagnostic.log` (5 MiB).
pub const MAX_DIAGNOSTIC_LOG_BYTES: u64 = 5 * 1024 * 1024;
pub const DEFAULT_LOG_READ_BYTES: usize = 256 * 1024;
pub const MAX_LOG_READ_BYTES: usize = 2 * 1024 * 1024;
const MIN_LOG_READ_BYTES: usize = 16 * 1024;
const MAX_RETURNED_LOG_LINES: usize = 1500;
const MAX_INFO_ENTRY_BYTES: usize = 1024;
const MAX_SINGLE_ENTRY_BYTES: usize = 4096;
const RATE_WINDOW: Duration = Duration::from_secs(10);
const MAX_ENTRIES_PER_SCOPE_WINDOW: usize = 60;
const MAX_TRACKED_SCOPES: usize = 256;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticLogLine {
    pub id: u64,
    pub level: String,
    pub scope: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticLogPage {
    pub path: String,
    pub total_bytes: u64,
    pub loaded_bytes: u64,
    pub start_offset: u64,
    pub has_more: bool,
    pub truncated_by_line_cap: bool,
    pub lines: Vec<DiagnosticLogLine>,
}

struct ScopeState {
    window_start: Instant,
    count: usize,
    suppressed: usize,
    last_entry: Option<(String, String, usize)>,
}

impl ScopeState {
    fn new(now: Instant) -> Self {
        Self {
            window_start: now,
            count: 0,
            suppressed: 0,
            last_entry: None,
        }
    }
}

#[derive(Default)]
struct DiagLogRegistry {
    primary_path: Option<PathBuf>,
    writers: HashMap<PathBuf, DiagLogWriter>,
}

static DIAG_LOG_REGISTRY: OnceLock<Mutex<DiagLogRegistry>> = OnceLock::new();
static LOG_REVISION: AtomicU64 = AtomicU64::new(0);
static VERBOSE_LOGGING: AtomicBool = AtomicBool::new(false);

/// Enables or disables `INFO`/`DEBUG` diagnostic log recording at runtime.
/// When `false` (default), only `WARN` and `ERROR` entries are written.
pub fn set_verbose(enabled: bool) {
    VERBOSE_LOGGING.store(enabled, Ordering::Release);
}

/// Returns whether `INFO`/`DEBUG` diagnostic log recording is enabled.
pub fn is_verbose() -> bool {
    VERBOSE_LOGGING.load(Ordering::Acquire)
}

/// Monotonic revision bumped whenever a diagnostic log file is initialized, written, or cleared.
pub fn log_revision() -> u64 {
    LOG_REVISION.load(Ordering::Acquire)
}

fn bump_revision() {
    LOG_REVISION.fetch_add(1, Ordering::Release);
}

fn registry() -> &'static Mutex<DiagLogRegistry> {
    DIAG_LOG_REGISTRY.get_or_init(|| Mutex::new(DiagLogRegistry::default()))
}

/// Single-file bounded writer backing `diagnostic.log`.
pub struct DiagLogWriter {
    path: PathBuf,
    file: Option<File>,
    written_bytes: u64,
    max_bytes: u64,
    truncated: bool,
    initialized: bool,
    scopes: HashMap<String, ScopeState>,
}

impl DiagLogWriter {
    pub fn new(path: PathBuf, max_bytes: u64) -> Self {
        Self {
            path,
            file: None,
            written_bytes: 0,
            max_bytes,
            truncated: false,
            initialized: false,
            scopes: HashMap::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Creates or truncates the single diagnostic log file for a fresh session.
    pub fn open_fresh(&mut self) -> std::io::Result<()> {
        self.file = None;
        self.scopes.clear();
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.path)?;
        self.written_bytes = 0;
        self.truncated = false;
        self.initialized = true;

        let cap_mib = (self.max_bytes / (1024 * 1024)).max(1);
        let header = format!(
            "[{}] [INFO] [mioclip] diagnostic log started (cap={}MiB)\n",
            format_utc_timestamp(),
            cap_mib
        );
        if header.len() as u64 <= self.max_bytes {
            f.write_all(header.as_bytes())?;
            f.flush()?;
            self.written_bytes = header.len() as u64;
        }
        self.file = Some(f);
        bump_revision();
        Ok(())
    }

    fn ensure_open(&mut self) -> bool {
        if self.truncated {
            return false;
        }
        if !self.initialized {
            return self.open_fresh().is_ok();
        }
        if self.file.is_none() {
            if let Some(parent) = self.path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let Ok(f) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)
            else {
                return false;
            };
            self.written_bytes = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
            self.file = Some(f);
        }
        true
    }

    fn write_raw_line(&mut self, level: &str, scope: &str, formatted_msg: &str) {
        if self.truncated {
            return;
        }
        if !self.ensure_open() {
            return;
        }
        let ts = format_utc_timestamp();
        let line = format!("[{ts}] [{level}] [{scope}] {formatted_msg}\n");
        if self.written_bytes.saturating_add(line.len() as u64) > self.max_bytes {
            let notice = format!(
                "[{ts}] [WARN] [mioclip] diagnostic log reached size limit ({} bytes); further entries suppressed until restart or clear\n",
                self.max_bytes
            );
            if let Some(f) = self.file.as_mut() {
                let _ = f.write_all(notice.as_bytes());
                let _ = f.flush();
            }
            self.written_bytes = self.written_bytes.saturating_add(notice.len() as u64);
            self.truncated = true;
            self.file = None;
            bump_revision();
            return;
        }
        if let Some(f) = self.file.as_mut()
            && f.write_all(line.as_bytes()).is_ok()
        {
            self.written_bytes = self.written_bytes.saturating_add(line.len() as u64);
            bump_revision();
        }
    }

    /// Appends one entry with per-scope rate limiting, duplicate collapsing, truncation,
    /// redaction, and the global per-session byte limit.
    pub fn write_entry(&mut self, level: &str, scope: &str, message: &str) {
        self.write_entry_at(level, scope, message, Instant::now());
    }

    fn write_entry_at(&mut self, level: &str, scope: &str, message: &str, now: Instant) {
        if self.truncated {
            return;
        }
        if !self.ensure_open() {
            return;
        }

        let norm_level = normalize_level(level);
        let clean_scope = if scope.trim().is_empty() {
            "mioclip".to_owned()
        } else {
            scope.trim().replace(['[', ']', '\r', '\n'], "_")
        };
        let max_entry_bytes = if matches!(norm_level, "INFO" | "DEBUG") {
            MAX_INFO_ENTRY_BYTES
        } else {
            MAX_SINGLE_ENTRY_BYTES
        };
        let redacted = redact_sensitive(message);
        let formatted_msg = format_entry_message(&redacted, max_entry_bytes);

        if !self.scopes.contains_key(&clean_scope)
            && self.scopes.len() >= MAX_TRACKED_SCOPES
            && let Some(oldest_key) = self
                .scopes
                .iter()
                .min_by_key(|(_, st)| st.window_start)
                .map(|(k, _)| k.clone())
            && let Some(old) = self.scopes.remove(&oldest_key)
            && let Some((lvl, msg, repeats)) = old.last_entry
            && repeats > 0
        {
            self.write_raw_line(
                &lvl,
                &oldest_key,
                &format!("{msg} (repeated {repeats} more times)"),
            );
        }

        let mut pending_lines: Vec<(&'static str, String)> = Vec::new();
        let mut emit_current = true;
        {
            let st = self
                .scopes
                .entry(clean_scope.clone())
                .or_insert_with(|| ScopeState::new(now));

            if now.duration_since(st.window_start) >= RATE_WINDOW {
                if let Some((lvl, msg, repeats)) = st.last_entry.take()
                    && repeats > 0
                {
                    pending_lines.push((
                        normalize_level(&lvl),
                        format!("{msg} (repeated {repeats} more times)"),
                    ));
                }
                if st.suppressed > 0 {
                    let suppressed = st.suppressed;
                    pending_lines.push((
                        "WARN",
                        format!(
                            "rate limit suppressed {suppressed} entries for scope `{clean_scope}` in the previous {}s window",
                            RATE_WINDOW.as_secs()
                        ),
                    ));
                    st.suppressed = 0;
                }
                st.window_start = now;
                st.count = 0;
            }

            if let Some((last_lvl, last_msg, repeats)) = st.last_entry.as_mut() {
                if last_lvl == norm_level && last_msg == &formatted_msg {
                    *repeats = repeats.saturating_add(1);
                    emit_current = false;
                } else {
                    if *repeats > 0 {
                        pending_lines.push((
                            normalize_level(last_lvl),
                            format!("{last_msg} (repeated {} more times)", *repeats),
                        ));
                    }
                    st.last_entry = None;
                }
            }

            if emit_current {
                if st.count >= MAX_ENTRIES_PER_SCOPE_WINDOW {
                    st.suppressed = st.suppressed.saturating_add(1);
                    emit_current = false;
                } else {
                    st.count += 1;
                    st.last_entry = Some((norm_level.to_owned(), formatted_msg.clone(), 0));
                }
            }
        }

        for (lvl, msg) in pending_lines {
            self.write_raw_line(lvl, &clean_scope, &msg);
        }
        if emit_current {
            self.write_raw_line(norm_level, &clean_scope, &formatted_msg);
        }
        if let Some(f) = self.file.as_mut() {
            let _ = f.flush();
        }
    }

    /// Flushes any collapsed duplicate counters and the underlying OS file buffer.
    pub fn flush(&mut self) {
        let mut to_emit: Vec<(String, &'static str, String)> = Vec::new();
        for (scope, st) in self.scopes.iter_mut() {
            if let Some((lvl, msg, repeats)) = st.last_entry.as_mut()
                && *repeats > 0
            {
                let count = *repeats;
                *repeats = 0;
                to_emit.push((
                    scope.clone(),
                    normalize_level(lvl),
                    format!("{msg} (repeated {count} more times)"),
                ));
            }
            if st.suppressed > 0 {
                let count = st.suppressed;
                st.suppressed = 0;
                to_emit.push((
                    scope.clone(),
                    "WARN",
                    format!("rate limit suppressed {count} entries for scope `{scope}`"),
                ));
            }
        }
        for (scope, lvl, msg) in to_emit {
            self.write_raw_line(lvl, &scope, &msg);
        }
        if let Some(f) = self.file.as_mut() {
            let _ = f.flush();
        }
    }

    /// Drops the OS file handle first (required on Windows) and removes the log file.
    pub fn clear_file(&mut self) {
        self.file = None;
        self.scopes.clear();
        let _ = fs::remove_file(&self.path);
        self.written_bytes = 0;
        self.truncated = false;
        self.initialized = true;
        bump_revision();
    }
}

fn normalize_level(level: &str) -> &'static str {
    match level.trim().to_ascii_uppercase().as_str() {
        "ERROR" | "ERR" => "ERROR",
        "WARN" | "WARNING" => "WARN",
        "DEBUG" => "DEBUG",
        _ => "INFO",
    }
}

fn format_entry_message(raw: &str, max_bytes: usize) -> String {
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    let mut normalized = trimmed.replace("\r\n", "\n");
    if normalized.len() > max_bytes {
        let mut end = max_bytes;
        while end > 0 && !normalized.is_char_boundary(end) {
            end -= 1;
        }
        normalized.truncate(end);
        normalized.push_str("... [truncated]");
    }
    normalized.replace('\n', "\n  | ")
}

fn format_utc_timestamp() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs();
    let millis = dur.subsec_millis();
    let days = (total_secs / 86_400) as i64;
    let rem = total_secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm in UTC.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Derives the previous-session rotated log path (e.g. `diagnostic.log` -> `diagnostic.prev.log`).
pub fn previous_log_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("diagnostic");
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) if !ext.is_empty() => path.with_file_name(format!("{stem}.prev.{ext}")),
        _ => path.with_file_name(format!("{stem}.prev")),
    }
}

fn rotate_previous_log(path: &Path) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if meta.len() == 0 {
        let _ = fs::remove_file(path);
        return;
    }
    let prev = previous_log_path(path);
    let _ = fs::remove_file(&prev);
    if fs::rename(path, &prev).is_err() {
        let _ = fs::remove_file(path);
    }
}

/// Initializes `<local_dir>/diagnostic.log`, rotating any previous non-empty session to
/// `<local_dir>/diagnostic.prev.log`, and sets it as the active primary log for this process.
pub fn init_for_local_dir(local_dir: &Path) -> PathBuf {
    init_for_path(local_dir.join("diagnostic.log"))
}

/// Prepares `<local_dir>/diagnostic.log` lazily: rotates any non-empty file from the previous
/// session to `*.prev.log` (preserving an older `*.prev.log` if the last session stayed empty)
/// and waits until the first real entry is written before creating the new file.
pub fn init_for_path(path: PathBuf) -> PathBuf {
    if let Ok(mut guard) = registry().lock() {
        guard.primary_path = Some(path.clone());
        guard.writers.remove(&path);
        rotate_previous_log(&path);
        let writer = DiagLogWriter::new(path.clone(), MAX_DIAGNOSTIC_LOG_BYTES);
        guard.writers.insert(path.clone(), writer);
        bump_revision();
    }
    path
}

/// Returns the active primary diagnostic log path, if initialized.
pub fn primary_log_path() -> Option<PathBuf> {
    registry().lock().ok().and_then(|g| g.primary_path.clone())
}

/// Appends an entry to the active primary diagnostic log (silent no-op if uninitialized
/// or if `INFO`/`DEBUG` while verbose logging is disabled).
pub fn log_entry(level: &str, scope: &str, message: &str) {
    let norm = normalize_level(level);
    if matches!(norm, "INFO" | "DEBUG") && !is_verbose() {
        return;
    }
    let Ok(mut guard) = registry().lock() else {
        return;
    };
    let Some(target_path) = guard.primary_path.clone() else {
        return;
    };
    if let Some(writer) = guard.writers.get_mut(&target_path) {
        writer.write_entry(norm, scope, message);
    }
}

pub fn info(scope: &str, message: &str) {
    log_entry("INFO", scope, message);
}

pub fn warn(scope: &str, message: &str) {
    log_entry("WARN", scope, message);
}

pub fn error(scope: &str, message: &str) {
    log_entry("ERROR", scope, message);
}

/// Flushes buffered data and any pending duplicate counters for `path`.
pub fn flush_log_file(path: &Path) {
    if let Ok(mut guard) = registry().lock()
        && let Some(writer) = guard.writers.get_mut(path)
    {
        writer.flush();
    }
}

/// Closes any open handle matching `path` and removes the file safely on Windows.
pub fn clear_log_file(path: &Path) {
    if let Ok(mut guard) = registry().lock()
        && let Some(writer) = guard.writers.get_mut(path)
    {
        writer.clear_file();
        return;
    }
    let _ = fs::remove_file(path);
    bump_revision();
}

fn parse_header(clean: &str) -> Option<(&'static str, &str)> {
    // Format: [YYYY-MM-DD HH:MM:SS.mmmZ] [LEVEL] [scope] message
    let after_ts = clean.strip_prefix('[')?.split_once("] [")?.1;
    let (lvl_raw, rest) = after_ts.split_once("] [")?;
    let (scope, _) = rest.split_once("] ")?;
    let lvl = match lvl_raw {
        "ERROR" => "ERROR",
        "WARN" => "WARN",
        "DEBUG" => "DEBUG",
        "INFO" => "INFO",
        _ => return None,
    };
    Some((lvl, scope))
}

/// Reads up to `max_bytes` from the tail of `diagnostic.log`, aligns to a full line boundary,
/// and applies optional minimum level (`"warn"` / `"error"`), exact scope (`"ext:foo"`), and
/// case-insensitive substring filters.
pub fn read_log_tail(
    path: &Path,
    max_bytes: usize,
    min_level: Option<&str>,
    scope_filter: Option<&str>,
    query: Option<&str>,
) -> Result<DiagnosticLogPage, String> {
    flush_log_file(path);
    let display_path = path.to_string_lossy().into_owned();
    if !path.exists() {
        return Ok(DiagnosticLogPage {
            path: display_path,
            total_bytes: 0,
            loaded_bytes: 0,
            start_offset: 0,
            has_more: false,
            truncated_by_line_cap: false,
            lines: Vec::new(),
        });
    }

    let mut file = File::open(path).map_err(|e| format!("failed to open diagnostic log: {e}"))?;
    let total_bytes = file
        .metadata()
        .map_err(|e| format!("failed to inspect diagnostic log: {e}"))?
        .len();
    let window = max_bytes.clamp(MIN_LOG_READ_BYTES, MAX_LOG_READ_BYTES) as u64;
    let raw_start = total_bytes.saturating_sub(window);
    file.seek(SeekFrom::Start(raw_start))
        .map_err(|e| format!("failed to seek diagnostic log: {e}"))?;

    let mut buf = Vec::with_capacity((total_bytes - raw_start) as usize);
    file.read_to_end(&mut buf)
        .map_err(|e| format!("failed to read diagnostic log: {e}"))?;

    let (start_offset, slice) = if raw_start > 0 {
        if let Some(nl_pos) = buf.iter().position(|&b| b == b'\n') {
            let skip = nl_pos + 1;
            (raw_start.saturating_add(skip as u64), &buf[skip..])
        } else {
            (raw_start, &buf[..])
        }
    } else {
        (0, &buf[..])
    };

    let min_rank = match min_level.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("error") => 2u8,
        Some("warn") => 1u8,
        _ => 0u8,
    };
    let scope_needle = scope_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let needle = query
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(|q| q.to_ascii_lowercase());

    let decoded = String::from_utf8_lossy(slice);
    let mut rel_offset: u64 = 0;
    let mut entry_rank: u8 = 0;
    let mut entry_scope = String::new();
    let mut lines: Vec<DiagnosticLogLine> = Vec::new();

    for raw_line in decoded.split_inclusive('\n') {
        let byte_len = raw_line.len() as u64;
        let clean = raw_line.trim_end_matches(['\r', '\n']);
        if !clean.is_empty() {
            let line_level = if let Some((lvl, scope)) = parse_header(clean) {
                entry_rank = match lvl {
                    "ERROR" => 2,
                    "WARN" => 1,
                    _ => 0,
                };
                entry_scope = scope.to_owned();
                lvl
            } else if clean.starts_with("  | ") {
                "RAW"
            } else {
                entry_rank = 0;
                entry_scope.clear();
                "RAW"
            };

            let level_ok = entry_rank >= min_rank;
            let scope_ok = match scope_needle.as_deref() {
                Some("mioclip") => !entry_scope.to_ascii_lowercase().starts_with("ext:"),
                Some(s) => entry_scope.eq_ignore_ascii_case(s),
                None => true,
            };
            let query_ok = match needle.as_deref() {
                Some(q) => clean.to_ascii_lowercase().contains(q),
                None => true,
            };
            if level_ok && scope_ok && query_ok {
                lines.push(DiagnosticLogLine {
                    id: start_offset.saturating_add(rel_offset),
                    level: line_level.to_owned(),
                    scope: entry_scope.clone(),
                    text: clean.to_owned(),
                });
            }
        }
        rel_offset = rel_offset.saturating_add(byte_len);
    }

    let truncated_by_line_cap = lines.len() > MAX_RETURNED_LOG_LINES;
    if truncated_by_line_cap {
        let drop_n = lines.len() - MAX_RETURNED_LOG_LINES;
        lines.drain(..drop_n);
    }

    Ok(DiagnosticLogPage {
        path: display_path,
        total_bytes,
        loaded_bytes: total_bytes.saturating_sub(start_offset),
        start_offset,
        has_more: start_offset > 0,
        truncated_by_line_cap,
        lines,
    })
}

const SENSITIVE_QUERY_KEYS: &[&str] = &[
    "token",
    "cookie",
    "secret",
    "password",
    "passwd",
    "auth",
    "key",
    "api_key",
    "apikey",
    "sig",
    "sign",
    "sessdata",
    "access_token",
    "refresh_token",
];

fn redact_url_userinfo(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(idx) = rest.find("://") {
        let split = idx + 3;
        out.push_str(&rest[..split]);
        rest = &rest[split..];
        let auth_end = rest
            .find(['/', '?', '#', ' ', '\t', '\n', '\r', '"', '\''])
            .unwrap_or(rest.len());
        let authority = &rest[..auth_end];
        if let Some(at_pos) = authority.rfind('@') {
            out.push_str("***@");
            out.push_str(&authority[at_pos + 1..]);
        } else {
            out.push_str(authority);
        }
        rest = &rest[auth_end..];
    }
    out.push_str(rest);
    out
}

fn redact_query_params(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'?' {
            out.push('?');
            i += 1;
            let q_start = i;
            while i < bytes.len()
                && !matches!(
                    bytes[i],
                    b'#' | b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b')' | b'>'
                )
            {
                i += 1;
            }
            let query = &s[q_start..i];
            for (idx, part) in query.split('&').enumerate() {
                if idx > 0 {
                    out.push('&');
                }
                if let Some((k, _v)) = part.split_once('=') {
                    let lower = k.to_ascii_lowercase();
                    if SENSITIVE_QUERY_KEYS
                        .iter()
                        .any(|needle| lower.contains(needle))
                    {
                        out.push_str(k);
                        out.push_str("=***");
                    } else {
                        out.push_str(part);
                    }
                } else {
                    out.push_str(part);
                }
            }
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn redact_bearer_tokens(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    if !lower.contains("bearer ") {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut cursor = 0;
    while cursor < s.len() {
        if let Some(rel) = lower[cursor..].find("bearer ") {
            let start = cursor + rel;
            let tok_start = start + "bearer ".len();
            out.push_str(&s[cursor..tok_start]);
            let mut tok_end = tok_start;
            while tok_end < s.len() {
                let ch = s[tok_end..].chars().next().unwrap();
                if ch.is_whitespace() || matches!(ch, '"' | '\'' | ',' | ';' | ')' | '}') {
                    break;
                }
                tok_end += ch.len_utf8();
            }
            if tok_end > tok_start {
                out.push_str("***");
            }
            cursor = tok_end;
        } else {
            out.push_str(&s[cursor..]);
            break;
        }
    }
    out
}

/// Masks URL credentials, sensitive query parameter values, and `Bearer` tokens.
pub fn redact_sensitive(raw: &str) -> String {
    let step1 = redact_url_userinfo(raw);
    let step2 = redact_query_params(&step1);
    redact_bearer_tokens(&step2)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mioclip_diag_{tag}_{nanos}"));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn open_fresh_overwrites_previous_log_contents() {
        let dir = temp_dir("overwrite");
        let log_path = dir.join("diagnostic.log");
        let mut writer = DiagLogWriter::new(log_path.clone(), MAX_DIAGNOSTIC_LOG_BYTES);
        writer.open_fresh().unwrap();
        writer.write_entry("INFO", "ext:a", "old-session-marker");
        assert!(
            fs::read_to_string(&log_path)
                .unwrap()
                .contains("old-session-marker")
        );

        writer.open_fresh().unwrap();
        let after = fs::read_to_string(&log_path).unwrap();
        assert!(!after.contains("old-session-marker"));
        assert!(after.contains("diagnostic log started"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn writer_enforces_size_cap_and_marks_truncation_once() {
        let dir = temp_dir("cap");
        let log_path = dir.join("diagnostic.log");
        let mut writer = DiagLogWriter::new(log_path.clone(), 420);
        writer.open_fresh().unwrap();
        for i in 0..25 {
            writer.write_entry(
                "INFO",
                "ext:test",
                &format!("entry-{i}-payload-data-0123456789"),
            );
        }
        let content = fs::read_to_string(&log_path).unwrap();
        assert_eq!(content.matches("reached size limit").count(), 1);
        assert!(content.len() <= 620);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn writer_rate_limits_flooding_scope_and_preserves_other_scopes() {
        let dir = temp_dir("ratelimit");
        let log_path = dir.join("diagnostic.log");
        let mut writer = DiagLogWriter::new(log_path.clone(), MAX_DIAGNOSTIC_LOG_BYTES);
        writer.open_fresh().unwrap();
        let t0 = Instant::now();
        for i in 0..200 {
            writer.write_entry_at("INFO", "ext:noisy", &format!("spam #{i}"), t0);
        }
        writer.write_entry_at("INFO", "ext:quiet", "healthy message", t0);
        writer.write_entry_at(
            "INFO",
            "ext:noisy",
            "recovered after window",
            t0 + RATE_WINDOW + Duration::from_secs(1),
        );
        writer.flush();

        let content = fs::read_to_string(&log_path).unwrap();
        assert!(content.contains("healthy message"));
        assert!(content.contains("rate limit suppressed 140 entries"));
        assert!(content.contains("recovered after window"));
        let noisy_spam_count = content.matches("spam #").count();
        assert_eq!(noisy_spam_count, MAX_ENTRIES_PER_SCOPE_WINDOW);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn writer_collapses_consecutive_duplicate_entries() {
        let dir = temp_dir("dedup");
        let log_path = dir.join("diagnostic.log");
        let mut writer = DiagLogWriter::new(log_path.clone(), MAX_DIAGNOSTIC_LOG_BYTES);
        writer.open_fresh().unwrap();
        let t0 = Instant::now();
        for _ in 0..10 {
            writer.write_entry_at("WARN", "ext:loop", "same warning", t0);
        }
        writer.write_entry_at("INFO", "ext:loop", "next message", t0);
        let content = fs::read_to_string(&log_path).unwrap();
        assert!(content.contains("same warning (repeated 9 more times)"));
        assert_eq!(content.matches("[WARN] [ext:loop] same warning").count(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_file_closes_handle_and_allows_subsequent_writes() {
        let dir = temp_dir("clear");
        let log_path = dir.join("diagnostic.log");
        let mut writer = DiagLogWriter::new(log_path.clone(), MAX_DIAGNOSTIC_LOG_BYTES);
        writer.open_fresh().unwrap();
        writer.write_entry("WARN", "ext:demo", "HTTP 502");
        assert!(log_path.exists());

        writer.clear_file();
        assert!(!log_path.exists());

        writer.write_entry("INFO", "ext:demo", "recreated after clear");
        let content = fs::read_to_string(&log_path).unwrap();
        assert!(content.contains("recreated after clear"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn redact_sensitive_masks_url_params_credentials_and_bearer_tokens() {
        let redacted = redact_sensitive(
            "POST https://user:pass@api.example.com/v1/list?page=2&token=secret123&api_key=k99&kw=dune Authorization: Bearer eyJhbGciOiJIUzI1NiJ9",
        );
        assert!(redacted.contains("page=2"));
        assert!(redacted.contains("kw=dune"));
        assert!(redacted.contains("https://***@api.example.com"));
        assert!(redacted.contains("token=***"));
        assert!(redacted.contains("api_key=***"));
        assert!(redacted.contains("Bearer ***"));
        assert!(!redacted.contains("secret123"));
        assert!(!redacted.contains("k99"));
        assert!(!redacted.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(!redacted.contains("user:pass@"));
    }

    #[test]
    fn long_utf8_entry_truncates_on_char_boundary() {
        let dir = temp_dir("utf8");
        let log_path = dir.join("diagnostic.log");
        let mut writer = DiagLogWriter::new(log_path.clone(), MAX_DIAGNOSTIC_LOG_BYTES);
        writer.open_fresh().unwrap();
        let big = "译".repeat(600);
        writer.write_entry("INFO", "ext:utf8", &big);
        let content = fs::read_to_string(&log_path).unwrap();
        assert!(content.contains("... [truncated]"));
        assert!(content.len() < 1500);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_log_tail_filters_levels_scope_and_query_with_multiline_entries() {
        let dir = temp_dir("tail");
        let log_path = dir.join("diagnostic.log");
        let mut writer = DiagLogWriter::new(log_path.clone(), MAX_DIAGNOSTIC_LOG_BYTES);
        writer.open_fresh().unwrap();

        writer.write_entry("INFO", "ext:alpha", "alpha started");
        writer.write_entry("WARN", "ext:alpha", "upstream slow timeout 10s");
        writer.write_entry(
            "ERROR",
            "ext:alpha",
            "fetch failed\n  at run (main.js:12:4)",
        );
        writer.write_entry("ERROR", "ext:beta", "beta boom");

        let alpha_err = read_log_tail(
            &log_path,
            DEFAULT_LOG_READ_BYTES,
            Some("error"),
            Some("ext:alpha"),
            None,
        )
        .unwrap();
        assert_eq!(alpha_err.lines.len(), 2);
        assert_eq!(alpha_err.lines[0].level, "ERROR");
        assert_eq!(alpha_err.lines[0].scope, "ext:alpha");
        assert_eq!(alpha_err.lines[1].level, "RAW");
        assert!(alpha_err.lines[1].text.contains("main.js:12:4"));

        let beta_all = read_log_tail(
            &log_path,
            DEFAULT_LOG_READ_BYTES,
            Some("all"),
            Some("ext:beta"),
            None,
        )
        .unwrap();
        assert_eq!(beta_all.lines.len(), 1);
        assert!(beta_all.lines[0].text.contains("beta boom"));

        let query_hit = read_log_tail(
            &log_path,
            DEFAULT_LOG_READ_BYTES,
            Some("all"),
            None,
            Some("SLOW TIMEOUT"),
        )
        .unwrap();
        assert_eq!(query_hit.lines.len(), 1);
        assert!(query_hit.lines[0].text.contains("upstream slow timeout"));

        let _ = fs::remove_dir_all(&dir);
    }

    pub(crate) static GLOBAL_LOG_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn log_entry_is_lazy_and_gates_info_debug_behind_verbose() {
        let _guard = GLOBAL_LOG_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("lazy_verbose");
        let log_path = dir.join("diagnostic.log");
        init_for_path(log_path.clone());
        set_verbose(false);
        assert!(
            !log_path.exists(),
            "launch init must not eagerly create log file"
        );

        info("ext:demo", "ignored info");
        log_entry("DEBUG", "ext:demo", "ignored debug");
        assert!(
            !log_path.exists(),
            "info/debug must not create file when verbose is off"
        );

        warn("ext:demo", "important warning");
        assert!(log_path.exists(), "warn must lazily create log file");
        let after_warn = fs::read_to_string(&log_path).unwrap();
        assert!(after_warn.contains("important warning"));
        assert!(!after_warn.contains("ignored info"));
        assert!(!after_warn.contains("ignored debug"));

        set_verbose(true);
        info("ext:demo", "captured info");
        flush_log_file(&log_path);
        set_verbose(false);

        let after_verbose = fs::read_to_string(&log_path).unwrap();
        assert!(after_verbose.contains("captured info"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_log_tail_mioclip_scope_includes_all_system_scopes_and_excludes_extensions() {
        let dir = temp_dir("sys_scope");
        let log_path = dir.join("diagnostic.log");
        let mut writer = DiagLogWriter::new(log_path.clone(), MAX_DIAGNOSTIC_LOG_BYTES);
        writer.open_fresh().unwrap();

        writer.write_entry("WARN", "mioclip", "core warning");
        writer.write_entry("WARN", "secret", "dpapi fallback");
        writer.write_entry("WARN", "capture", "clipboard busy");
        writer.write_entry("WARN", "ext:alpha", "extension warning");

        let sys_only = read_log_tail(
            &log_path,
            DEFAULT_LOG_READ_BYTES,
            Some("warn"),
            Some("mioclip"),
            None,
        )
        .unwrap();
        let scopes: Vec<&str> = sys_only.lines.iter().map(|l| l.scope.as_str()).collect();
        assert_eq!(scopes, vec!["mioclip", "secret", "capture"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_for_path_rotates_non_empty_log_to_prev_and_preserves_prev_across_empty_restarts() {
        let _guard = GLOBAL_LOG_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("rotate_prev");
        let log_path = dir.join("diagnostic.log");
        let prev_path = previous_log_path(&log_path);
        assert_eq!(prev_path, dir.join("diagnostic.prev.log"));

        // Session 1: write a warning so diagnostic.log is non-empty.
        init_for_path(log_path.clone());
        warn("mioclip", "session 1 warning");
        flush_log_file(&log_path);
        assert!(log_path.exists());

        // Session 2: rotates session 1 into diagnostic.prev.log; session 2 itself stays empty.
        init_for_path(log_path.clone());
        assert!(!log_path.exists());
        assert!(prev_path.exists());
        let prev_after_s2 = fs::read_to_string(&prev_path).unwrap();
        assert!(prev_after_s2.contains("session 1 warning"));

        // Session 3 (after empty session 2): existing diagnostic.prev.log must remain intact.
        init_for_path(log_path.clone());
        assert!(prev_path.exists());
        let prev_after_s3 = fs::read_to_string(&prev_path).unwrap();
        assert!(prev_after_s3.contains("session 1 warning"));

        // Session 3 writes a new warning -> Session 4 rotates it over session 1.
        warn("mioclip", "session 3 warning");
        flush_log_file(&log_path);
        init_for_path(log_path.clone());
        let prev_after_s4 = fs::read_to_string(&prev_path).unwrap();
        assert!(prev_after_s4.contains("session 3 warning"));
        assert!(!prev_after_s4.contains("session 1 warning"));

        let _ = fs::remove_dir_all(&dir);
    }
}
