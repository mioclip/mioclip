//! Streaming, resumable, chunked binary file downloader with quota and secret-storage guards.
//!
//! Design modeled after `aria2` / `hf-hub`:
//! - Writes partial bytes to `.<name>.mioclip.part` and records in-progress state in
//!   `.<name>.mioclip.part.json` (`state: "downloading"`), never touching the destination
//!   file until 100% of bytes are written and flushed.
//! - Uses a dynamic chunk work queue (`4–16 MiB` chunks) across `1..=8` workers with
//!   per-chunk retry and mid-chunk offset resume, avoiding static-segment stragglers and
//!   full-file restarts on transient network blips.
//! - Reuses post-redirect direct CDN URLs (stripping `Authorization`/`Cookie` on cross-origin
//!   redirects) and verifies `ETag` / `Last-Modified` / `Content-Length` before resuming.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::io::{BufWriter, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ureq::ResponseExt as _;

use super::HTTP_CANCEL_POLL;
use super::http::{ParsedFetchOpts, build_http_request};

pub(super) const MAX_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub(super) const DEFAULT_DOWNLOAD_TIMEOUT_MS: u64 = 120_000;
pub(super) const MAX_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
pub(super) const MAX_DOWNLOAD_WAIT: Duration = Duration::from_secs(1800);
pub(super) const MAX_DOWNLOAD_BATCH_TASKS: usize = 32;
pub(super) const DEFAULT_DOWNLOAD_CONCURRENCY: usize = 4;
pub(super) const MAX_DOWNLOAD_CONCURRENCY: usize = 8;
pub(super) const DEFAULT_SEGMENT_THREADS: usize = 4;
pub(super) const MAX_SEGMENT_THREADS: usize = 8;
pub(super) const MIN_SEGMENT_DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024;
pub(super) const DEFAULT_DOWNLOAD_IDLE_TIMEOUT_MS: u64 = 10_000;
pub(super) const MAX_DOWNLOAD_IDLE_TIMEOUT_MS: u64 = 45_000;

const DEFAULT_CHUNK_SIZE_BYTES: u64 = 4 * 1024 * 1024;
const MEDIUM_CHUNK_SIZE_BYTES: u64 = 8 * 1024 * 1024;
const LARGE_CHUNK_SIZE_BYTES: u64 = 16 * 1024 * 1024;
const READ_BUFFER_BYTES: usize = 128 * 1024;
const WRITE_BUFFER_BYTES: usize = 256 * 1024;
const SINGLE_STREAM_FLUSH_INTERVAL_BYTES: u64 = 1024 * 1024;
const MAX_CHUNK_RETRIES: usize = 3;
const MAX_SHORT_RANGE_CONTINUATIONS: usize = 64;
const CHUNK_RETRY_BACKOFF_MS: [u64; 3] = [200, 600, 1500];
const PROGRESS_THROTTLE_MS: u64 = 150;
const RESUME_META_VERSION: u32 = 1;
const STATE_DOWNLOADING: &str = "downloading";
const STALE_PART_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const ORPHAN_PART_TTL_MS: u64 = 60 * 60 * 1000;
const MAX_SWEEP_DEPTH: usize = 6;
const PART_SUFFIX: &str = ".mioclip.part";
const PART_META_SUFFIX: &str = ".mioclip.part.json";

fn active_download_paths() -> &'static Mutex<HashSet<PathBuf>> {
    static ACTIVE: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(HashSet::new()))
}

fn normalize_lock_key(path: &Path) -> PathBuf {
    let base = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
            let canon_parent =
                std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
            canon_parent.join(name)
        }
        _ => path.to_path_buf(),
    };
    #[cfg(windows)]
    {
        PathBuf::from(base.to_string_lossy().to_ascii_lowercase())
    }
    #[cfg(not(windows))]
    {
        base
    }
}

fn is_active_download(dest_path: &Path) -> bool {
    let key = normalize_lock_key(dest_path);
    active_download_paths()
        .lock()
        .map(|g| g.contains(&key))
        .unwrap_or(false)
}

struct ActiveDownloadGuard(PathBuf);

impl ActiveDownloadGuard {
    fn try_acquire(dest_path: &Path) -> Result<Self, String> {
        let key = normalize_lock_key(dest_path);
        let mut guard = active_download_paths()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !guard.insert(key.clone()) {
            return Err("another download to the same destination is already in progress".into());
        }
        Ok(Self(key))
    }
}

impl Drop for ActiveDownloadGuard {
    fn drop(&mut self) {
        let mut guard = active_download_paths()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.remove(&self.0);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadResumeMeta {
    version: u32,
    state: String,
    url: String,
    total: Option<u64>,
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    last_modified: Option<String>,
    chunk_size: u64,
    #[serde(default)]
    completed_chunks: Vec<u32>,
    #[serde(default)]
    downloaded_bytes: u64,
    updated_at_ms: u64,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct DownloadProgress {
    pub(super) loaded: u64,
    pub(super) total: Option<u64>,
    pub(super) speed: u64,
    pub(super) resumed: bool,
}

pub(super) type ProgressCallback = dyn Fn(DownloadProgress) + Send + Sync;

pub(super) struct DownloadResult {
    pub(super) status: u16,
    pub(super) status_text: String,
    pub(super) ok: bool,
    pub(super) path: String,
    pub(super) bytes: u64,
    pub(super) content_type: String,
    pub(super) cached: bool,
    pub(super) resumed: bool,
}

#[cfg(test)]
pub(super) static TEST_MIN_SEGMENT_BYTES_OVERRIDE: AtomicU64 = AtomicU64::new(0);

#[cfg(all(test, windows))]
pub(super) struct MinSegmentOverrideGuard(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

#[cfg(all(test, windows))]
impl Drop for MinSegmentOverrideGuard {
    fn drop(&mut self) {
        TEST_MIN_SEGMENT_BYTES_OVERRIDE.store(0, Ordering::Relaxed);
    }
}

#[cfg(all(test, windows))]
pub(super) fn override_min_segment_bytes(bytes: u64) -> MinSegmentOverrideGuard {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let guard = LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    TEST_MIN_SEGMENT_BYTES_OVERRIDE.store(bytes, Ordering::Relaxed);
    MinSegmentOverrideGuard(guard)
}

#[cfg(test)]
thread_local! {
    pub(super) static TEST_DATA_DIR_QUOTA_OVERRIDE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn min_segment_bytes() -> u64 {
    #[cfg(test)]
    {
        let v = TEST_MIN_SEGMENT_BYTES_OVERRIDE.load(Ordering::Relaxed);
        if v > 0 {
            return v;
        }
    }
    MIN_SEGMENT_DOWNLOAD_BYTES
}

fn choose_chunk_size(total: u64, seg_threads: usize) -> u64 {
    if total >= 1024 * 1024 * 1024 {
        LARGE_CHUNK_SIZE_BYTES
    } else if total >= 256 * 1024 * 1024 {
        MEDIUM_CHUNK_SIZE_BYTES
    } else if total >= DEFAULT_CHUNK_SIZE_BYTES {
        DEFAULT_CHUNK_SIZE_BYTES
    } else {
        (total / seg_threads.max(1) as u64).max(1)
    }
}

fn chunk_bounds(chunk_idx: u32, chunk_size: u64, total: u64) -> (u64, u64) {
    let start = u64::from(chunk_idx) * chunk_size;
    let end = start.saturating_add(chunk_size - 1).min(total - 1);
    (start, end)
}

fn chunk_count(total: u64, chunk_size: u64) -> u32 {
    total.div_ceil(chunk_size) as u32
}

fn part_paths(dest_path: &Path) -> Result<(PathBuf, PathBuf), String> {
    let file_name = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "invalid download destination file name".to_owned())?;
    let part_path = dest_path.with_file_name(format!(".{file_name}.mioclip.part"));
    let meta_path = dest_path.with_file_name(format!(".{file_name}.mioclip.part.json"));
    Ok((part_path, meta_path))
}

fn cleanup_part_files(part_path: &Path, meta_path: &Path) {
    let _ = std::fs::remove_file(part_path);
    let _ = std::fs::remove_file(meta_path);
    let tmp_meta = meta_tmp_path(meta_path);
    let _ = std::fs::remove_file(tmp_meta);
}

/// Removes unfinished `.mioclip.part` / `.mioclip.part.json` sibling files for `dest_path`,
/// skipping when an in-process download is actively writing to `dest_path`.
pub(crate) fn cleanup_part_files_for_dest(dest_path: &Path) -> bool {
    if is_active_download(dest_path) {
        return false;
    }
    let Ok((part_path, meta_path)) = part_paths(dest_path) else {
        return false;
    };
    let tmp_meta = meta_tmp_path(&meta_path);
    let mut removed = false;
    for p in [&part_path, &meta_path, &tmp_meta] {
        if std::fs::metadata(p).is_ok() && std::fs::remove_file(p).is_ok() {
            removed = true;
        }
    }
    removed
}

fn file_age_ms(path: &Path, now_ms: u64) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let mod_ms = modified.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
    Some(now_ms.saturating_sub(mod_ms))
}

fn sweep_stale_parts_in_dir(
    dir: &Path,
    skip_file_name: Option<&str>,
    now_ms: u64,
    stale_ttl_ms: u64,
    orphan_ttl_ms: u64,
) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    let mut meta_owners = HashSet::<String>::new();
    let mut part_files = Vec::<(String, PathBuf)>::new();

    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let path = entry.path();
        if let Some(stem) = name
            .strip_prefix('.')
            .and_then(|s| s.strip_suffix(PART_META_SUFFIX))
            && !stem.is_empty()
        {
            meta_owners.insert(stem.to_owned());
            if skip_file_name == Some(stem) {
                continue;
            }
            let dest_path = dir.join(stem);
            if is_active_download(&dest_path) {
                continue;
            }
            let part_path = dir.join(format!(".{stem}{PART_SUFFIX}"));
            let tmp_meta = meta_tmp_path(&path);
            let should_remove = match std::fs::read(&path)
                .ok()
                .and_then(|raw| serde_json::from_slice::<DownloadResumeMeta>(&raw).ok())
            {
                None => true,
                Some(meta) => {
                    if meta.version != RESUME_META_VERSION || meta.state != STATE_DOWNLOADING {
                        true
                    } else {
                        let age_ms = now_ms.saturating_sub(meta.updated_at_ms);
                        let dest_done = std::fs::metadata(&dest_path)
                            .ok()
                            .is_some_and(|m| m.is_file() && m.len() > 0);
                        age_ms >= stale_ttl_ms || (dest_done && age_ms >= orphan_ttl_ms)
                    }
                }
            };
            if should_remove {
                cleanup_part_files(&part_path, &path);
                let _ = std::fs::remove_file(&tmp_meta);
                removed = removed.saturating_add(1);
            }
        } else if let Some(stem) = name
            .strip_prefix('.')
            .and_then(|s| s.strip_suffix(PART_SUFFIX))
            && !stem.is_empty()
        {
            part_files.push((stem.to_owned(), path));
        } else if name.starts_with('.')
            && name.contains(".mioclip-old-")
            && file_age_ms(&path, now_ms).is_some_and(|age| age >= orphan_ttl_ms)
            && std::fs::remove_file(&path).is_ok()
        {
            removed = removed.saturating_add(1);
        }
    }

    for (stem, part_path) in part_files {
        if meta_owners.contains(&stem) || skip_file_name == Some(stem.as_str()) {
            continue;
        }
        let dest_path = dir.join(&stem);
        if is_active_download(&dest_path) {
            continue;
        }
        if file_age_ms(&part_path, now_ms).is_some_and(|age| age >= orphan_ttl_ms)
            && std::fs::remove_file(&part_path).is_ok()
        {
            removed = removed.saturating_add(1);
        }
    }
    removed
}

fn sweep_stale_parts_recursive(dir: &Path, depth: usize, now_ms: u64) -> usize {
    let mut removed =
        sweep_stale_parts_in_dir(dir, None, now_ms, STALE_PART_TTL_MS, ORPHAN_PART_TTL_MS);
    if depth >= MAX_SWEEP_DEPTH {
        return removed;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return removed;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = std::fs::symlink_metadata(&path)
            && meta.file_type().is_dir()
        {
            removed = removed.saturating_add(sweep_stale_parts_recursive(&path, depth + 1, now_ms));
        }
    }
    removed
}

/// Recursively removes expired, corrupt, or orphaned `.mioclip.part` download artifacts under `root`.
pub fn cleanup_stale_download_parts(root: &Path) -> usize {
    if !root.is_dir() {
        return 0;
    }
    sweep_stale_parts_recursive(root, 0, now_unix_ms())
}

fn meta_tmp_path(meta_path: &Path) -> PathBuf {
    let name = meta_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("meta.json");
    meta_path.with_file_name(format!("{name}.tmp"))
}

fn rename_replacing(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        for delay_ms in [2_u64, 5, 10, 20, 40] {
            match std::fs::rename(src, dst) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    std::thread::sleep(Duration::from_millis(delay_ms));
                }
                Err(e) => return Err(e),
            }
        }
    }
    std::fs::rename(src, dst)
}

fn save_resume_meta(meta_path: &Path, meta: &DownloadResumeMeta) -> Result<(), String> {
    let bytes =
        serde_json::to_vec(meta).map_err(|e| format!("failed to serialize download state: {e}"))?;
    let tmp_path = meta_tmp_path(meta_path);
    {
        let mut f = std::fs::File::create(&tmp_path)
            .map_err(|e| format!("failed to write download state temp file: {e}"))?;
        f.write_all(&bytes)
            .map_err(|e| format!("failed to write download state: {e}"))?;
        f.flush()
            .map_err(|e| format!("failed to flush download state: {e}"))?;
    }
    if let Err(e) = rename_replacing(&tmp_path, meta_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed to commit download state file: {e}"));
    }
    Ok(())
}

fn load_resume_meta(part_path: &Path, meta_path: &Path) -> Option<DownloadResumeMeta> {
    let raw = std::fs::read(meta_path).ok()?;
    let meta: DownloadResumeMeta = serde_json::from_slice(&raw).ok()?;
    if meta.version != RESUME_META_VERSION || meta.state != STATE_DOWNLOADING {
        return None;
    }
    let part_meta = std::fs::metadata(part_path).ok()?;
    if !part_meta.is_file() {
        return None;
    }
    Some(meta)
}

fn header_string(resp: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn is_strong_etag(etag: &str) -> bool {
    let trimmed = etag.trim();
    !trimmed.is_empty() && !trimmed.starts_with("W/") && !trimmed.starts_with("w/")
}

fn if_range_validator(etag: Option<&str>, last_modified: Option<&str>) -> Option<String> {
    if let Some(e) = etag
        && is_strong_etag(e)
    {
        return Some(e.to_owned());
    }
    last_modified.map(str::to_owned)
}

fn can_resume_meta(
    meta: &DownloadResumeMeta,
    logical_url: &str,
    total: Option<u64>,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> bool {
    if meta.version != RESUME_META_VERSION
        || meta.state != STATE_DOWNLOADING
        || meta.url != logical_url
    {
        return false;
    }
    if let (Some(mt), Some(rt)) = (meta.total, total)
        && mt != rt
    {
        return false;
    }
    if let Some(me) = meta.etag.as_deref() {
        match etag {
            Some(re) if me == re => return true,
            _ => return false,
        }
    }
    if etag.is_some() {
        return false;
    }
    if let Some(mlm) = meta.last_modified.as_deref() {
        match last_modified {
            Some(rlm) if mlm == rlm => return true,
            _ => return false,
        }
    }
    meta.total.is_some() && meta.total == total
}

fn url_origin_key(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, hp)| hp)
        .to_ascii_lowercase();
    if host_port.is_empty() {
        return None;
    }
    Some((scheme.to_ascii_lowercase(), host_port))
}

fn headers_for_url(
    base_headers: &[(String, String)],
    original_url: &str,
    target_url: &str,
) -> Vec<(String, String)> {
    let cross_origin = url_origin_key(original_url) != url_origin_key(target_url);
    base_headers
        .iter()
        .filter(|(k, _)| {
            if k.eq_ignore_ascii_case("range") || k.eq_ignore_ascii_case("if-range") {
                return false;
            }
            if cross_origin
                && (k.eq_ignore_ascii_case("authorization") || k.eq_ignore_ascii_case("cookie"))
            {
                return false;
            }
            true
        })
        .cloned()
        .collect()
}

fn resolve_download_idle_timeout(
    fetch_opts: &ParsedFetchOpts,
    effective_timeout: Duration,
) -> Duration {
    Duration::from_millis(
        fetch_opts
            .idle_timeout_ms
            .unwrap_or(DEFAULT_DOWNLOAD_IDLE_TIMEOUT_MS)
            .clamp(1, MAX_DOWNLOAD_IDLE_TIMEOUT_MS),
    )
    .min(effective_timeout)
    .max(Duration::from_millis(1))
}

fn is_download_cancelled(cancel_flags: &[Arc<AtomicBool>], abort: Option<&AtomicBool>) -> bool {
    abort.is_some_and(|f| f.load(Ordering::Acquire))
        || cancel_flags.iter().any(|f| f.load(Ordering::Acquire))
}

fn sleep_cancellable(
    dur: Duration,
    cancel_flags: &[Arc<AtomicBool>],
    abort: Option<&AtomicBool>,
) -> bool {
    let deadline = Instant::now() + dur;
    loop {
        if is_download_cancelled(cancel_flags, abort) {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        std::thread::sleep(HTTP_CANCEL_POLL.min(deadline - now));
    }
}

fn run_download_request_cancellable(
    agent: ureq::Agent,
    req: ureq::http::Request<Vec<u8>>,
    phase_timeout: Duration,
    cancel_flags: &[Arc<AtomicBool>],
    abort: Option<&AtomicBool>,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    if is_download_cancelled(cancel_flags, abort) {
        return Err("Request cancelled".into());
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("js-dl-connect".to_owned())
        .spawn(move || {
            let _ = tx.send(agent.run(req).map_err(|e| e.to_string()));
        })
        .map_err(|e| format!("failed to spawn download connect thread: {e}"))?;
    let hard_deadline = phase_timeout.saturating_add(Duration::from_secs(2));
    let started = Instant::now();
    loop {
        if is_download_cancelled(cancel_flags, abort) {
            return Err("Request cancelled".into());
        }
        let elapsed = started.elapsed();
        if elapsed >= hard_deadline {
            return Err(format!(
                "Download connect/header timeout: no response within {}ms",
                phase_timeout.as_millis()
            ));
        }
        let wait = HTTP_CANCEL_POLL.min(hard_deadline.saturating_sub(elapsed));
        match rx.recv_timeout(wait) {
            Ok(res) => return res,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("download connect worker terminated unexpectedly".into());
            }
        }
    }
}

fn read_body_with_idle_timeout(
    resp: ureq::http::Response<ureq::Body>,
    idle_timeout: Duration,
    cancel_flags: &[Arc<AtomicBool>],
    abort: Option<&AtomicBool>,
    mut on_chunk: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    enum DownloadChunk {
        Data(Vec<u8>),
        Eof,
        Err(String),
    }

    let (tx, rx) = std::sync::mpsc::sync_channel::<DownloadChunk>(4);
    std::thread::Builder::new()
        .name("js-dl-reader".to_owned())
        .spawn(move || {
            let mut resp = resp;
            let mut reader = resp.body_mut().as_reader();
            let mut buf = vec![0u8; READ_BUFFER_BYTES];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => {
                        let _ = tx.send(DownloadChunk::Eof);
                        break;
                    }
                    Ok(n) => {
                        if tx.send(DownloadChunk::Data(buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        let _ = tx.send(DownloadChunk::Err(e.to_string()));
                        break;
                    }
                }
            }
        })
        .map_err(|e| format!("failed to spawn download reader thread: {e}"))?;

    let mut last_data = Instant::now();
    loop {
        if is_download_cancelled(cancel_flags, abort) {
            drop(rx);
            return Err("Request cancelled".into());
        }
        let idle_elapsed = last_data.elapsed();
        if idle_elapsed >= idle_timeout {
            drop(rx);
            return Err(format!(
                "Download idle timeout: no data received for {}ms",
                idle_timeout.as_millis()
            ));
        }
        let wait = HTTP_CANCEL_POLL.min(
            idle_timeout
                .saturating_sub(idle_elapsed)
                .max(Duration::from_millis(1)),
        );
        match rx.recv_timeout(wait) {
            Ok(DownloadChunk::Data(bytes)) => {
                last_data = Instant::now();
                on_chunk(&bytes)?;
            }
            Ok(DownloadChunk::Eof) => return Ok(()),
            Ok(DownloadChunk::Err(e)) => return Err(format!("download read failed: {e}")),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err("download reader terminated unexpectedly".into());
            }
        }
    }
}

struct SpeedSample {
    window_start_ms: u64,
    window_start_loaded: u64,
    last_speed: u64,
}

struct ProgressReporter<'a> {
    cb: Option<&'a ProgressCallback>,
    started: Instant,
    session_base_loaded: u64,
    resumed: bool,
    last_emit_ms: AtomicU64,
    speed_state: Mutex<SpeedSample>,
}

impl<'a> ProgressReporter<'a> {
    fn new(cb: Option<&'a ProgressCallback>, session_base_loaded: u64, resumed: bool) -> Self {
        Self {
            cb,
            started: Instant::now(),
            session_base_loaded,
            resumed,
            last_emit_ms: AtomicU64::new(0),
            speed_state: Mutex::new(SpeedSample {
                window_start_ms: 0,
                window_start_loaded: session_base_loaded,
                last_speed: 0,
            }),
        }
    }

    fn compute_speed(&self, loaded: u64, now_ms: u64) -> u64 {
        let Ok(mut st) = self.speed_state.lock() else {
            return 0;
        };
        let dt_ms = now_ms.saturating_sub(st.window_start_ms);
        if dt_ms >= 1000 {
            let db = loaded.saturating_sub(st.window_start_loaded);
            st.last_speed = db.saturating_mul(1000) / dt_ms;
            st.window_start_ms = now_ms;
            st.window_start_loaded = loaded;
            st.last_speed
        } else if st.last_speed > 0 {
            st.last_speed
        } else {
            loaded
                .saturating_sub(self.session_base_loaded)
                .saturating_mul(1000)
                .checked_div(now_ms)
                .unwrap_or(0)
        }
    }

    fn maybe_emit(&self, loaded: u64, total: Option<u64>) {
        let Some(cb) = self.cb else {
            return;
        };
        let now_ms = self.started.elapsed().as_millis() as u64;
        let prev = self.last_emit_ms.load(Ordering::Relaxed);
        if now_ms.saturating_sub(prev) >= PROGRESS_THROTTLE_MS
            && self
                .last_emit_ms
                .compare_exchange(prev, now_ms, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
        {
            cb(DownloadProgress {
                loaded,
                total,
                speed: self.compute_speed(loaded, now_ms),
                resumed: self.resumed,
            });
        }
    }

    fn force_emit(&self, loaded: u64, total: Option<u64>) {
        let Some(cb) = self.cb else {
            return;
        };
        let now_ms = self.started.elapsed().as_millis() as u64;
        self.last_emit_ms.store(now_ms, Ordering::Release);
        cb(DownloadProgress {
            loaded,
            total,
            speed: self.compute_speed(loaded, now_ms),
            resumed: self.resumed,
        });
    }
}

pub(super) fn parse_content_range(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = header.trim().strip_prefix("bytes ")?.trim();
    let (range_part, total_str) = rest.split_once('/')?;
    let total = if total_str.trim() == "*" {
        None
    } else {
        let t = total_str.trim().parse::<u64>().ok()?;
        if t == 0 {
            return None;
        }
        Some(t)
    };
    let (start_s, end_s) = range_part.trim().split_once('-')?;
    let start = start_s.trim().parse::<u64>().ok()?;
    let end = end_s.trim().parse::<u64>().ok()?;
    if end < start {
        return None;
    }
    Some((start, end, total))
}

pub(super) fn parse_content_range_total(header: &str) -> Option<u64> {
    parse_content_range(header)?.2
}

fn is_mirror_proxy_url(url: &str) -> bool {
    let low = url.trim().to_ascii_lowercase();
    low.contains("/https://") || low.contains("/http://")
}

fn build_chunk_fetch_opts(
    base: &ParsedFetchOpts,
    original_url: &str,
    target_url: &str,
    range_start: u64,
    range_end: u64,
    if_range: Option<&str>,
) -> ParsedFetchOpts {
    let mut headers = headers_for_url(&base.headers, original_url, target_url);
    headers.push((
        "Range".to_owned(),
        format!("bytes={range_start}-{range_end}"),
    ));
    if let Some(ir) = if_range {
        headers.push(("If-Range".to_owned(), ir.to_owned()));
    }
    ParsedFetchOpts {
        method: "GET".to_owned(),
        body: None,
        body_file: None,
        multipart: None,
        headers,
        timeout_ms: base.timeout_ms,
        idle_timeout_ms: base.idle_timeout_ms,
        response_type: String::new(),
        secret_dir: base.secret_dir.clone(),
    }
}

enum ChunkOutcome {
    Done,
    RangeRejected,
    ValidatorChanged,
    Cancelled,
    Err(String),
}

enum ChunkedDownloadResult {
    Complete(DownloadResult),
    RangeRejected,
    ValidatorChanged,
}

#[allow(clippy::too_many_arguments)]
fn run_chunked_download(
    trimmed_url: &str,
    initial_final_url: &str,
    logical_url: &str,
    dest_path: &Path,
    part_path: &Path,
    meta_path: &Path,
    total: u64,
    content_type: String,
    etag: Option<String>,
    last_modified: Option<String>,
    fetch_opts: &ParsedFetchOpts,
    threads: usize,
    effective_timeout: Duration,
    cancel_flags: &[Arc<AtomicBool>],
    existing_resume: Option<DownloadResumeMeta>,
    on_progress: Option<&ProgressCallback>,
) -> Result<ChunkedDownloadResult, String> {
    let seg_count = threads.clamp(2, MAX_SEGMENT_THREADS);
    if total < seg_count as u64 {
        return Ok(ChunkedDownloadResult::RangeRejected);
    }

    crate::fs_ops::ensure_parent_dir(dest_path)?;

    let (mut meta, resumed, completed_set) = match existing_resume {
        Some(prev) if prev.chunk_size > 0 => {
            let max_chunks = chunk_count(total, prev.chunk_size);
            let mut set = BTreeSet::new();
            let mut valid_bytes = 0u64;
            for idx in prev.completed_chunks {
                if idx < max_chunks && set.insert(idx) {
                    let (s, e) = chunk_bounds(idx, prev.chunk_size, total);
                    valid_bytes = valid_bytes.saturating_add(e - s + 1);
                }
            }
            let part_len = std::fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
            if part_len != total
                && let Err(e) = std::fs::OpenOptions::new()
                    .write(true)
                    .open(part_path)
                    .and_then(|f| f.set_len(total))
            {
                return Err(format!("failed to resize partial download file: {e}"));
            }
            let m = DownloadResumeMeta {
                version: RESUME_META_VERSION,
                state: STATE_DOWNLOADING.to_owned(),
                url: logical_url.to_owned(),
                total: Some(total),
                etag: etag.clone().or(prev.etag),
                last_modified: last_modified.clone().or(prev.last_modified),
                chunk_size: prev.chunk_size,
                completed_chunks: set.iter().copied().collect(),
                downloaded_bytes: valid_bytes,
                updated_at_ms: now_unix_ms(),
            };
            let is_resumed = !set.is_empty();
            (m, is_resumed, set)
        }
        _ => {
            let chunk_size = choose_chunk_size(total, seg_count);
            if let Err(e) = std::fs::File::create(part_path).and_then(|f| f.set_len(total)) {
                let _ = std::fs::remove_file(part_path);
                return Err(format!("failed to allocate partial download file: {e}"));
            }
            let m = DownloadResumeMeta {
                version: RESUME_META_VERSION,
                state: STATE_DOWNLOADING.to_owned(),
                url: logical_url.to_owned(),
                total: Some(total),
                etag: etag.clone(),
                last_modified: last_modified.clone(),
                chunk_size,
                completed_chunks: Vec::new(),
                downloaded_bytes: 0,
                updated_at_ms: now_unix_ms(),
            };
            save_resume_meta(meta_path, &m)?;
            (m, false, BTreeSet::new())
        }
    };

    let chunk_size = meta.chunk_size;
    let total_chunks = chunk_count(total, chunk_size);
    let mut pending_chunks = VecDeque::new();
    for idx in 0..total_chunks {
        if !completed_set.contains(&idx) {
            pending_chunks.push_back(idx);
        }
    }

    let base_loaded = meta.downloaded_bytes;
    let progress = ProgressReporter::new(on_progress, base_loaded, resumed);
    if resumed {
        progress.force_emit(base_loaded, Some(total));
    }

    if pending_chunks.is_empty() {
        rename_replacing(part_path, dest_path)
            .map_err(|e| format!("failed to move downloaded file into place: {e}"))?;
        let _ = std::fs::remove_file(meta_path);
        progress.force_emit(total, Some(total));
        return Ok(ChunkedDownloadResult::Complete(DownloadResult {
            status: 200,
            status_text: "OK".into(),
            ok: true,
            path: dest_path.to_string_lossy().into_owned(),
            bytes: total,
            content_type,
            cached: false,
            resumed,
        }));
    }

    save_resume_meta(meta_path, &meta)?;

    let worker_count = seg_count.min(pending_chunks.len());
    let queue = Mutex::new(pending_chunks);
    let meta_state = Mutex::new((&mut meta, completed_set));
    let loaded = AtomicU64::new(base_loaded);
    let abort = AtomicBool::new(false);
    let range_rejected = AtomicBool::new(false);
    let validator_changed = AtomicBool::new(false);
    let first_err: Mutex<Option<String>> = Mutex::new(None);
    let active_url = Mutex::new(initial_final_url.to_owned());
    let etag_ref = etag.as_deref();
    let if_range = if_range_validator(etag_ref, last_modified.as_deref());
    let idle_timeout = resolve_download_idle_timeout(fetch_opts, effective_timeout);

    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            let queue_r = &queue;
            let meta_r = &meta_state;
            let loaded_r = &loaded;
            let abort_r = &abort;
            let range_rej_r = &range_rejected;
            let val_chg_r = &validator_changed;
            let err_r = &first_err;
            let active_url_r = &active_url;
            let progress_r = &progress;
            let if_range_r = if_range.as_deref();
            let etag_r = etag_ref;
            scope.spawn(move || {
                loop {
                    if is_download_cancelled(cancel_flags, Some(abort_r)) {
                        break;
                    }
                    let next_idx = queue_r.lock().ok().and_then(|mut q| q.pop_front());
                    let Some(chunk_idx) = next_idx else {
                        break;
                    };
                    let (start, end) = chunk_bounds(chunk_idx, chunk_size, total);
                    let chunk_len = end - start + 1;
                    let mut sub_written = 0u64;
                    let mut attempt = 0usize;
                    let mut short_continuations = 0usize;
                    let mut forced_origin = false;
                    let outcome = loop {
                        if is_download_cancelled(cancel_flags, Some(abort_r)) {
                            break ChunkOutcome::Cancelled;
                        }
                        let target_url = if forced_origin {
                            trimmed_url.to_owned()
                        } else {
                            active_url_r
                                .lock()
                                .map(|u| u.clone())
                                .unwrap_or_else(|_| trimmed_url.to_owned())
                        };
                        let range_start = start + sub_written;
                        let chunk_opts = build_chunk_fetch_opts(
                            fetch_opts,
                            trimmed_url,
                            &target_url,
                            range_start,
                            end,
                            if_range_r,
                        );
                        let req = match build_http_request(&target_url, &chunk_opts) {
                            Ok(r) => r,
                            Err(e) => break ChunkOutcome::Err(e),
                        };
                        let agent =
                            crate::http::download_agent(idle_timeout, effective_timeout, false);
                        let resp = match run_download_request_cancellable(
                            agent,
                            req,
                            idle_timeout,
                            cancel_flags,
                            Some(abort_r),
                        ) {
                            Ok(r) => r,
                            Err(e) => {
                                if is_download_cancelled(cancel_flags, Some(abort_r)) {
                                    break ChunkOutcome::Cancelled;
                                }
                                if attempt < MAX_CHUNK_RETRIES {
                                    let delay =
                                        Duration::from_millis(CHUNK_RETRY_BACKOFF_MS[attempt]);
                                    attempt += 1;
                                    if !sleep_cancellable(delay, cancel_flags, Some(abort_r)) {
                                        break ChunkOutcome::Cancelled;
                                    }
                                    continue;
                                }
                                break ChunkOutcome::Err(e);
                            }
                        };
                        let status_u16 = resp.status().as_u16();
                        if status_u16 == 200 {
                            if if_range_r.is_some()
                                && header_string(&resp, "etag")
                                    .as_deref()
                                    .is_some_and(|e| etag_r != Some(e))
                            {
                                break ChunkOutcome::ValidatorChanged;
                            }
                            break ChunkOutcome::RangeRejected;
                        }
                        if (status_u16 == 401 || status_u16 == 403)
                            && !forced_origin
                            && target_url != trimmed_url
                        {
                            forced_origin = true;
                            continue;
                        }
                        if status_u16 != 206 {
                            if (status_u16 == 429 || status_u16 >= 500)
                                && attempt < MAX_CHUNK_RETRIES
                            {
                                let delay = Duration::from_millis(CHUNK_RETRY_BACKOFF_MS[attempt]);
                                attempt += 1;
                                if !sleep_cancellable(delay, cancel_flags, Some(abort_r)) {
                                    break ChunkOutcome::Cancelled;
                                }
                                continue;
                            }
                            break ChunkOutcome::Err(format!(
                                "chunk {chunk_idx} HTTP {status_u16}"
                            ));
                        }
                        let Some(cr) = header_string(&resp, "content-range") else {
                            break ChunkOutcome::RangeRejected;
                        };
                        let Some((cr_start, cr_end, cr_total)) = parse_content_range(&cr) else {
                            break ChunkOutcome::RangeRejected;
                        };
                        if cr_end > end {
                            break ChunkOutcome::RangeRejected;
                        }
                        if cr_start != range_start || cr_total.is_some_and(|ct| ct != total) {
                            break ChunkOutcome::ValidatorChanged;
                        }
                        if let Some(re) = header_string(&resp, "etag")
                            && let Some(expected_etag) = etag_r
                            && re != expected_etag
                        {
                            break ChunkOutcome::ValidatorChanged;
                        }
                        if forced_origin {
                            let redirected = resp.get_uri().to_string();
                            if !redirected.is_empty()
                                && let Ok(mut u) = active_url_r.lock()
                            {
                                *u = redirected;
                            }
                            forced_origin = false;
                        }

                        let mut file = match std::fs::OpenOptions::new().write(true).open(part_path)
                        {
                            Ok(f) => f,
                            Err(e) => {
                                break ChunkOutcome::Err(format!(
                                    "failed to open partial file: {e}"
                                ));
                            }
                        };
                        if let Err(e) = file.seek(SeekFrom::Start(range_start)) {
                            break ChunkOutcome::Err(format!("failed to seek partial file: {e}"));
                        }
                        let mut writer = BufWriter::with_capacity(WRITE_BUFFER_BYTES, file);
                        let expected_rem = cr_end - range_start + 1;
                        let mut this_attempt_written = 0u64;
                        let read_res = read_body_with_idle_timeout(
                            resp,
                            idle_timeout,
                            cancel_flags,
                            Some(abort_r),
                            |chunk| {
                                let next_att =
                                    this_attempt_written.saturating_add(chunk.len() as u64);
                                if next_att > expected_rem {
                                    return Err("segment overflow".into());
                                }
                                writer
                                    .write_all(chunk)
                                    .map_err(|e| format!("failed to write partial file: {e}"))?;
                                this_attempt_written = next_att;
                                let cur = loaded_r.fetch_add(chunk.len() as u64, Ordering::AcqRel)
                                    + chunk.len() as u64;
                                progress_r.maybe_emit(cur, Some(total));
                                Ok(())
                            },
                        );
                        let flush_res = writer
                            .flush()
                            .map_err(|e| format!("failed to flush partial file: {e}"));
                        drop(writer);

                        sub_written = sub_written.saturating_add(this_attempt_written);
                        if let Err(e) = read_res {
                            if is_download_cancelled(cancel_flags, Some(abort_r)) {
                                break ChunkOutcome::Cancelled;
                            }
                            if attempt < MAX_CHUNK_RETRIES {
                                let delay = Duration::from_millis(CHUNK_RETRY_BACKOFF_MS[attempt]);
                                attempt += 1;
                                if !sleep_cancellable(delay, cancel_flags, Some(abort_r)) {
                                    break ChunkOutcome::Cancelled;
                                }
                                continue;
                            }
                            break ChunkOutcome::Err(e);
                        }
                        if let Err(e) = flush_res {
                            break ChunkOutcome::Err(e);
                        }
                        if sub_written < chunk_len {
                            if cr_end < end
                                && this_attempt_written == expected_rem
                                && short_continuations < MAX_SHORT_RANGE_CONTINUATIONS
                            {
                                short_continuations += 1;
                                continue;
                            }
                            if attempt < MAX_CHUNK_RETRIES {
                                let delay = Duration::from_millis(CHUNK_RETRY_BACKOFF_MS[attempt]);
                                attempt += 1;
                                if !sleep_cancellable(delay, cancel_flags, Some(abort_r)) {
                                    break ChunkOutcome::Cancelled;
                                }
                                continue;
                            }
                            break ChunkOutcome::Err(format!(
                                "chunk {chunk_idx} truncated ({sub_written}/{chunk_len})"
                            ));
                        }
                        break ChunkOutcome::Done;
                    };

                    match outcome {
                        ChunkOutcome::Done => {
                            if let Ok(mut guard) = meta_r.lock() {
                                let (m, set) = &mut *guard;
                                if set.insert(chunk_idx) {
                                    m.completed_chunks = set.iter().copied().collect();
                                    m.downloaded_bytes =
                                        m.downloaded_bytes.saturating_add(chunk_len);
                                    m.updated_at_ms = now_unix_ms();
                                    let _ = save_resume_meta(meta_path, m);
                                }
                            }
                        }
                        ChunkOutcome::RangeRejected => {
                            range_rej_r.store(true, Ordering::Release);
                            abort_r.store(true, Ordering::Release);
                            break;
                        }
                        ChunkOutcome::ValidatorChanged => {
                            val_chg_r.store(true, Ordering::Release);
                            abort_r.store(true, Ordering::Release);
                            break;
                        }
                        ChunkOutcome::Cancelled => {
                            abort_r.store(true, Ordering::Release);
                            break;
                        }
                        ChunkOutcome::Err(msg) => {
                            if let Ok(mut g) = err_r.lock()
                                && g.is_none()
                            {
                                *g = Some(msg);
                            }
                            abort_r.store(true, Ordering::Release);
                            break;
                        }
                    }
                }
            });
        }
    });

    if validator_changed.load(Ordering::Acquire) {
        cleanup_part_files(part_path, meta_path);
        return Ok(ChunkedDownloadResult::ValidatorChanged);
    }
    if range_rejected.load(Ordering::Acquire) {
        cleanup_part_files(part_path, meta_path);
        return Ok(ChunkedDownloadResult::RangeRejected);
    }
    if cancel_flags.iter().any(|f| f.load(Ordering::Acquire)) {
        let _ = save_resume_meta(meta_path, &meta);
        return Err("Request cancelled".into());
    }
    if let Ok(mut g) = first_err.lock()
        && let Some(msg) = g.take()
    {
        let _ = save_resume_meta(meta_path, &meta);
        return Err(msg);
    }

    let all_done = meta.completed_chunks.len() as u32 == total_chunks;
    if !all_done {
        let _ = save_resume_meta(meta_path, &meta);
        return Err("download incomplete".into());
    }

    rename_replacing(part_path, dest_path)
        .map_err(|e| format!("failed to move downloaded file into place: {e}"))?;
    let _ = std::fs::remove_file(meta_path);
    progress.force_emit(total, Some(total));
    Ok(ChunkedDownloadResult::Complete(DownloadResult {
        status: 200,
        status_text: "OK".into(),
        ok: true,
        path: dest_path.to_string_lossy().into_owned(),
        bytes: total,
        content_type,
        cached: false,
        resumed,
    }))
}

#[allow(clippy::too_many_arguments)]
fn stream_response_to_part(
    resp: ureq::http::Response<ureq::Body>,
    status_u16: u16,
    status_text: String,
    content_type: String,
    logical_url: &str,
    dest_path: &Path,
    part_path: &Path,
    meta_path: &Path,
    start_offset: u64,
    total_len: Option<u64>,
    accept_ranges: bool,
    etag: Option<String>,
    last_modified: Option<String>,
    max_bytes: u64,
    quota_cap: Option<(u64, u64)>,
    idle_timeout: Duration,
    cancel_flags: &[Arc<AtomicBool>],
    on_progress: Option<&ProgressCallback>,
) -> Result<DownloadResult, String> {
    crate::fs_ops::ensure_parent_dir(dest_path)?;
    let resumed = start_offset > 0;
    let file = if resumed {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .open(part_path)
            .map_err(|e| format!("failed to open partial download file: {e}"))?;
        f.seek(SeekFrom::Start(start_offset))
            .map_err(|e| format!("failed to seek partial download file: {e}"))?;
        f
    } else {
        std::fs::File::create(part_path)
            .map_err(|e| format!("failed to create partial download file: {e}"))?
    };

    let mut meta = DownloadResumeMeta {
        version: RESUME_META_VERSION,
        state: STATE_DOWNLOADING.to_owned(),
        url: logical_url.to_owned(),
        total: total_len,
        etag,
        last_modified,
        chunk_size: 0,
        completed_chunks: Vec::new(),
        downloaded_bytes: start_offset,
        updated_at_ms: now_unix_ms(),
    };
    if accept_ranges {
        let _ = save_resume_meta(meta_path, &meta);
    }

    let progress = ProgressReporter::new(on_progress, start_offset, resumed);
    if resumed {
        progress.force_emit(start_offset, total_len);
    }

    let mut written = start_offset;
    let mut since_flush = 0u64;
    let mut permanent_err = false;
    let mut writer = BufWriter::with_capacity(WRITE_BUFFER_BYTES, file);
    let write_res: Result<(), String> =
        read_body_with_idle_timeout(resp, idle_timeout, cancel_flags, None, |chunk| {
            written = written.saturating_add(chunk.len() as u64);
            if written > max_bytes {
                permanent_err = true;
                return Err(format!("download exceeds {max_bytes} bytes limit"));
            }
            if let Some((rem, total_limit)) = quota_cap
                && written > rem
            {
                permanent_err = true;
                return Err(format!(
                    "extension dataDir quota exceeded ({total_limit} bytes limit)"
                ));
            }
            writer
                .write_all(chunk)
                .map_err(|e| format!("failed to write download file: {e}"))?;
            since_flush = since_flush.saturating_add(chunk.len() as u64);
            if since_flush >= SINGLE_STREAM_FLUSH_INTERVAL_BYTES {
                writer
                    .flush()
                    .map_err(|e| format!("failed to flush download file: {e}"))?;
                since_flush = 0;
                if accept_ranges {
                    meta.downloaded_bytes = written;
                    meta.updated_at_ms = now_unix_ms();
                    let _ = save_resume_meta(meta_path, &meta);
                }
            }
            progress.maybe_emit(written, total_len);
            Ok(())
        });
    let flush_res = writer
        .flush()
        .map_err(|e| format!("failed to flush download file: {e}"));
    drop(writer);

    let persist_or_clean = |written_now: u64, is_permanent: bool| {
        if !is_permanent && accept_ranges && written_now > 0 {
            let mut m = meta.clone();
            m.downloaded_bytes = written_now;
            m.updated_at_ms = now_unix_ms();
            let _ = save_resume_meta(meta_path, &m);
        } else {
            cleanup_part_files(part_path, meta_path);
        }
    };

    if let Err(e) = write_res {
        persist_or_clean(written, permanent_err);
        return Err(e);
    }
    if let Err(e) = flush_res {
        persist_or_clean(written, false);
        return Err(e);
    }
    if let Some(expected) = total_len
        && written < expected
    {
        persist_or_clean(written, false);
        return Err(format!(
            "download truncated: received {written} of {expected} bytes"
        ));
    }
    if cancel_flags.iter().any(|f| f.load(Ordering::Acquire)) {
        persist_or_clean(written, false);
        return Err("Request cancelled".into());
    }

    if let Err(e) = rename_replacing(part_path, dest_path) {
        persist_or_clean(written, false);
        return Err(format!("failed to move downloaded file into place: {e}"));
    }
    let _ = std::fs::remove_file(meta_path);

    let final_status = if status_u16 == 206 { 200 } else { status_u16 };
    let final_reason = if status_u16 == 206 {
        "OK".to_owned()
    } else {
        status_text
    };
    progress.force_emit(written, total_len.or(Some(written)));
    Ok(DownloadResult {
        status: final_status,
        status_text: final_reason,
        ok: true,
        path: dest_path.to_string_lossy().into_owned(),
        bytes: written,
        content_type,
        cached: false,
        resumed,
    })
}

fn check_size_limits(
    total_len: Option<u64>,
    max_bytes: u64,
    quota_cap: Option<(u64, u64)>,
    part_path: &Path,
    meta_path: &Path,
) -> Result<(), String> {
    if let Some(total) = total_len {
        if total > max_bytes {
            cleanup_part_files(part_path, meta_path);
            return Err(format!("download exceeds {max_bytes} bytes limit"));
        }
        if let Some((rem, total_limit)) = quota_cap
            && total > rem
        {
            cleanup_part_files(part_path, meta_path);
            return Err(format!(
                "extension dataDir quota exceeded ({total_limit} bytes limit)"
            ));
        }
    }
    Ok(())
}

pub(super) fn current_data_dir_quota() -> Option<(PathBuf, u64)> {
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

pub(super) fn current_cache_dir_quota() -> Option<(PathBuf, u64)> {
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

pub(super) fn current_download_secret_dir(
    data_dir_quota: Option<&(PathBuf, u64)>,
) -> Option<PathBuf> {
    if let Some((secret_dir, _)) = crate::current_secret_storage_target() {
        return Some(secret_dir);
    }
    data_dir_quota.and_then(|(dd, _)| dd.parent()?.parent().map(|p| p.join("secret_storage")))
}

fn file_size_or_zero(path: &Path) -> u64 {
    std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map_or(0, |m| m.len())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn execute_single_download(
    url: &str,
    logical_url: &str,
    dest_raw: &str,
    fetch_opts: &ParsedFetchOpts,
    overwrite: bool,
    resume: bool,
    max_bytes: u64,
    effective_timeout: Duration,
    cancel_flags: &[Arc<AtomicBool>],
    data_dir_quota: Option<&(PathBuf, u64)>,
    cache_dir_quota: Option<&(PathBuf, u64)>,
    secret_dir: Option<&Path>,
    threads: usize,
    on_progress: Option<&ProgressCallback>,
) -> Result<DownloadResult, String> {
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
    let (part_path, meta_path) = part_paths(&dest_path)?;
    let _active_guard = ActiveDownloadGuard::try_acquire(&dest_path)?;
    if let Some(parent) = dest_path.parent() {
        let dest_name = dest_path.file_name().and_then(|n| n.to_str());
        let _ = sweep_stale_parts_in_dir(
            parent,
            dest_name,
            now_unix_ms(),
            STALE_PART_TTL_MS,
            ORPHAN_PART_TTL_MS,
        );
    }

    if !overwrite
        && let Ok(meta) = std::fs::metadata(&dest_path)
        && meta.is_file()
        && meta.len() > 0
    {
        cleanup_part_files(&part_path, &meta_path);
        return Ok(DownloadResult {
            status: 0,
            status_text: "Cached".into(),
            ok: true,
            path: dest_str,
            bytes: meta.len(),
            content_type: String::new(),
            cached: true,
            resumed: false,
        });
    }

    let quota_target = data_dir_quota
        .filter(|(dir, _)| crate::storage::path_is_inside_dir(&dest_path, dir))
        .or_else(|| {
            cache_dir_quota.filter(|(dir, _)| crate::storage::path_is_inside_dir(&dest_path, dir))
        });
    let quota_cap = if let Some((target_dir, max_total_bytes)) = quota_target {
        let existing_dir_bytes = crate::storage::dir_size_bytes(target_dir);
        let reclaimable = file_size_or_zero(&dest_path)
            .saturating_add(file_size_or_zero(&part_path))
            .saturating_add(file_size_or_zero(&meta_path));
        let base_used = existing_dir_bytes.saturating_sub(reclaimable);
        if base_used >= *max_total_bytes {
            cleanup_part_files(&part_path, &meta_path);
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

    let idle_timeout = resolve_download_idle_timeout(fetch_opts, effective_timeout);
    let can_segment_base = threads > 1
        && !is_mirror_proxy_url(trimmed_url)
        && fetch_opts.method == "GET"
        && fetch_opts.body.is_none()
        && fetch_opts.body_file.is_none()
        && fetch_opts.multipart.is_none();
    let is_plain_get = fetch_opts.method == "GET"
        && fetch_opts.body.is_none()
        && fetch_opts.body_file.is_none()
        && fetch_opts.multipart.is_none();

    let mut existing_meta = if resume && is_plain_get {
        load_resume_meta(&part_path, &meta_path)
    } else {
        cleanup_part_files(&part_path, &meta_path);
        None
    };

    if let Some(prev) = existing_meta.take() {
        let part_len = file_size_or_zero(&part_path);
        if prev.chunk_size > 0 && can_segment_base {
            // Probe with Range: bytes=0-0 to verify validator & obtain final redirected URL.
            let probe_opts =
                build_chunk_fetch_opts(fetch_opts, trimmed_url, trimmed_url, 0, 0, None);
            let probe_req = build_http_request(trimmed_url, &probe_opts)?;
            let probe_agent = crate::http::download_agent(idle_timeout, effective_timeout, false);
            let probe_resp = run_download_request_cancellable(
                probe_agent,
                probe_req,
                idle_timeout,
                cancel_flags,
                None,
            )?;
            let status = probe_resp.status();
            let status_u16 = status.as_u16();
            let status_text = status.canonical_reason().unwrap_or_default().to_owned();
            let content_type = header_string(&probe_resp, "content-type").unwrap_or_default();
            let etag = header_string(&probe_resp, "etag");
            let last_modified = header_string(&probe_resp, "last-modified");
            let final_url = probe_resp.get_uri().to_string();

            if status_u16 == 206 {
                let probe_total = header_string(&probe_resp, "content-range")
                    .and_then(|cr| parse_content_range_total(&cr));
                check_size_limits(probe_total, max_bytes, quota_cap, &part_path, &meta_path)?;
                if let Some(total) = probe_total
                    && can_resume_meta(
                        &prev,
                        logical_url,
                        Some(total),
                        etag.as_deref(),
                        last_modified.as_deref(),
                    )
                {
                    drop(probe_resp);
                    match run_chunked_download(
                        trimmed_url,
                        if final_url.is_empty() {
                            trimmed_url
                        } else {
                            &final_url
                        },
                        logical_url,
                        &dest_path,
                        &part_path,
                        &meta_path,
                        total,
                        content_type,
                        etag,
                        last_modified,
                        fetch_opts,
                        threads,
                        effective_timeout,
                        cancel_flags,
                        Some(prev),
                        on_progress,
                    )? {
                        ChunkedDownloadResult::Complete(res) => return Ok(res),
                        ChunkedDownloadResult::ValidatorChanged
                        | ChunkedDownloadResult::RangeRejected => {}
                    }
                } else {
                    cleanup_part_files(&part_path, &meta_path);
                    drop(probe_resp);
                }
            } else if status.is_success() {
                cleanup_part_files(&part_path, &meta_path);
                let total_len = header_string(&probe_resp, "content-length")
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|&n| n > 0);
                let accept_ranges = header_string(&probe_resp, "accept-ranges")
                    .is_some_and(|s| s.eq_ignore_ascii_case("bytes"));
                let encoded = header_string(&probe_resp, "content-encoding")
                    .is_some_and(|v| !v.eq_ignore_ascii_case("identity"));
                check_size_limits(total_len, max_bytes, quota_cap, &part_path, &meta_path)?;
                if can_segment_base
                    && !encoded
                    && accept_ranges
                    && let Some(total) = total_len
                    && total >= min_segment_bytes()
                {
                    drop(probe_resp);
                    if let ChunkedDownloadResult::Complete(res) = run_chunked_download(
                        trimmed_url,
                        if final_url.is_empty() {
                            trimmed_url
                        } else {
                            &final_url
                        },
                        logical_url,
                        &dest_path,
                        &part_path,
                        &meta_path,
                        total,
                        content_type.clone(),
                        etag.clone(),
                        last_modified.clone(),
                        fetch_opts,
                        threads,
                        effective_timeout,
                        cancel_flags,
                        None,
                        on_progress,
                    )? {
                        return Ok(res);
                    }
                } else {
                    return stream_response_to_part(
                        probe_resp,
                        status_u16,
                        status_text,
                        content_type,
                        logical_url,
                        &dest_path,
                        &part_path,
                        &meta_path,
                        0,
                        total_len,
                        accept_ranges,
                        etag,
                        last_modified,
                        max_bytes,
                        quota_cap,
                        idle_timeout,
                        cancel_flags,
                        on_progress,
                    );
                }
            } else {
                // Keep partial state on transient 5xx/429; clean up on permanent 4xx.
                if (400..500).contains(&status_u16) && status_u16 != 429 {
                    cleanup_part_files(&part_path, &meta_path);
                }
                return Ok(DownloadResult {
                    status: status_u16,
                    status_text,
                    ok: false,
                    path: dest_str,
                    bytes: 0,
                    content_type,
                    cached: false,
                    resumed: false,
                });
            }
        } else if prev.chunk_size == 0 && part_len > 0 && prev.url == logical_url {
            let mut r_headers = headers_for_url(&fetch_opts.headers, trimmed_url, trimmed_url);
            r_headers.push(("Range".to_owned(), format!("bytes={part_len}-")));
            if let Some(ir) =
                if_range_validator(prev.etag.as_deref(), prev.last_modified.as_deref())
            {
                r_headers.push(("If-Range".to_owned(), ir));
            }
            let r_opts = ParsedFetchOpts {
                method: "GET".to_owned(),
                body: None,
                body_file: None,
                multipart: None,
                headers: r_headers,
                timeout_ms: fetch_opts.timeout_ms,
                idle_timeout_ms: fetch_opts.idle_timeout_ms,
                response_type: String::new(),
                secret_dir: fetch_opts.secret_dir.clone(),
            };
            let req = build_http_request(trimmed_url, &r_opts)?;
            let agent = crate::http::download_agent(idle_timeout, effective_timeout, false);
            let resp =
                run_download_request_cancellable(agent, req, idle_timeout, cancel_flags, None)?;
            let status = resp.status();
            let status_u16 = status.as_u16();
            let status_text = status.canonical_reason().unwrap_or_default().to_owned();
            let content_type = header_string(&resp, "content-type").unwrap_or_default();
            let etag = header_string(&resp, "etag");
            let last_modified = header_string(&resp, "last-modified");

            if status_u16 == 206 {
                let cr =
                    header_string(&resp, "content-range").and_then(|s| parse_content_range(&s));
                let cr_total = cr.and_then(|(_, _, t)| t);
                let cr_ok = cr.is_some_and(|(s, _, _)| s == part_len)
                    && can_resume_meta(
                        &prev,
                        logical_url,
                        cr_total,
                        etag.as_deref().or(prev.etag.as_deref()),
                        last_modified.as_deref().or(prev.last_modified.as_deref()),
                    );
                if cr_ok {
                    check_size_limits(cr_total, max_bytes, quota_cap, &part_path, &meta_path)?;
                    return stream_response_to_part(
                        resp,
                        status_u16,
                        status_text,
                        content_type,
                        logical_url,
                        &dest_path,
                        &part_path,
                        &meta_path,
                        part_len,
                        cr_total,
                        true,
                        etag.or(prev.etag),
                        last_modified.or(prev.last_modified),
                        max_bytes,
                        quota_cap,
                        idle_timeout,
                        cancel_flags,
                        on_progress,
                    );
                }
                cleanup_part_files(&part_path, &meta_path);
            } else if status.is_success() {
                cleanup_part_files(&part_path, &meta_path);
                let total_len = header_string(&resp, "content-length")
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|&n| n > 0);
                let accept_ranges = header_string(&resp, "accept-ranges")
                    .is_some_and(|s| s.eq_ignore_ascii_case("bytes"));
                check_size_limits(total_len, max_bytes, quota_cap, &part_path, &meta_path)?;
                return stream_response_to_part(
                    resp,
                    status_u16,
                    status_text,
                    content_type,
                    logical_url,
                    &dest_path,
                    &part_path,
                    &meta_path,
                    0,
                    total_len,
                    accept_ranges,
                    etag,
                    last_modified,
                    max_bytes,
                    quota_cap,
                    idle_timeout,
                    cancel_flags,
                    on_progress,
                );
            } else if status_u16 == 416 {
                cleanup_part_files(&part_path, &meta_path);
            } else {
                if (400..500).contains(&status_u16) && status_u16 != 429 {
                    cleanup_part_files(&part_path, &meta_path);
                }
                return Ok(DownloadResult {
                    status: status_u16,
                    status_text,
                    ok: false,
                    path: dest_str,
                    bytes: 0,
                    content_type,
                    cached: false,
                    resumed: false,
                });
            }
        } else {
            cleanup_part_files(&part_path, &meta_path);
        }
    }

    // Fresh download path (single initial GET).
    let req = build_http_request(trimmed_url, fetch_opts)?;
    let agent = crate::http::download_agent(idle_timeout, effective_timeout, false);
    let mut resp = run_download_request_cancellable(agent, req, idle_timeout, cancel_flags, None)?;
    let mut status = resp.status();
    let mut status_u16 = status.as_u16();
    let mut status_text = status.canonical_reason().unwrap_or_default().to_owned();
    let mut content_type = header_string(&resp, "content-type").unwrap_or_default();
    let mut total_len = header_string(&resp, "content-length")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&n| n > 0);
    let mut accept_ranges =
        header_string(&resp, "accept-ranges").is_some_and(|s| s.eq_ignore_ascii_case("bytes"));
    let encoded = header_string(&resp, "content-encoding")
        .is_some_and(|v| !v.eq_ignore_ascii_case("identity"));
    let mut etag = header_string(&resp, "etag");
    let mut last_modified = header_string(&resp, "last-modified");
    let final_url = resp.get_uri().to_string();

    if !status.is_success() {
        return Ok(DownloadResult {
            status: status_u16,
            status_text,
            ok: false,
            path: dest_str,
            bytes: 0,
            content_type,
            cached: false,
            resumed: false,
        });
    }

    check_size_limits(total_len, max_bytes, quota_cap, &part_path, &meta_path)?;

    if can_segment_base
        && !encoded
        && accept_ranges
        && let Some(total) = total_len
        && total >= min_segment_bytes()
    {
        drop(resp);
        match run_chunked_download(
            trimmed_url,
            if final_url.is_empty() {
                trimmed_url
            } else {
                &final_url
            },
            logical_url,
            &dest_path,
            &part_path,
            &meta_path,
            total,
            content_type.clone(),
            etag.clone(),
            last_modified.clone(),
            fetch_opts,
            threads,
            effective_timeout,
            cancel_flags,
            None,
            on_progress,
        )? {
            ChunkedDownloadResult::Complete(res) => return Ok(res),
            ChunkedDownloadResult::RangeRejected | ChunkedDownloadResult::ValidatorChanged => {
                // Fall back to single-stream download.
                let retry_req = build_http_request(trimmed_url, fetch_opts)?;
                let retry_agent =
                    crate::http::download_agent(idle_timeout, effective_timeout, false);
                resp = run_download_request_cancellable(
                    retry_agent,
                    retry_req,
                    idle_timeout,
                    cancel_flags,
                    None,
                )?;
                status = resp.status();
                status_u16 = status.as_u16();
                status_text = status.canonical_reason().unwrap_or_default().to_owned();
                content_type = header_string(&resp, "content-type").unwrap_or_default();
                total_len = header_string(&resp, "content-length")
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|&n| n > 0);
                accept_ranges = header_string(&resp, "accept-ranges")
                    .is_some_and(|s| s.eq_ignore_ascii_case("bytes"));
                etag = header_string(&resp, "etag");
                last_modified = header_string(&resp, "last-modified");
                if !status.is_success() {
                    return Ok(DownloadResult {
                        status: status_u16,
                        status_text,
                        ok: false,
                        path: dest_str,
                        bytes: 0,
                        content_type,
                        cached: false,
                        resumed: false,
                    });
                }
                check_size_limits(total_len, max_bytes, quota_cap, &part_path, &meta_path)?;
            }
        }
    }

    stream_response_to_part(
        resp,
        status_u16,
        status_text,
        content_type,
        logical_url,
        &dest_path,
        &part_path,
        &meta_path,
        0,
        total_len,
        accept_ranges,
        etag,
        last_modified,
        max_bytes,
        quota_cap,
        idle_timeout,
        cancel_flags,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn execute_download_with_candidates(
    urls: &[String],
    logical_url: &str,
    dest_raw: &str,
    fetch_opts: &ParsedFetchOpts,
    overwrite: bool,
    resume: bool,
    max_bytes: u64,
    effective_timeout: Duration,
    cancel_flags: &[Arc<AtomicBool>],
    data_dir_quota: Option<&(PathBuf, u64)>,
    cache_dir_quota: Option<&(PathBuf, u64)>,
    secret_dir: Option<&Path>,
    threads: usize,
    on_progress: Option<&ProgressCallback>,
) -> Result<DownloadResult, String> {
    let mut last_res: Option<Result<DownloadResult, String>> = None;
    for (idx, candidate) in urls.iter().enumerate() {
        if cancel_flags.iter().any(|f| f.load(Ordering::Acquire)) {
            return Err("Request cancelled".into());
        }
        mioclip_core::diag_log::info(
            "download",
            &format!(
                "trying candidate ({}/{}) url={candidate}",
                idx + 1,
                urls.len()
            ),
        );
        let res = execute_single_download(
            candidate,
            logical_url,
            dest_raw,
            fetch_opts,
            overwrite,
            resume,
            max_bytes,
            effective_timeout,
            cancel_flags,
            data_dir_quota,
            cache_dir_quota,
            secret_dir,
            threads,
            on_progress,
        );
        match res {
            Ok(ref r) if r.ok || r.cached => return res,
            Err(ref e) if e == "Request cancelled" => return res,
            Ok(ref r) => {
                mioclip_core::diag_log::warn(
                    "download",
                    &format!("candidate HTTP {} ({candidate})", r.status),
                );
                last_res = Some(res);
            }
            Err(ref e) => {
                mioclip_core::diag_log::warn(
                    "download",
                    &format!("candidate failed ({candidate}): {e}"),
                );
                last_res = Some(res);
            }
        }
    }
    last_res.unwrap_or_else(|| Err("no download URL candidates".into()))
}

#[cfg(test)]
mod tests {
    use super::{
        DownloadResumeMeta, STATE_DOWNLOADING, can_resume_meta, is_mirror_proxy_url,
        parse_content_range, parse_content_range_total, url_origin_key,
    };

    #[test]
    fn parse_content_range_total_validates_headers() {
        assert_eq!(parse_content_range_total("bytes 0-0/1024"), Some(1024));
        assert_eq!(
            parse_content_range_total("bytes 100-199/65536"),
            Some(65536)
        );
        assert_eq!(parse_content_range_total("bytes 0-0/*"), None);
        assert_eq!(parse_content_range_total("bytes 0-0/0"), None);
        assert_eq!(parse_content_range_total("invalid"), None);
        assert_eq!(
            parse_content_range("bytes 512-1023/2048"),
            Some((512, 1023, Some(2048)))
        );
    }

    #[test]
    fn model_download_and_storage_limits_support_large_models() {
        assert_eq!(super::MAX_DOWNLOAD_BYTES, 2 * 1024 * 1024 * 1024);
        assert_eq!(crate::storage::MAX_DATA_DIR_BYTES, 4 * 1024 * 1024 * 1024);
        assert_eq!(
            crate::archive_ops::MAX_ARCHIVE_BYTES,
            4 * 1024 * 1024 * 1024
        );
        assert_eq!(
            crate::archive_ops::MAX_ARCHIVE_ENTRY_BYTES,
            2 * 1024 * 1024 * 1024
        );
        assert_eq!(crate::fs_ops::MAX_COPY_FILE_BYTES, 2 * 1024 * 1024 * 1024);
    }

    #[test]
    fn can_resume_meta_checks_url_size_and_validators() {
        let meta = DownloadResumeMeta {
            version: 1,
            state: STATE_DOWNLOADING.into(),
            url: "https://example.com/model.bin".into(),
            total: Some(1024),
            etag: Some("\"v1\"".into()),
            last_modified: None,
            chunk_size: 256,
            completed_chunks: vec![0, 1],
            downloaded_bytes: 512,
            updated_at_ms: 1,
        };
        assert!(can_resume_meta(
            &meta,
            "https://example.com/model.bin",
            Some(1024),
            Some("\"v1\""),
            None
        ));
        assert!(!can_resume_meta(
            &meta,
            "https://example.com/model.bin",
            Some(1024),
            Some("\"v2\""),
            None
        ));
        assert!(!can_resume_meta(
            &meta,
            "https://example.com/model.bin",
            Some(2048),
            Some("\"v1\""),
            None
        ));
        assert!(!can_resume_meta(
            &meta,
            "https://example.com/other.bin",
            Some(1024),
            Some("\"v1\""),
            None
        ));
    }

    #[test]
    fn url_origin_key_distinguishes_hosts() {
        assert_eq!(
            url_origin_key("https://github.com/a/b"),
            url_origin_key("https://GITHUB.COM/c/d")
        );
        assert_ne!(
            url_origin_key("https://github.com/a/b"),
            url_origin_key("https://objects.githubusercontent.com/a/b")
        );
    }

    #[test]
    fn sweep_stale_parts_cleans_expired_orphans_and_completed_but_keeps_fresh() {
        let dir = std::env::temp_dir().join(format!("mioclip-part-gc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let now = super::now_unix_ms();

        // 1. Expired (8 days old) -> removed.
        let exp_part = dir.join(".old.bin.mioclip.part");
        let exp_meta = dir.join(".old.bin.mioclip.part.json");
        std::fs::write(&exp_part, b"old").unwrap();
        std::fs::write(
            &exp_meta,
            serde_json::json!({
                "version": 1,
                "state": "downloading",
                "url": "https://example.com/old.bin",
                "chunkSize": 0,
                "downloadedBytes": 3,
                "updatedAtMs": now - (8 * 24 * 60 * 60 * 1000)
            })
            .to_string(),
        )
        .unwrap();

        // 2. Corrupt meta -> removed.
        let bad_part = dir.join(".bad.bin.mioclip.part");
        let bad_meta = dir.join(".bad.bin.mioclip.part.json");
        std::fs::write(&bad_part, b"bad").unwrap();
        std::fs::write(&bad_meta, b"{not-json").unwrap();

        // 3. Completed destination with stale leftover (2 hours old) -> removed.
        let done_dest = dir.join("done.bin");
        let done_part = dir.join(".done.bin.mioclip.part");
        let done_meta = dir.join(".done.bin.mioclip.part.json");
        std::fs::write(&done_dest, b"complete").unwrap();
        std::fs::write(&done_part, b"leftover").unwrap();
        std::fs::write(
            &done_meta,
            serde_json::json!({
                "version": 1,
                "state": "downloading",
                "url": "https://example.com/done.bin",
                "chunkSize": 0,
                "downloadedBytes": 8,
                "updatedAtMs": now - (2 * 60 * 60 * 1000)
            })
            .to_string(),
        )
        .unwrap();

        // 4. Orphan .part (no .part.json) with TTL=0 for test -> removed.
        let orphan_part = dir.join(".orphan.bin.mioclip.part");
        std::fs::write(&orphan_part, b"orphan").unwrap();

        // 5. Fresh (1 minute old) -> kept.
        let fresh_part = dir.join(".fresh.bin.mioclip.part");
        let fresh_meta = dir.join(".fresh.bin.mioclip.part.json");
        std::fs::write(&fresh_part, b"fresh").unwrap();
        std::fs::write(
            &fresh_meta,
            serde_json::json!({
                "version": 1,
                "state": "downloading",
                "url": "https://example.com/fresh.bin",
                "chunkSize": 0,
                "downloadedBytes": 5,
                "updatedAtMs": now - 60_000
            })
            .to_string(),
        )
        .unwrap();

        // Sweep with orphan_ttl_ms = 0 so orphan test is deterministic without sleeping.
        let removed_old =
            super::sweep_stale_parts_in_dir(&dir, None, now, super::STALE_PART_TTL_MS, 0);
        assert!(removed_old >= 4, "expected >=4 removed, got {removed_old}");
        assert!(!exp_part.exists() && !exp_meta.exists());
        assert!(!bad_part.exists() && !bad_meta.exists());
        assert!(done_dest.exists() && !done_part.exists() && !done_meta.exists());
        assert!(!orphan_part.exists());
        assert!(fresh_part.exists() && fresh_meta.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn is_mirror_proxy_url_detects_wrapped_proxy_urls() {
        assert!(is_mirror_proxy_url(
            "https://gh-proxy.com/https://github.com/kevinzhow/mili-tts/releases/download/v0.2.0/mili-tts-zh-suqing-q8_0.gguf"
        ));
        assert!(is_mirror_proxy_url(
            "https://gh-proxy.org/https://github.com/mioclip/mioclip-extensions/releases/download/mili-tts-v0.1.0/mili-tts-cli-windows-x64.zip"
        ));
        assert!(!is_mirror_proxy_url(
            "https://github.com/kevinzhow/mili-tts/releases/download/v0.2.0/mili-tts-zh-suqing-q8_0.gguf"
        ));
        assert!(!is_mirror_proxy_url("http://127.0.0.1:8080/file.bin"));
    }
}
