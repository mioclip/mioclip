//! Streaming binary file download helpers with quota and secret-storage guards.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use super::HTTP_CANCEL_POLL;
use super::http::{ParsedFetchOpts, build_http_request};

pub(super) const MAX_DOWNLOAD_BYTES: usize = 64 * 1024 * 1024;
pub(super) const MAX_DOWNLOAD_BATCH_TASKS: usize = 32;
pub(super) const DEFAULT_DOWNLOAD_CONCURRENCY: usize = 4;
pub(super) const MAX_DOWNLOAD_CONCURRENCY: usize = 8;
pub(super) const DEFAULT_SEGMENT_THREADS: usize = 4;
pub(super) const MAX_SEGMENT_THREADS: usize = 8;
pub(super) const MIN_SEGMENT_DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024;
pub(super) const DEFAULT_DOWNLOAD_IDLE_TIMEOUT_MS: u64 = 10_000;
pub(super) const MAX_DOWNLOAD_IDLE_TIMEOUT_MS: u64 = 45_000;
const PROGRESS_THROTTLE_MS: u64 = 150;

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
    use std::io::Read as _;

    enum DownloadChunk {
        Data(Vec<u8>),
        Eof,
        Err(String),
    }

    let (tx, rx) = std::sync::mpsc::sync_channel::<DownloadChunk>(8);
    std::thread::Builder::new()
        .name("js-dl-reader".to_owned())
        .spawn(move || {
            let mut resp = resp;
            let mut reader = resp.body_mut().as_reader();
            let mut buf = [0u8; 16 * 1024];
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

pub(super) type ProgressCallback = dyn Fn(u64, Option<u64>) + Send + Sync;

pub(super) static NEXT_DOWNLOAD_TMP_ID: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

pub(super) struct DownloadResult {
    pub(super) status: u16,
    pub(super) status_text: String,
    pub(super) ok: bool,
    pub(super) path: String,
    pub(super) bytes: u64,
    pub(super) content_type: String,
    pub(super) cached: bool,
}

#[cfg(test)]
pub(super) static TEST_MIN_SEGMENT_BYTES_OVERRIDE: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    pub(super) static TEST_DATA_DIR_QUOTA_OVERRIDE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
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

struct ProgressReporter<'a> {
    cb: Option<&'a ProgressCallback>,
    started: std::time::Instant,
    last_emit_ms: std::sync::atomic::AtomicU64,
}

impl<'a> ProgressReporter<'a> {
    fn new(cb: Option<&'a ProgressCallback>) -> Self {
        Self {
            cb,
            started: std::time::Instant::now(),
            last_emit_ms: std::sync::atomic::AtomicU64::new(0),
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
            cb(loaded, total);
        }
    }

    fn force_emit(&self, loaded: u64, total: Option<u64>) {
        if let Some(cb) = self.cb {
            cb(loaded, total);
        }
    }
}

pub(super) fn parse_content_range_total(header: &str) -> Option<u64> {
    let rest = header.trim().strip_prefix("bytes ")?.trim();
    let (_range, total_str) = rest.split_once('/')?;
    let total = total_str.trim().parse::<u64>().ok()?;
    (total > 0).then_some(total)
}

fn is_mirror_proxy_url(url: &str) -> bool {
    let low = url.trim().to_ascii_lowercase();
    low.contains("/https://") || low.contains("/http://")
}

#[allow(clippy::too_many_arguments)]
fn try_segmented_download(
    url: &str,
    dest_path: &std::path::Path,
    total: u64,
    content_type: String,
    fetch_opts: &ParsedFetchOpts,
    threads: usize,
    effective_timeout: Duration,
    cancel_flags: &[Arc<AtomicBool>],
    progress: &ProgressReporter<'_>,
) -> Result<Option<DownloadResult>, String> {
    use std::io::{Seek as _, SeekFrom, Write as _};

    let seg_count = threads.clamp(2, MAX_SEGMENT_THREADS);
    if total < seg_count as u64 {
        return Ok(None);
    }

    crate::fs_ops::ensure_parent_dir(dest_path)?;
    let file_name = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "invalid download destination file name".to_owned())?;
    let seq = NEXT_DOWNLOAD_TMP_ID.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".{file_name}.mioclip-seg-{}-{seq}", std::process::id());
    let tmp_path = dest_path.with_file_name(tmp_name);

    if let Err(e) = std::fs::File::create(&tmp_path).and_then(|f| f.set_len(total)) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed to allocate temp download file: {e}"));
    }

    let base_chunk = total / seg_count as u64;
    let mut ranges = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let start = i as u64 * base_chunk;
        let end = if i + 1 == seg_count {
            total - 1
        } else {
            (i as u64 + 1) * base_chunk - 1
        };
        ranges.push((start, end));
    }

    let loaded = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let abort = Arc::new(AtomicBool::new(false));
    let seg_failed = Arc::new(AtomicBool::new(false));

    let idle_timeout = resolve_download_idle_timeout(fetch_opts, effective_timeout);
    std::thread::scope(|scope| {
        for (start, end) in ranges {
            let loaded_w = Arc::clone(&loaded);
            let abort_w = Arc::clone(&abort);
            let failed_w = Arc::clone(&seg_failed);
            let tmp_w = &tmp_path;
            scope.spawn(move || {
                let run_seg = || -> Result<(), ()> {
                    if is_download_cancelled(cancel_flags, Some(&abort_w)) {
                        return Err(());
                    }
                    let mut seg_opts = ParsedFetchOpts {
                        method: "GET".to_owned(),
                        body: None,
                        body_file: None,
                        multipart: None,
                        headers: fetch_opts.headers.clone(),
                        timeout_ms: fetch_opts.timeout_ms,
                        idle_timeout_ms: fetch_opts.idle_timeout_ms,
                        response_type: String::new(),
                        secret_dir: fetch_opts.secret_dir.clone(),
                    };
                    seg_opts
                        .headers
                        .retain(|(k, _)| !k.eq_ignore_ascii_case("range"));
                    seg_opts
                        .headers
                        .push(("Range".to_owned(), format!("bytes={start}-{end}")));
                    let req = build_http_request(url, &seg_opts).map_err(|_| ())?;
                    let agent = crate::http::download_agent(idle_timeout, effective_timeout, false);
                    let resp = run_download_request_cancellable(
                        agent,
                        req,
                        idle_timeout,
                        cancel_flags,
                        Some(&abort_w),
                    )
                    .map_err(|_| ())?;
                    if resp.status().as_u16() != 206 {
                        return Err(());
                    }
                    if let Some(cr) = resp
                        .headers()
                        .get("content-range")
                        .and_then(|v| v.to_str().ok())
                        && let Some(cr_total) = parse_content_range_total(cr)
                        && cr_total != total
                    {
                        return Err(());
                    }
                    let mut out = std::fs::OpenOptions::new()
                        .write(true)
                        .open(tmp_w)
                        .map_err(|_| ())?;
                    out.seek(SeekFrom::Start(start)).map_err(|_| ())?;
                    let expected = end - start + 1;
                    let mut seg_written = 0u64;
                    read_body_with_idle_timeout(
                        resp,
                        idle_timeout,
                        cancel_flags,
                        Some(&abort_w),
                        |chunk| {
                            let next_seg = seg_written.saturating_add(chunk.len() as u64);
                            if next_seg > expected {
                                return Err("segment overflow".into());
                            }
                            out.write_all(chunk).map_err(|e| e.to_string())?;
                            seg_written = next_seg;
                            let cur = loaded_w.fetch_add(chunk.len() as u64, Ordering::AcqRel)
                                + chunk.len() as u64;
                            progress.maybe_emit(cur, Some(total));
                            Ok(())
                        },
                    )
                    .map_err(|_| ())?;
                    if seg_written != expected {
                        return Err(());
                    }
                    out.flush().map_err(|_| ())?;
                    Ok(())
                };
                if run_seg().is_err() {
                    failed_w.store(true, Ordering::Release);
                    abort_w.store(true, Ordering::Release);
                }
            });
        }
    });

    if cancel_flags.iter().any(|f| f.load(Ordering::Acquire)) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err("Request cancelled".into());
    }
    if seg_failed.load(Ordering::Acquire) || loaded.load(Ordering::Acquire) != total {
        let _ = std::fs::remove_file(&tmp_path);
        return Ok(None);
    }

    if let Err(e) = std::fs::rename(&tmp_path, dest_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed to move downloaded file into place: {e}"));
    }

    progress.force_emit(total, Some(total));
    Ok(Some(DownloadResult {
        status: 200,
        status_text: "OK".into(),
        ok: true,
        path: dest_path.to_string_lossy().into_owned(),
        bytes: total,
        content_type,
        cached: false,
    }))
}

pub(super) fn current_data_dir_quota() -> Option<(std::path::PathBuf, u64)> {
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

pub(super) fn current_cache_dir_quota() -> Option<(std::path::PathBuf, u64)> {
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
    data_dir_quota: Option<&(std::path::PathBuf, u64)>,
) -> Option<std::path::PathBuf> {
    if let Some((secret_dir, _)) = crate::current_secret_storage_target() {
        return Some(secret_dir);
    }
    data_dir_quota.and_then(|(dd, _)| dd.parent()?.parent().map(|p| p.join("secret_storage")))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn execute_single_download(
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
    threads: usize,
    on_progress: Option<&ProgressCallback>,
) -> Result<DownloadResult, String> {
    use std::io::Write as _;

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

    let idle_timeout = resolve_download_idle_timeout(fetch_opts, effective_timeout);
    let req = build_http_request(trimmed_url, fetch_opts)?;
    let agent = crate::http::download_agent(idle_timeout, effective_timeout, false);
    let mut resp = run_download_request_cancellable(agent, req, idle_timeout, cancel_flags, None)?;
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
    let total_len = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&n| n > 0);
    let accept_ranges = resp
        .headers()
        .get("accept-ranges")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("bytes"));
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

    let progress = ProgressReporter::new(on_progress);
    let can_segment = threads > 1
        && !is_mirror_proxy_url(trimmed_url)
        && fetch_opts.method == "GET"
        && fetch_opts.body.is_none()
        && fetch_opts.body_file.is_none()
        && fetch_opts.multipart.is_none()
        && accept_ranges;
    if can_segment
        && let Some(total) = total_len
        && total >= min_segment_bytes()
        && total <= max_bytes as u64
        && quota_cap.is_none_or(|(rem, _)| total <= rem)
    {
        drop(resp);
        if let Some(seg_res) = try_segmented_download(
            trimmed_url,
            &dest_path,
            total,
            content_type.clone(),
            fetch_opts,
            threads,
            effective_timeout,
            cancel_flags,
            &progress,
        )? {
            return Ok(seg_res);
        }
        // Fallback to single stream if any segment failed or server rejected Range.
        let retry_req = build_http_request(trimmed_url, fetch_opts)?;
        let retry_agent = crate::http::download_agent(idle_timeout, effective_timeout, false);
        resp = run_download_request_cancellable(
            retry_agent,
            retry_req,
            idle_timeout,
            cancel_flags,
            None,
        )?;
        if !resp.status().is_success() {
            return Ok(DownloadResult {
                status: resp.status().as_u16(),
                status_text: resp.status().canonical_reason().unwrap_or_default().into(),
                ok: false,
                path: dest_str,
                bytes: 0,
                content_type,
                cached: false,
            });
        }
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
        let mut written = 0usize;
        read_body_with_idle_timeout(resp, idle_timeout, cancel_flags, None, |chunk| {
            written = written.saturating_add(chunk.len());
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
                .write_all(chunk)
                .map_err(|e| format!("failed to write download file: {e}"))?;
            progress.maybe_emit(written as u64, total_len);
            Ok(())
        })?;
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

    progress.force_emit(bytes, total_len.or(Some(bytes)));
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

#[allow(clippy::too_many_arguments)]
pub(super) fn execute_download_with_candidates(
    urls: &[String],
    dest_raw: &str,
    fetch_opts: &ParsedFetchOpts,
    overwrite: bool,
    max_bytes: usize,
    effective_timeout: Duration,
    cancel_flags: &[Arc<AtomicBool>],
    data_dir_quota: Option<&(std::path::PathBuf, u64)>,
    cache_dir_quota: Option<&(std::path::PathBuf, u64)>,
    secret_dir: Option<&std::path::Path>,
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
            dest_raw,
            fetch_opts,
            overwrite,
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
    use super::{is_mirror_proxy_url, parse_content_range_total};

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
