//! Minimal cross-platform UTF-8 text file operations for JS extensions (`mioclip.fs`).

use std::io::Write;
use std::path::{Path, PathBuf};

/// Safety limit on read/write/append text file size (4 MiB).
pub const MAX_TEXT_FILE_BYTES: usize = 4 * 1024 * 1024;
/// Safety limit on decoded binary file size for `readBase64` / `writeBase64` (8 MiB).
pub const MAX_BINARY_FILE_BYTES: usize = 8 * 1024 * 1024;
/// Safety limit on single file size for `mioclip.fs.copyFile` (64 MiB).
pub const MAX_COPY_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Safety limit on entries returned by `mioclip.fs.readDir`.
pub const MAX_READ_DIR_ENTRIES: usize = 4096;
/// Default recursion depth when `recursive: true` is passed to `mioclip.fs.readDir`.
pub const DEFAULT_READ_DIR_MAX_DEPTH: usize = 8;
/// Hard ceiling on recursion depth for `mioclip.fs.readDir`.
pub const MAX_READ_DIR_DEPTH: usize = 32;
/// Hard ceiling on `maxEntries` for `mioclip.fs.readDir`.
pub const MAX_READ_DIR_ENTRIES_CAP: usize = 5_000;

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadDirOptions {
    #[serde(default)]
    pub recursive: bool,
    pub max_depth: Option<usize>,
    pub max_entries: Option<usize>,
    #[serde(default)]
    pub extensions: Vec<String>,
    pub include_dirs: Option<bool>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsStat {
    pub exists: bool,
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsDirEntry {
    pub name: String,
    pub path: String,
    pub relative_path: String,
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: u64,
}

fn modified_ms_of(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

pub(crate) fn resolve_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("path must not be empty".into());
    }
    if trimmed.contains('\0') {
        return Err("path must not contain NUL bytes".into());
    }
    let expanded = mioclip_core::detect::expand_env_vars(trimmed);
    if expanded.trim().is_empty() {
        return Err("expanded path is empty".into());
    }
    let out = PathBuf::from(expanded);
    #[cfg(windows)]
    {
        use std::path::Component;
        if out
            .components()
            .any(|c| matches!(c, Component::Normal(seg) if seg.to_string_lossy().contains(':')))
        {
            return Err("NTFS alternate data streams are not allowed".into());
        }
    }
    Ok(out)
}

pub(crate) fn ensure_parent_dir(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create parent directory: {e}"))?;
    }
    Ok(())
}

pub(crate) fn guard_not_protected_secret_path_with(
    path: &Path,
    secret_dir: Option<&Path>,
) -> Result<(), String> {
    let Some(secret_dir) = secret_dir else {
        return Ok(());
    };
    if crate::storage::path_is_inside_dir(path, secret_dir) {
        return Err("access to protected secret storage is denied".into());
    }
    if let Some(local_root) = secret_dir.parent() {
        let secrets_json = local_root.join("secrets.json");
        if crate::storage::path_is_inside_dir(path, &secrets_json) {
            return Err("access to protected secret storage is denied".into());
        }
    }
    Ok(())
}

pub(crate) fn guard_not_protected_secret_path(path: &Path) -> Result<(), String> {
    let secret_dir = crate::current_secret_storage_target().map(|(d, _)| d);
    guard_not_protected_secret_path_with(path, secret_dir.as_deref())
}

/// Returns whether a file or directory exists at `raw_path` after `~`/env expansion.
pub fn exists(raw_path: &str) -> Result<bool, String> {
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;
    Ok(path.exists())
}

/// Reads a UTF-8 text file up to [`MAX_TEXT_FILE_BYTES`].
pub fn read_text(raw_path: &str) -> Result<String, String> {
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("failed to stat file: {e}"))?;
    if !meta.is_file() {
        return Err("target path is not a regular file".into());
    }
    if meta.len() > MAX_TEXT_FILE_BYTES as u64 {
        return Err(format!(
            "file exceeds {MAX_TEXT_FILE_BYTES} bytes limit ({} bytes)",
            meta.len()
        ));
    }
    std::fs::read_to_string(&path).map_err(|e| format!("failed to read text file: {e}"))
}

fn check_dir_quota_with_limit(
    path: &Path,
    dir: &Path,
    label: &str,
    new_file_bytes: u64,
    limit_bytes: u64,
) -> Result<(), String> {
    if !crate::storage::path_is_inside_dir(path, dir) {
        return Ok(());
    }
    let existing_dir_bytes = crate::storage::dir_size_bytes(dir);
    let existing_file_bytes = std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map_or(0, |m| m.len());
    let projected = existing_dir_bytes
        .saturating_sub(existing_file_bytes)
        .saturating_add(new_file_bytes);
    if projected > limit_bytes {
        return Err(format!(
            "extension {label} quota exceeded ({limit_bytes} bytes limit)"
        ));
    }
    Ok(())
}

pub(crate) fn enforce_local_dir_quota(path: &Path, new_file_bytes: u64) -> Result<(), String> {
    if let Some((root, ext_id)) = crate::current_data_dir_target() {
        let data_dir = crate::storage::extension_data_dir(&root, &ext_id);
        check_dir_quota_with_limit(
            path,
            &data_dir,
            "dataDir",
            new_file_bytes,
            crate::storage::MAX_DATA_DIR_BYTES,
        )?;
    }
    if let Some((root, ext_id)) = crate::current_cache_dir_target() {
        let cache_dir = crate::storage::extension_cache_dir(&root, &ext_id);
        check_dir_quota_with_limit(
            path,
            &cache_dir,
            "cacheDir",
            new_file_bytes,
            crate::storage::MAX_DATA_DIR_BYTES,
        )?;
    }
    Ok(())
}

pub(crate) fn unique_tmp_path(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("mioclip");
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_name = format!(".{file_name}.mioclip-tmp-{}-{seq}", std::process::id());
    path.with_file_name(tmp_name)
}

pub(crate) fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp_path = unique_tmp_path(path);
    if std::fs::write(&tmp_path, bytes).is_ok() {
        if std::fs::rename(&tmp_path, path).is_ok() {
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp_path);
    }
    std::fs::write(path, bytes).map_err(|e| format!("failed to write file: {e}"))
}

/// Returns metadata for a file or directory at `raw_path` after `~`/env expansion.
pub fn stat(raw_path: &str) -> Result<FsStat, String> {
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;
    match std::fs::metadata(&path) {
        Ok(meta) => Ok(FsStat {
            exists: true,
            is_file: meta.is_file(),
            is_dir: meta.is_dir(),
            size: if meta.is_file() { meta.len() } else { 0 },
            modified_ms: modified_ms_of(&meta),
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(FsStat {
            exists: false,
            is_file: false,
            is_dir: false,
            size: 0,
            modified_ms: 0,
        }),
        Err(e) => Err(format!("failed to stat path: {e}")),
    }
}

/// Lists immediate entries inside a directory, skipping protected secret paths.
pub fn read_dir(raw_path: &str) -> Result<Vec<FsDirEntry>, String> {
    read_dir_with_options(raw_path, &ReadDirOptions::default())
}

/// Lists entries inside a directory with optional recursion, depth/entry caps, and extension filtering.
pub fn read_dir_with_options(
    raw_path: &str,
    opts: &ReadDirOptions,
) -> Result<Vec<FsDirEntry>, String> {
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("failed to stat directory: {e}"))?;
    if !meta.is_dir() {
        return Err("target path is not a directory".into());
    }

    let normalized_exts: Vec<String> = opts
        .extensions
        .iter()
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let include_dirs = opts.include_dirs.unwrap_or(normalized_exts.is_empty());
    let max_depth = if opts.recursive {
        opts.max_depth
            .unwrap_or(DEFAULT_READ_DIR_MAX_DEPTH)
            .min(MAX_READ_DIR_DEPTH)
    } else {
        0
    };
    let max_entries = opts
        .max_entries
        .unwrap_or(MAX_READ_DIR_ENTRIES)
        .clamp(1, MAX_READ_DIR_ENTRIES_CAP);

    let mut entries = Vec::new();
    let mut queue = std::collections::VecDeque::new();
    queue.push_back((path, String::new(), 0usize));

    while let Some((dir_path, rel_prefix, depth)) = queue.pop_front() {
        let rd = match std::fs::read_dir(&dir_path) {
            Ok(rd) => rd,
            Err(e) if depth == 0 => {
                return Err(format!("failed to read directory: {e}"));
            }
            Err(_) => continue,
        };
        let mut dir_items = Vec::new();
        for item in rd {
            let Ok(entry) = item else {
                if depth == 0 {
                    return Err("failed to read directory entry".into());
                }
                continue;
            };
            let child_path = entry.path();
            if guard_not_protected_secret_path(&child_path).is_err() {
                continue;
            }
            let Ok(child_meta) = std::fs::symlink_metadata(&child_path) else {
                continue;
            };
            if child_meta.file_type().is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative_path = if rel_prefix.is_empty() {
                name.clone()
            } else {
                format!("{rel_prefix}/{name}")
            };
            dir_items.push((name, relative_path, child_path, child_meta));
        }
        dir_items.sort_by(|a, b| a.0.cmp(&b.0));

        for (name, relative_path, child_path, child_meta) in dir_items {
            let is_file = child_meta.is_file();
            let is_dir = child_meta.is_dir();
            if is_dir && depth < max_depth {
                queue.push_back((child_path.clone(), relative_path.clone(), depth + 1));
            }
            let matches_type = if is_dir {
                include_dirs
            } else if is_file {
                if normalized_exts.is_empty() {
                    true
                } else {
                    child_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase())
                        .is_some_and(|e| normalized_exts.iter().any(|want| want == &e))
                }
            } else {
                false
            };
            if !matches_type {
                continue;
            }
            entries.push(FsDirEntry {
                name,
                path: child_path.to_string_lossy().into_owned(),
                relative_path,
                is_file,
                is_dir,
                size: if is_file { child_meta.len() } else { 0 },
                modified_ms: modified_ms_of(&child_meta),
            });
            if entries.len() >= max_entries {
                entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
                return Ok(entries);
            }
        }
    }

    entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok(entries)
}

/// Copies a regular file up to [`MAX_COPY_FILE_BYTES`] atomically via a temp file in `dst`'s parent.
pub fn copy_file(src_raw: &str, dst_raw: &str, overwrite: bool) -> Result<u64, String> {
    let src = resolve_path(src_raw)?;
    let dst = resolve_path(dst_raw)?;
    guard_not_protected_secret_path(&src)?;
    guard_not_protected_secret_path(&dst)?;
    let src_meta =
        std::fs::metadata(&src).map_err(|e| format!("failed to stat source file: {e}"))?;
    if !src_meta.is_file() {
        return Err("source path is not a regular file".into());
    }
    if src_meta.len() > MAX_COPY_FILE_BYTES {
        return Err(format!(
            "file exceeds {MAX_COPY_FILE_BYTES} bytes limit ({} bytes)",
            src_meta.len()
        ));
    }
    if !overwrite && dst.exists() {
        return Err("destination file already exists".into());
    }
    enforce_local_dir_quota(&dst, src_meta.len())?;
    ensure_parent_dir(&dst)?;
    let tmp_path = unique_tmp_path(&dst);
    let copied = match std::fs::copy(&src, &tmp_path) {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("failed to copy file: {e}"));
        }
    };
    if let Err(e) = std::fs::rename(&tmp_path, &dst) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed to finalize copied file: {e}"));
    }
    Ok(copied)
}

/// Creates a directory (and any missing parent directories).
pub fn mkdir(raw_path: &str) -> Result<bool, String> {
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;
    if path.is_file() {
        return Err("target path already exists as a file".into());
    }
    std::fs::create_dir_all(&path).map_err(|e| format!("failed to create directory: {e}"))?;
    Ok(true)
}

/// Renames or moves a file or directory, creating destination parent directories.
/// Falls back to copy+remove for cross-device regular file moves up to [`MAX_COPY_FILE_BYTES`].
pub fn rename(src_raw: &str, dst_raw: &str, overwrite: bool) -> Result<bool, String> {
    let src = resolve_path(src_raw)?;
    let dst = resolve_path(dst_raw)?;
    guard_not_protected_secret_path(&src)?;
    guard_not_protected_secret_path(&dst)?;
    let src_meta =
        std::fs::symlink_metadata(&src).map_err(|e| format!("failed to stat source path: {e}"))?;
    if src == dst {
        return Ok(true);
    }
    if dst.exists() {
        if !overwrite {
            return Err("destination path already exists".into());
        }
        let dst_meta = std::fs::symlink_metadata(&dst)
            .map_err(|e| format!("failed to stat destination path: {e}"))?;
        if dst_meta.is_dir() {
            return Err("cannot overwrite an existing directory".into());
        }
        if src_meta.is_dir() {
            return Err("cannot overwrite a file with a directory".into());
        }
        std::fs::remove_file(&dst)
            .map_err(|e| format!("failed to remove existing destination file: {e}"))?;
    }
    if src_meta.is_file() {
        enforce_local_dir_quota(&dst, src_meta.len())?;
    }
    ensure_parent_dir(&dst)?;
    match std::fs::rename(&src, &dst) {
        Ok(()) => Ok(true),
        Err(e) => {
            #[cfg(windows)]
            let cross_device = e.raw_os_error() == Some(17);
            #[cfg(not(windows))]
            let cross_device = e.kind() == std::io::ErrorKind::CrossesDevices;
            if cross_device && src_meta.is_file() && src_meta.len() <= MAX_COPY_FILE_BYTES {
                copy_file(src_raw, dst_raw, overwrite)?;
                std::fs::remove_file(&src)
                    .map_err(|rm_err| format!("failed to remove source after move: {rm_err}"))?;
                return Ok(true);
            }
            Err(format!("failed to rename path: {e}"))
        }
    }
}

/// Atomically writes UTF-8 text up to [`MAX_TEXT_FILE_BYTES`], creating parent directories.
pub fn write_text(raw_path: &str, content: &str) -> Result<(), String> {
    if content.len() > MAX_TEXT_FILE_BYTES {
        return Err(format!(
            "content exceeds {MAX_TEXT_FILE_BYTES} bytes limit ({} bytes)",
            content.len()
        ));
    }
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;
    enforce_local_dir_quota(&path, content.len() as u64)?;
    ensure_parent_dir(&path)?;
    tracing::info!(bytes = content.len(), "mioclip.fs.writeText");
    write_atomic_bytes(&path, content.as_bytes())
}

/// Reads a regular file up to [`MAX_BINARY_FILE_BYTES`] and returns standard Base64.
pub fn read_base64(raw_path: &str) -> Result<String, String> {
    use base64::Engine as _;
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("failed to stat file: {e}"))?;
    if !meta.is_file() {
        return Err("target path is not a regular file".into());
    }
    if meta.len() > MAX_BINARY_FILE_BYTES as u64 {
        return Err(format!(
            "file exceeds {MAX_BINARY_FILE_BYTES} bytes limit ({} bytes)",
            meta.len()
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("failed to read file: {e}"))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(&bytes))
}

fn strip_data_uri_base64_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some((header, payload)) = trimmed.split_once(',')
        && header.len() >= 12
        && header[..5].eq_ignore_ascii_case("data:")
        && header.to_ascii_lowercase().ends_with(";base64")
    {
        return payload;
    }
    trimmed
}

/// Decodes Base64 (with optional `data:<mime>;base64,` prefix) up to
/// [`MAX_BINARY_FILE_BYTES`] and writes it atomically. Returns bytes written.
pub fn write_base64(raw_path: &str, raw_b64: &str) -> Result<usize, String> {
    use base64::Engine as _;
    let payload = strip_data_uri_base64_prefix(raw_b64);
    let max_b64_len = (MAX_BINARY_FILE_BYTES / 3 + 2) * 4;
    let mut cleaned = String::with_capacity(payload.len().min(max_b64_len));
    for ch in payload.chars() {
        if !ch.is_ascii_whitespace() {
            if cleaned.len() >= max_b64_len {
                return Err(format!(
                    "decoded content exceeds {MAX_BINARY_FILE_BYTES} bytes limit"
                ));
            }
            cleaned.push(ch);
        }
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&cleaned)
        .map_err(|e| format!("invalid base64 payload: {e}"))?;
    if bytes.len() > MAX_BINARY_FILE_BYTES {
        return Err(format!(
            "content exceeds {MAX_BINARY_FILE_BYTES} bytes limit ({} bytes)",
            bytes.len()
        ));
    }
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;
    enforce_local_dir_quota(&path, bytes.len() as u64)?;
    ensure_parent_dir(&path)?;
    tracing::info!(bytes = bytes.len(), "mioclip.fs.writeBase64");
    write_atomic_bytes(&path, &bytes)?;
    Ok(bytes.len())
}

/// Removes a regular file strictly confined inside the active extension's
/// `dataDir` or `cacheDir`. Returns `Ok(false)` if the file does not exist.
pub fn remove_file(raw_path: &str) -> Result<bool, String> {
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;
    let in_data_dir = crate::current_data_dir_target().is_some_and(|(root, ext_id)| {
        let dir = crate::storage::extension_data_dir(&root, &ext_id);
        crate::storage::path_is_inside_dir(&path, &dir)
    });
    let in_cache_dir = crate::current_cache_dir_target().is_some_and(|(root, ext_id)| {
        let dir = crate::storage::extension_cache_dir(&root, &ext_id);
        crate::storage::path_is_inside_dir(&path, &dir)
    });
    if !in_data_dir && !in_cache_dir {
        return Err("fs.remove is only permitted inside extension dataDir or cacheDir".into());
    }
    match std::fs::metadata(&path) {
        Ok(m) => {
            if !m.is_file() {
                return Err("target path is not a regular file".into());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let cleaned = crate::javascript::cleanup_part_files_for_dest(&path);
            return Ok(cleaned);
        }
        Err(e) => return Err(format!("failed to stat file: {e}")),
    }
    std::fs::remove_file(&path).map_err(|e| format!("failed to remove file: {e}"))?;
    let _ = crate::javascript::cleanup_part_files_for_dest(&path);
    Ok(true)
}

/// Appends UTF-8 text to a file (creating it and parent directories if missing),
/// enforcing [`MAX_TEXT_FILE_BYTES`] on the resulting file size.
pub fn append_text(raw_path: &str, content: &str) -> Result<(), String> {
    if content.len() > MAX_TEXT_FILE_BYTES {
        return Err(format!(
            "content exceeds {MAX_TEXT_FILE_BYTES} bytes limit ({} bytes)",
            content.len()
        ));
    }
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;
    let current_len = match std::fs::metadata(&path) {
        Ok(m) => {
            if !m.is_file() {
                return Err("target path is not a regular file".into());
            }
            m.len()
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => return Err(format!("failed to stat file: {e}")),
    };
    if current_len.saturating_add(content.len() as u64) > MAX_TEXT_FILE_BYTES as u64 {
        return Err(format!(
            "resulting file would exceed {MAX_TEXT_FILE_BYTES} bytes limit"
        ));
    }
    enforce_local_dir_quota(&path, current_len.saturating_add(content.len() as u64))?;
    ensure_parent_dir(&path)?;
    tracing::info!(bytes = content.len(), "mioclip.fs.appendText");

    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("failed to open file for append: {e}"))?;
    file.write_all(content.as_bytes())
        .map_err(|e| format!("failed to append to file: {e}"))
}

fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\")
            && !rest.starts_with(r"UNC\")
        {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

fn is_unc_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if s.starts_with(r"\\?\UNC\") || (s.starts_with(r"\\") && !s.starts_with(r"\\?\")) {
            return true;
        }
    }
    let _ = path;
    false
}

fn normalize_for_guard(path: &Path) -> String {
    let stripped = strip_windows_verbatim_prefix(path);
    let raw = stripped.to_string_lossy().replace('\\', "/");
    let trimmed = raw.trim_end_matches('/');
    #[cfg(windows)]
    {
        trimmed.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        trimmed.to_owned()
    }
}

fn is_home_dir(abs_path: &Path) -> bool {
    let target = normalize_for_guard(abs_path);
    for key in ["USERPROFILE", "HOME"] {
        if let Ok(home) = std::env::var(key)
            && !home.trim().is_empty()
        {
            let home_path = PathBuf::from(home.trim());
            let canon = std::fs::canonicalize(&home_path).unwrap_or(home_path);
            if target == normalize_for_guard(&canon) {
                return true;
            }
        }
    }
    false
}

/// Moves a file or directory to the OS Recycle Bin / Trash.
/// Returns `Ok(false)` if the target does not exist.
/// Refuses to trash protected secret storage, UNC paths, filesystem roots, or the user's home directory.
pub fn trash(raw_path: &str) -> Result<bool, String> {
    let path = resolve_path(raw_path)?;
    guard_not_protected_secret_path(&path)?;

    if is_unc_path(&path) {
        return Err("refusing to trash UNC network path".into());
    }

    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("failed to stat path: {e}")),
    };

    let abs_raw = if meta.file_type().is_symlink() {
        if path.is_absolute() {
            path.clone()
        } else {
            std::env::current_dir()
                .map_err(|e| format!("failed to resolve current dir: {e}"))?
                .join(&path)
        }
    } else {
        std::fs::canonicalize(&path).map_err(|e| format!("failed to resolve path: {e}"))?
    };

    if is_unc_path(&abs_raw) {
        return Err("refusing to trash UNC network path".into());
    }
    let abs = strip_windows_verbatim_prefix(&abs_raw);
    if abs.parent().is_none() || is_home_dir(&abs) {
        return Err("refusing to trash root or home directory".into());
    }

    platform_trash(&abs)?;
    Ok(true)
}

#[cfg(windows)]
fn platform_trash(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        FOF_ALLOWUNDO, FOF_NO_UI, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IShellItem,
        SHCreateItemFromParsingName,
    };
    use windows::core::PCWSTR;

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: matches successful CoInitializeEx on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    // SAFETY: STA COM initialization scoped to this call via ComGuard.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _com_guard = ComGuard(hr.is_ok());
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
    if hr.is_err() && hr.0 != RPC_E_CHANGED_MODE {
        return Err(format!("failed to initialize COM: {hr}"));
    }

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is NUL-terminated and outlives the Shell call.
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }
        .map_err(|e| format!("failed to resolve shell item: {e}"))?;
    // SAFETY: COM is initialized on this thread; standard Shell FileOperation CLSID.
    let op: IFileOperation = unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL) }
        .map_err(|e| format!("failed to create IFileOperation: {e}"))?;
    // SAFETY: flags request silent Recycle Bin deletion with no UI dialogs.
    unsafe {
        op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NO_UI | FOFX_RECYCLEONDELETE)
            .map_err(|e| format!("failed to set trash flags: {e}"))?;
        op.DeleteItem(&item, None)
            .map_err(|e| format!("failed to queue trash item: {e}"))?;
        op.PerformOperations()
            .map_err(|e| format!("failed to move item to Recycle Bin: {e}"))?;
        let aborted = op
            .GetAnyOperationsAborted()
            .map_err(|e| format!("failed to check trash status: {e}"))?;
        if aborted.as_bool() {
            return Err("move to Recycle Bin was aborted".into());
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn platform_trash(path: &Path) -> Result<(), String> {
    use std::ffi::{CString, c_char, c_void};
    use std::os::unix::ffi::OsStrExt as _;
    use std::ptr;

    struct CfRef(*const c_void);
    impl Drop for CfRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    struct AutoreleasePool(*mut c_void);
    impl Drop for AutoreleasePool {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { objc_autoreleasePoolPop(self.0) };
            }
        }
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: *const c_void,
            buffer: *const u8,
            buf_len: isize,
            is_directory: u8,
        ) -> *const c_void;
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    let bytes = path.as_os_str().as_bytes();
    let is_dir = u8::from(path.is_dir());
    let _pool = AutoreleasePool(unsafe { objc_autoreleasePoolPush() });
    let url = CfRef(unsafe {
        CFURLCreateFromFileSystemRepresentation(
            ptr::null(),
            bytes.as_ptr(),
            bytes.len() as isize,
            is_dir,
        )
    });
    if url.0.is_null() {
        return Err("failed to create CFURL for path".into());
    }

    let cls_name = CString::new("NSFileManager").map_err(|e| e.to_string())?;
    let sel_default = CString::new("defaultManager").map_err(|e| e.to_string())?;
    let sel_trash =
        CString::new("trashItemAtURL:resultingItemURL:error:").map_err(|e| e.to_string())?;

    // SAFETY: typed non-variadic casts matching Objective-C ABI on macOS.
    let ok = unsafe {
        let cls = objc_getClass(cls_name.as_ptr());
        if cls.is_null() {
            return Err("NSFileManager class not found".into());
        }
        let msg_default: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let fm = msg_default(cls, sel_registerName(sel_default.as_ptr()));
        if fm.is_null() {
            return Err("NSFileManager.defaultManager returned nil".into());
        }
        let msg_trash: unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            *const c_void,
            *mut *mut c_void,
            *mut *mut c_void,
        ) -> i8 = std::mem::transmute(objc_msgSend as *const ());
        let mut resulting: *mut c_void = ptr::null_mut();
        let mut err: *mut c_void = ptr::null_mut();
        msg_trash(
            fm,
            sel_registerName(sel_trash.as_ptr()),
            url.0,
            &mut resulting,
            &mut err,
        )
    };
    if ok == 0 {
        return Err("macOS NSFileManager failed to move item to Trash".into());
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_trash(path: &Path) -> Result<(), String> {
    use std::fmt::Write as _;

    fn freedesktop_trash_dir() -> Result<PathBuf, String> {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.trim().is_empty()
        {
            return Ok(PathBuf::from(xdg.trim()).join("Trash"));
        }
        let home = std::env::var("HOME")
            .ok()
            .filter(|h| !h.trim().is_empty())
            .ok_or_else(|| "cannot locate Trash directory (HOME not set)".to_owned())?;
        Ok(PathBuf::from(home.trim()).join(".local/share/Trash"))
    }

    fn percent_encode_path(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for &b in s.as_bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
                out.push(b as char);
            } else {
                let _ = write!(out, "%{b:02X}");
            }
        }
        out
    }

    fn iso_deletion_date() -> String {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let days = secs.div_euclid(86_400);
        let sod = secs.rem_euclid(86_400);
        let hh = sod / 3600;
        let mm = (sod % 3600) / 60;
        let ss = sod % 60;
        // Howard Hinnant's civil-from-days algorithm
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = if m <= 2 { y + 1 } else { y };
        format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}")
    }

    let trash_root = freedesktop_trash_dir()?;
    let files_dir = trash_root.join("files");
    let info_dir = trash_root.join("info");
    std::fs::create_dir_all(&files_dir)
        .map_err(|e| format!("failed to create Trash files dir: {e}"))?;
    std::fs::create_dir_all(&info_dir)
        .map_err(|e| format!("failed to create Trash info dir: {e}"))?;

    let base_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "item".to_owned());

    let mut chosen = base_name.clone();
    let mut seq = 1u32;
    while files_dir.join(&chosen).exists() || info_dir.join(format!("{chosen}.trashinfo")).exists()
    {
        chosen = format!("{base_name}.{seq}");
        seq += 1;
    }

    let info_path = info_dir.join(format!("{chosen}.trashinfo"));
    let info_body = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode_path(&path.to_string_lossy()),
        iso_deletion_date()
    );
    std::fs::write(&info_path, info_body)
        .map_err(|e| format!("failed to write .trashinfo: {e}"))?;

    let dst = files_dir.join(&chosen);
    if let Err(e) = std::fs::rename(path, &dst) {
        let _ = std::fs::remove_file(&info_path);
        return Err(format!("failed to move item to Trash: {e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exists_write_append_read_and_size_limit() {
        let root = std::env::temp_dir().join(format!("mioclip_fs_ops_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let file = root.join("nested").join("note.md");
        let file_str = file.to_string_lossy().into_owned();

        assert!(!exists(&file_str).unwrap());
        write_text(&file_str, "# 日记\n第一行\n").unwrap();
        assert!(exists(&file_str).unwrap());
        append_text(&file_str, "第二行\n").unwrap();
        assert_eq!(read_text(&file_str).unwrap(), "# 日记\n第一行\n第二行\n");

        let var_name = format!("MIOCLIP_FS_TEST_DIR_{}", std::process::id());
        // SAFETY: unique process-scoped env var.
        unsafe { std::env::set_var(&var_name, root.to_string_lossy().as_ref()) };
        assert_eq!(
            read_text(&format!("${{{var_name}}}/nested/note.md")).unwrap(),
            "# 日记\n第一行\n第二行\n"
        );
        unsafe { std::env::remove_var(&var_name) };

        let oversized = "a".repeat(MAX_TEXT_FILE_BYTES + 1);
        assert!(write_text(&file_str, &oversized).is_err());
        assert!(append_text(&file_str, &oversized).is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dir_quota_enforced_for_cache_dir_and_allows_overwrite() {
        let root = std::env::temp_dir().join(format!("mioclip_cache_quota_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache_dir = root.join("cache").join("ext.demo");
        let outside = root.join("outside.txt");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let f1 = cache_dir.join("a.txt");
        std::fs::write(&f1, vec![b'x'; 80]).unwrap();

        // Exceeds limit on new file inside cacheDir
        let err =
            check_dir_quota_with_limit(&cache_dir.join("b.txt"), &cache_dir, "cacheDir", 30, 100)
                .unwrap_err();
        assert!(err.contains("cacheDir"));
        // Overwriting existing file replaces its bytes instead of double-counting
        assert!(check_dir_quota_with_limit(&f1, &cache_dir, "cacheDir", 90, 100).is_ok());
        assert!(check_dir_quota_with_limit(&f1, &cache_dir, "cacheDir", 101, 100).is_err());
        // Outside path is unaffected
        assert!(check_dir_quota_with_limit(&outside, &cache_dir, "cacheDir", 500, 100).is_ok());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_and_write_base64_roundtrip_data_uri_and_guards() {
        use base64::Engine as _;
        let root = std::env::temp_dir().join(format!("mioclip_fs_b64_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin_path = root.join("nested").join("shot.png");
        let bin_str = bin_path.to_string_lossy().into_owned();
        let raw_bytes: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0xFF];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&raw_bytes);
        let data_uri = format!("data:image/png;base64,\n{b64}  ");

        let written = write_base64(&bin_str, &data_uri).unwrap();
        assert_eq!(written, raw_bytes.len());
        assert_eq!(std::fs::read(&bin_path).unwrap(), raw_bytes);
        assert_eq!(read_base64(&bin_str).unwrap(), b64);

        assert!(write_base64(&bin_str, "!!!not-base64!!!").is_err());

        // Secret storage paths must stay inaccessible to base64 helpers.
        let secret_root = root.join("local").join("secret_storage");
        std::fs::create_dir_all(&secret_root).unwrap();
        let secret_file = secret_root.join("tok.bin");
        std::fs::write(&secret_file, b"secret").unwrap();
        crate::with_extension_scope_full(
            None,
            None,
            Some(secret_root.clone()),
            None,
            "ext.demo".into(),
            || {
                let s = secret_file.to_string_lossy().into_owned();
                assert!(read_base64(&s).is_err());
                assert!(write_base64(&s, &b64).is_err());
            },
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stat_read_dir_and_copy_file_with_guards_and_quota() {
        let root = std::env::temp_dir().join(format!("mioclip_fs_extra_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let local_dir = root.join("local");
        let secret_dir = local_dir.join("secret_storage");
        let data_dir = local_dir.join("data").join("ext.demo");
        std::fs::create_dir_all(&secret_dir).unwrap();
        std::fs::create_dir_all(&data_dir).unwrap();

        let visible_file = local_dir.join("hello.txt");
        let secrets_json = local_dir.join("secrets.json");
        std::fs::write(&visible_file, b"hello world").unwrap();
        std::fs::write(&secrets_json, b"{}").unwrap();
        std::fs::write(secret_dir.join("k.json"), b"{}").unwrap();

        let missing_stat = stat(&local_dir.join("missing.txt").to_string_lossy()).unwrap();
        assert!(!missing_stat.exists);

        let file_stat = stat(&visible_file.to_string_lossy()).unwrap();
        assert!(file_stat.exists && file_stat.is_file && !file_stat.is_dir);
        assert_eq!(file_stat.size, 11);

        let dir_stat = stat(&local_dir.to_string_lossy()).unwrap();
        assert!(dir_stat.exists && dir_stat.is_dir && !dir_stat.is_file);

        let dst_file = data_dir.join("copied.txt");
        let copied = copy_file(
            &visible_file.to_string_lossy(),
            &dst_file.to_string_lossy(),
            false,
        )
        .unwrap();
        assert_eq!(copied, 11);
        assert!(
            copy_file(
                &visible_file.to_string_lossy(),
                &dst_file.to_string_lossy(),
                false
            )
            .is_err()
        );
        assert_eq!(
            copy_file(
                &visible_file.to_string_lossy(),
                &dst_file.to_string_lossy(),
                true
            )
            .unwrap(),
            11
        );
        assert_eq!(std::fs::read(&dst_file).unwrap(), b"hello world");

        crate::with_extension_scope_full(
            None,
            None,
            Some(secret_dir.clone()),
            Some(data_dir.clone()),
            "ext.demo".into(),
            || {
                let entries = read_dir(&local_dir.to_string_lossy()).unwrap();
                let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
                assert!(names.contains(&"hello.txt"));
                assert!(entries.iter().all(|e| e.relative_path == e.name));
                assert!(!names.contains(&"secret_storage"));
                assert!(!names.contains(&"secrets.json"));

                // Recursive scan with extension filter, depth limit, and maxEntries.
                let nested_a = local_dir.join("sub1");
                let nested_b = nested_a.join("sub2");
                let nested_c = nested_b.join("sub3");
                std::fs::create_dir_all(&nested_c).unwrap();
                std::fs::write(nested_a.join("a.PNG"), b"1").unwrap();
                std::fs::write(nested_a.join("b.txt"), b"2").unwrap();
                std::fs::write(nested_b.join("c.png"), b"3").unwrap();
                std::fs::write(nested_c.join("d.png"), b"4").unwrap();

                let rec_imgs = read_dir_with_options(
                    &local_dir.to_string_lossy(),
                    &ReadDirOptions {
                        recursive: true,
                        extensions: vec![".png".into()],
                        ..Default::default()
                    },
                )
                .unwrap();
                let rels: Vec<_> = rec_imgs.iter().map(|e| e.relative_path.as_str()).collect();
                assert_eq!(
                    rels,
                    vec!["sub1/a.PNG", "sub1/sub2/c.png", "sub1/sub2/sub3/d.png"]
                );

                let shallow_imgs = read_dir_with_options(
                    &local_dir.to_string_lossy(),
                    &ReadDirOptions {
                        recursive: true,
                        max_depth: Some(1),
                        extensions: vec!["png".into()],
                        ..Default::default()
                    },
                )
                .unwrap();
                assert_eq!(
                    shallow_imgs
                        .iter()
                        .map(|e| e.relative_path.as_str())
                        .collect::<Vec<_>>(),
                    vec!["sub1/a.PNG"]
                );

                let with_dirs = read_dir_with_options(
                    &local_dir.to_string_lossy(),
                    &ReadDirOptions {
                        recursive: true,
                        max_depth: Some(1),
                        extensions: vec!["png".into()],
                        include_dirs: Some(true),
                        ..Default::default()
                    },
                )
                .unwrap();
                assert!(
                    with_dirs
                        .iter()
                        .any(|e| e.is_dir && e.relative_path == "sub1")
                );
                assert!(
                    !with_dirs
                        .iter()
                        .any(|e| e.relative_path.starts_with("secret_storage"))
                );

                let capped = read_dir_with_options(
                    &local_dir.to_string_lossy(),
                    &ReadDirOptions {
                        recursive: true,
                        max_entries: Some(2),
                        extensions: vec!["png".into()],
                        ..Default::default()
                    },
                )
                .unwrap();
                assert_eq!(capped.len(), 2);

                assert!(stat(&secrets_json.to_string_lossy()).is_err());
                assert!(
                    copy_file(
                        &secrets_json.to_string_lossy(),
                        &data_dir.join("steal.json").to_string_lossy(),
                        true
                    )
                    .is_err()
                );
                assert!(
                    copy_file(
                        &visible_file.to_string_lossy(),
                        &secret_dir.join("inject.txt").to_string_lossy(),
                        true
                    )
                    .is_err()
                );
            },
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mkdir_and_rename_files_and_dirs_with_guards() {
        let root = std::env::temp_dir().join(format!("mioclip_fs_mv_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let nested_dir = root.join("a").join("b");
        assert!(mkdir(&nested_dir.to_string_lossy()).unwrap());
        assert!(nested_dir.is_dir());

        let f1 = nested_dir.join("one.txt");
        let f2 = root.join("moved").join("two.txt");
        std::fs::write(&f1, b"alpha").unwrap();
        // Cannot mkdir over an existing file
        assert!(mkdir(&f1.to_string_lossy()).is_err());

        assert!(rename(&f1.to_string_lossy(), &f2.to_string_lossy(), false).unwrap());
        assert!(!f1.exists());
        assert_eq!(std::fs::read(&f2).unwrap(), b"alpha");

        // overwrite=false rejects existing file; overwrite=true replaces it
        let f3 = root.join("other.txt");
        std::fs::write(&f3, b"beta").unwrap();
        assert!(rename(&f3.to_string_lossy(), &f2.to_string_lossy(), false).is_err());
        assert!(rename(&f3.to_string_lossy(), &f2.to_string_lossy(), true).unwrap());
        assert_eq!(std::fs::read(&f2).unwrap(), b"beta");

        // Rename directory
        let d_dst = root.join("renamed_dir");
        assert!(
            rename(
                &nested_dir.to_string_lossy(),
                &d_dst.to_string_lossy(),
                false
            )
            .unwrap()
        );
        assert!(d_dst.is_dir());
        assert!(!nested_dir.exists());

        // Cannot overwrite existing directory or overwrite file with directory
        assert!(rename(&f2.to_string_lossy(), &d_dst.to_string_lossy(), true).is_err());
        assert!(rename(&d_dst.to_string_lossy(), &f2.to_string_lossy(), true).is_err());

        // Secret storage guard
        let secret_dir = root.join("local").join("secret_storage");
        std::fs::create_dir_all(&secret_dir).unwrap();
        crate::with_extension_scope_full(
            None,
            None,
            Some(secret_dir.clone()),
            None,
            "ext.demo".into(),
            || {
                assert!(mkdir(&secret_dir.join("sub").to_string_lossy()).is_err());
                assert!(
                    rename(
                        &f2.to_string_lossy(),
                        &secret_dir.join("steal.txt").to_string_lossy(),
                        true
                    )
                    .is_err()
                );
            },
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn trash_guards_reject_missing_roots_and_secrets() {
        let root = std::env::temp_dir().join(format!("mioclip_fs_trash_g_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        assert!(!trash(&root.join("missing.txt").to_string_lossy()).unwrap());

        #[cfg(windows)]
        assert!(trash(r"C:\").is_err());
        #[cfg(not(windows))]
        assert!(trash("/").is_err());

        let home_key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        if let Ok(home) = std::env::var(home_key)
            && !home.trim().is_empty()
        {
            assert!(trash(&home).is_err());
        }

        let secret_dir = root.join("local").join("secret_storage");
        std::fs::create_dir_all(&secret_dir).unwrap();
        let secret_file = secret_dir.join("k.json");
        std::fs::write(&secret_file, b"{}").unwrap();
        crate::with_extension_scope_full(
            None,
            None,
            Some(secret_dir),
            None,
            "ext.demo".into(),
            || {
                assert!(trash(&secret_file.to_string_lossy()).is_err());
            },
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn trash_moves_real_file_and_dir_to_recycle_bin() {
        let root = std::env::temp_dir().join(format!("mioclip_fs_trash_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let f = root.join("to_trash.txt");
        std::fs::write(&f, b"bye recycle bin").unwrap();
        let d = root.join("folder_to_trash");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("inside.txt"), b"inside").unwrap();

        assert!(trash(&f.to_string_lossy()).unwrap());
        assert!(!f.exists());
        assert!(!trash(&f.to_string_lossy()).unwrap());

        assert!(trash(&d.to_string_lossy()).unwrap());
        assert!(!d.exists());
        assert!(!trash(&d.to_string_lossy()).unwrap());

        let _ = std::fs::remove_dir_all(&root);
    }
}
