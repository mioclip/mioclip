//! Streaming binary file download helpers with quota and secret-storage guards.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use super::http::{ParsedFetchOpts, build_http_request};

pub(super) const MAX_DOWNLOAD_BYTES: usize = 20 * 1024 * 1024;
pub(super) const MAX_DOWNLOAD_BATCH_TASKS: usize = 32;
pub(super) const DEFAULT_DOWNLOAD_CONCURRENCY: usize = 4;
pub(super) const MAX_DOWNLOAD_CONCURRENCY: usize = 8;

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
thread_local! {
    pub(super) static TEST_DATA_DIR_QUOTA_OVERRIDE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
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
