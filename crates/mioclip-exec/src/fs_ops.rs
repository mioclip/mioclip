//! Minimal cross-platform UTF-8 text file operations for JS extensions (`mioclip.fs`).

use std::io::Write;
use std::path::{Path, PathBuf};

/// Safety limit on read/write/append text file size (4 MiB).
pub const MAX_TEXT_FILE_BYTES: usize = 4 * 1024 * 1024;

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

fn enforce_local_dir_quota(path: &Path, new_file_bytes: u64) -> Result<(), String> {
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

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("mioclip");
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_name = format!(".{file_name}.mioclip-tmp-{}-{seq}", std::process::id());
    let tmp_path = path.with_file_name(tmp_name);
    if std::fs::write(&tmp_path, content.as_bytes()).is_ok() {
        if std::fs::rename(&tmp_path, &path).is_ok() {
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp_path);
    }
    std::fs::write(&path, content.as_bytes()).map_err(|e| format!("failed to write file: {e}"))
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
}
