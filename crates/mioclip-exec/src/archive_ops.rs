//! Cross-platform ZIP archive operations for JS extensions (`mioclip.archive`).
//!
//! Security guarantees:
//! - Rejects Zip Slip entries (absolute paths, drive letters, NUL bytes, `..`, non-normal segments).
//! - Blocks protected secret storage paths on both archive sources and destinations.
//! - Skips symlinks when zipping directories and skips the destination archive itself.
//! - Streams extraction through `Read::take` caps (never trusting ZIP header sizes).
//! - Enforces extension `dataDir`/`cacheDir` disk quotas on written outputs.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Maximum cumulative uncompressed bytes allowed when creating or extracting an archive (4 GiB).
pub const MAX_ARCHIVE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Maximum single uncompressed entry size allowed when zipping or extracting (2 GiB).
pub const MAX_ARCHIVE_ENTRY_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Maximum number of entries allowed inside an archive.
pub const MAX_ARCHIVE_ENTRIES: usize = 4096;

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ZipSourceInput {
    Path(String),
    Mapped {
        path: String,
        #[serde(default)]
        name: Option<String>,
    },
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZipOptions {
    #[serde(default)]
    pub level: Option<u32>,
    #[serde(default)]
    pub overwrite: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZipResult {
    pub path: String,
    pub entries: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnzipOptions {
    #[serde(default)]
    pub overwrite: Option<bool>,
    #[serde(default)]
    pub max_bytes: Option<u64>,
    #[serde(default)]
    pub max_entries: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnzipResult {
    pub dest_dir: String,
    pub files: Vec<String>,
    pub entries: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveEntryInfo {
    pub name: String,
    pub size: u64,
    pub compressed_size: u64,
    pub is_dir: bool,
}

/// Validates that a ZIP entry name is strictly relative with no traversal or drive prefix.
pub fn sanitize_zip_entry_path(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty()
        || raw.contains('\0')
        || raw.starts_with('/')
        || raw.starts_with('\\')
        || raw.contains(':')
    {
        return Err(format!("unsafe archive entry path: {raw}"));
    }
    let normalized = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(format!("archive entry path traversal rejected: {raw}"));
        }
        let p = Path::new(part);
        if p.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(format!("invalid archive entry path segment: {raw}"));
        }
        out.push(part);
    }
    Ok(out)
}

/// Masks a ZIP entry's Unix mode down to standard `rwxrwxrwx` permission bits,
/// stripping file-type and special (`setuid`/`setgid`/`sticky`) bits.
#[cfg_attr(not(any(unix, test)), allow(dead_code))]
fn sanitize_unix_mode(raw: u32) -> Option<u32> {
    let safe = raw & 0o777;
    (safe != 0).then_some(safe)
}

fn path_to_posix(path: &Path) -> String {
    let mut parts = Vec::new();
    for c in path.components() {
        if let Component::Normal(seg) = c {
            parts.push(seg.to_string_lossy().into_owned());
        }
    }
    parts.join("/")
}

struct ZipBuildState {
    entries: usize,
    total_bytes: u64,
    dest_norm: PathBuf,
    tmp_norm: PathBuf,
}

fn add_file_to_zip<W: Write + io::Seek>(
    zip: &mut ZipWriter<W>,
    opts: SimpleFileOptions,
    file_path: &Path,
    entry_name: &str,
    state: &mut ZipBuildState,
) -> Result<(), String> {
    let file_norm = crate::storage::normalize_path_for_compare(file_path);
    if file_norm == state.dest_norm || file_norm == state.tmp_norm {
        return Ok(());
    }
    crate::fs_ops::guard_not_protected_secret_path(file_path)?;
    if state.entries >= MAX_ARCHIVE_ENTRIES {
        return Err(format!(
            "archive entry count exceeds {MAX_ARCHIVE_ENTRIES} limit"
        ));
    }
    let meta = fs::symlink_metadata(file_path)
        .map_err(|e| format!("failed to stat source file ({entry_name}): {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(());
    }
    if meta.len() > MAX_ARCHIVE_ENTRY_BYTES {
        return Err(format!(
            "source file exceeds {MAX_ARCHIVE_ENTRY_BYTES} bytes limit ({entry_name})"
        ));
    }
    let next_total = state.total_bytes.saturating_add(meta.len());
    if next_total > MAX_ARCHIVE_BYTES {
        return Err(format!(
            "archive uncompressed size exceeds {MAX_ARCHIVE_BYTES} bytes limit"
        ));
    }
    let mut reader = File::open(file_path)
        .map_err(|e| format!("failed to open source file ({entry_name}): {e}"))?;
    zip.start_file(entry_name, opts)
        .map_err(|e| format!("failed to start zip entry ({entry_name}): {e}"))?;
    let mut limited = (&mut reader).take(MAX_ARCHIVE_ENTRY_BYTES + 1);
    let copied = io::copy(&mut limited, zip)
        .map_err(|e| format!("failed to compress zip entry ({entry_name}): {e}"))?;
    if copied > MAX_ARCHIVE_ENTRY_BYTES {
        return Err(format!(
            "source file exceeded {MAX_ARCHIVE_ENTRY_BYTES} bytes limit ({entry_name})"
        ));
    }
    let updated_total = state.total_bytes.saturating_add(copied);
    if updated_total > MAX_ARCHIVE_BYTES {
        return Err(format!(
            "archive uncompressed size exceeds {MAX_ARCHIVE_BYTES} bytes limit"
        ));
    }
    state.total_bytes = updated_total;
    state.entries += 1;
    Ok(())
}

fn add_dir_to_zip<W: Write + io::Seek>(
    zip: &mut ZipWriter<W>,
    opts: SimpleFileOptions,
    dir_path: &Path,
    prefix: &Path,
    state: &mut ZipBuildState,
) -> Result<(), String> {
    let mut children: Vec<_> = fs::read_dir(dir_path)
        .map_err(|e| format!("failed to read source directory: {e}"))?
        .filter_map(|e| e.ok())
        .collect();
    children.sort_by_key(|e| e.file_name());

    for entry in children {
        let child_path = entry.path();
        if crate::fs_ops::guard_not_protected_secret_path(&child_path).is_err() {
            continue;
        }
        let child_meta = match fs::symlink_metadata(&child_path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if child_meta.file_type().is_symlink() {
            continue;
        }
        let child_name = entry.file_name().to_string_lossy().into_owned();
        let rel = if prefix.as_os_str().is_empty() {
            PathBuf::from(&child_name)
        } else {
            prefix.join(&child_name)
        };
        let sanitized = sanitize_zip_entry_path(&path_to_posix(&rel))?;
        if child_meta.is_dir() {
            add_dir_to_zip(zip, opts, &child_path, &sanitized, state)?;
        } else if child_meta.is_file() {
            let entry_name = path_to_posix(&sanitized);
            if !entry_name.is_empty() {
                add_file_to_zip(zip, opts, &child_path, &entry_name, state)?;
            }
        }
    }
    Ok(())
}

/// Creates a ZIP archive at `dest_raw` from one or more file/directory sources.
pub fn zip_paths(
    sources: &[ZipSourceInput],
    dest_raw: &str,
    opts: &ZipOptions,
) -> Result<ZipResult, String> {
    if sources.is_empty() {
        return Err("archive.zip requires at least one source path".into());
    }
    let dest = crate::fs_ops::resolve_path(dest_raw)?;
    crate::fs_ops::guard_not_protected_secret_path(&dest)?;
    let overwrite = opts.overwrite.unwrap_or(true);
    if !overwrite && dest.exists() {
        return Err("destination archive already exists".into());
    }
    let level = opts.level.unwrap_or(6).min(9);
    let zip_opts = if level == 0 {
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
    } else {
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(level as i64))
    };

    crate::fs_ops::ensure_parent_dir(&dest)?;
    let tmp_path = crate::fs_ops::unique_tmp_path(&dest);
    let mut state = ZipBuildState {
        entries: 0,
        total_bytes: 0,
        dest_norm: crate::storage::normalize_path_for_compare(&dest),
        tmp_norm: crate::storage::normalize_path_for_compare(&tmp_path),
    };

    let build_res = (|| -> Result<(), String> {
        let out_file = File::create(&tmp_path)
            .map_err(|e| format!("failed to create temporary archive: {e}"))?;
        let mut zip = ZipWriter::new(out_file);

        for src in sources {
            let (raw_path, custom_name) = match src {
                ZipSourceInput::Path(p) => (p.as_str(), None),
                ZipSourceInput::Mapped { path, name } => (
                    path.as_str(),
                    name.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                ),
            };
            let src_path = crate::fs_ops::resolve_path(raw_path)?;
            crate::fs_ops::guard_not_protected_secret_path(&src_path)?;
            let src_meta = fs::symlink_metadata(&src_path)
                .map_err(|e| format!("failed to stat archive source ({raw_path}): {e}"))?;
            if src_meta.file_type().is_symlink() {
                continue;
            }
            let base_rel = if let Some(name) = custom_name {
                sanitize_zip_entry_path(name)?
            } else if let Some(fname) = src_path.file_name() {
                sanitize_zip_entry_path(&fname.to_string_lossy())?
            } else {
                PathBuf::new()
            };

            if src_meta.is_dir() {
                add_dir_to_zip(&mut zip, zip_opts, &src_path, &base_rel, &mut state)?;
            } else if src_meta.is_file() {
                let entry_name = path_to_posix(&base_rel);
                if entry_name.is_empty() {
                    return Err(format!(
                        "cannot determine archive entry name for: {raw_path}"
                    ));
                }
                add_file_to_zip(&mut zip, zip_opts, &src_path, &entry_name, &mut state)?;
            } else {
                return Err(format!(
                    "archive source is not a file or directory: {raw_path}"
                ));
            }
        }

        let mut finished = zip
            .finish()
            .map_err(|e| format!("failed to finalize archive: {e}"))?;
        finished
            .flush()
            .map_err(|e| format!("failed to flush archive: {e}"))?;
        Ok(())
    })();

    if let Err(e) = build_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    let zip_bytes = match fs::metadata(&tmp_path) {
        Ok(m) => m.len(),
        Err(e) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("failed to stat generated archive: {e}"));
        }
    };
    if let Err(e) = crate::fs_ops::enforce_local_dir_quota(&dest, zip_bytes) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp_path, &dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to write destination archive: {e}"));
    }

    tracing::info!(
        entries = state.entries,
        bytes = zip_bytes,
        "mioclip.archive.zip"
    );
    Ok(ZipResult {
        path: dest.to_string_lossy().into_owned(),
        entries: state.entries,
        bytes: zip_bytes,
    })
}

#[cfg(windows)]
fn cleanup_stale_old_siblings(out_path: &Path) {
    let Some(parent) = out_path.parent() else {
        return;
    };
    let Some(file_name) = out_path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let prefix = format!(".{file_name}.mioclip-old-");
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        if let Ok(name) = entry.file_name().into_string()
            && name.starts_with(&prefix)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn rename_replacing_extracted(tmp_path: &Path, out_path: &Path) -> io::Result<()> {
    #[cfg(not(windows))]
    {
        fs::rename(tmp_path, out_path)
    }
    #[cfg(windows)]
    {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_OLD_FILE_ID: AtomicU64 = AtomicU64::new(1);

        cleanup_stale_old_siblings(out_path);
        let mut last_err = None;
        for delay_ms in [0_u64, 20, 50, 100, 200] {
            if delay_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            }
            match fs::rename(tmp_path, out_path) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    last_err = Some(e);
                }
                Err(e) => return Err(e),
            }
        }
        if out_path.is_file()
            && let Some(file_name) = out_path.file_name().and_then(|n| n.to_str())
        {
            let seq = NEXT_OLD_FILE_ID.fetch_add(1, Ordering::Relaxed);
            let old_path = out_path.with_file_name(format!(
                ".{file_name}.mioclip-old-{}-{seq}",
                std::process::id()
            ));
            // Windows rejects overwriting a running .exe, but permits renaming it aside on the same volume.
            if fs::rename(out_path, &old_path).is_ok() {
                match fs::rename(tmp_path, out_path) {
                    Ok(()) => {
                        let _ = fs::remove_file(&old_path);
                        return Ok(());
                    }
                    Err(e) => {
                        let _ = fs::rename(&old_path, out_path);
                        return Err(e);
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| io::Error::other("rename failed")))
    }
}

/// Lists entries inside an existing ZIP archive without extracting them.
pub fn list_zip(zip_raw: &str) -> Result<Vec<ArchiveEntryInfo>, String> {
    let zip_path = crate::fs_ops::resolve_path(zip_raw)?;
    crate::fs_ops::guard_not_protected_secret_path(&zip_path)?;
    let meta = fs::metadata(&zip_path).map_err(|e| format!("failed to stat archive: {e}"))?;
    if !meta.is_file() {
        return Err("archive path is not a regular file".into());
    }
    let file = File::open(&zip_path).map_err(|e| format!("failed to open archive: {e}"))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| format!("failed to read zip archive: {e}"))?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(format!(
            "archive contains too many entries ({} > {MAX_ARCHIVE_ENTRIES})",
            archive.len()
        ));
    }
    let mut out = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("failed to read archive entry {i}: {e}"))?;
        let name = entry
            .name()
            .map_err(|e| format!("invalid archive entry name at index {i}: {e}"))?
            .into_owned();
        out.push(ArchiveEntryInfo {
            is_dir: entry.is_dir(),
            size: entry.size(),
            compressed_size: entry.compressed_size(),
            name,
        });
    }
    Ok(out)
}

/// Safely extracts a ZIP archive into `dest_dir_raw`, blocking Zip Slip and zip bombs.
pub fn unzip_to_dir(
    zip_raw: &str,
    dest_dir_raw: &str,
    opts: &UnzipOptions,
) -> Result<UnzipResult, String> {
    let zip_path = crate::fs_ops::resolve_path(zip_raw)?;
    let dest_dir = crate::fs_ops::resolve_path(dest_dir_raw)?;
    crate::fs_ops::guard_not_protected_secret_path(&zip_path)?;
    crate::fs_ops::guard_not_protected_secret_path(&dest_dir)?;

    let meta = fs::metadata(&zip_path).map_err(|e| format!("failed to stat archive: {e}"))?;
    if !meta.is_file() {
        return Err("archive path is not a regular file".into());
    }
    let overwrite = opts.overwrite.unwrap_or(true);
    let max_bytes = opts
        .max_bytes
        .unwrap_or(MAX_ARCHIVE_BYTES)
        .min(MAX_ARCHIVE_BYTES);
    let max_entries = opts
        .max_entries
        .unwrap_or(MAX_ARCHIVE_ENTRIES)
        .min(MAX_ARCHIVE_ENTRIES);

    let file = File::open(&zip_path).map_err(|e| format!("failed to open archive: {e}"))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| format!("failed to read zip archive: {e}"))?;
    if archive.len() > max_entries {
        return Err(format!(
            "archive contains too many entries ({} > {max_entries})",
            archive.len()
        ));
    }

    fs::create_dir_all(&dest_dir)
        .map_err(|e| format!("failed to create destination directory: {e}"))?;

    let mut files = Vec::new();
    let mut total_bytes: u64 = 0;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("failed to read archive entry {i}: {e}"))?;
        #[cfg(unix)]
        let unix_mode = entry.unix_mode();
        let raw_name = entry
            .name()
            .map_err(|e| format!("invalid archive entry name at index {i}: {e}"))?
            .into_owned();
        let rel_path = sanitize_zip_entry_path(&raw_name)?;
        if rel_path.as_os_str().is_empty() {
            continue;
        }
        let out_path = dest_dir.join(&rel_path);
        if !crate::storage::path_is_inside_dir(&out_path, &dest_dir) {
            return Err(format!("archive entry escapes destination dir: {raw_name}"));
        }
        crate::fs_ops::guard_not_protected_secret_path(&out_path)?;

        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("failed to create extracted directory: {e}"))?;
            continue;
        }
        if !overwrite && out_path.exists() {
            return Err(format!(
                "destination file already exists: {}",
                path_to_posix(&rel_path)
            ));
        }
        crate::fs_ops::ensure_parent_dir(&out_path)?;

        let tmp_path = crate::fs_ops::unique_tmp_path(&out_path);
        let copy_res = (|| -> Result<u64, String> {
            let mut out_file = File::create(&tmp_path)
                .map_err(|e| format!("failed to create extracted file: {e}"))?;
            let remaining = max_bytes.saturating_sub(total_bytes);
            let entry_cap = MAX_ARCHIVE_ENTRY_BYTES.min(remaining);
            let mut limited = (&mut entry).take(entry_cap.saturating_add(1));
            let written = io::copy(&mut limited, &mut out_file)
                .map_err(|e| format!("failed to extract archive entry ({raw_name}): {e}"))?;
            if written > MAX_ARCHIVE_ENTRY_BYTES {
                return Err(format!(
                    "archive entry exceeds {MAX_ARCHIVE_ENTRY_BYTES} bytes limit ({raw_name})"
                ));
            }
            if written > remaining {
                return Err(format!("extracted archive exceeds {max_bytes} bytes limit"));
            }
            out_file
                .flush()
                .map_err(|e| format!("failed to flush extracted file: {e}"))?;
            Ok(written)
        })();

        let written = match copy_res {
            Ok(n) => n,
            Err(e) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(e);
            }
        };
        if let Err(e) = crate::fs_ops::enforce_local_dir_quota(&out_path, written) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }
        #[cfg(unix)]
        if let Some(safe_mode) = unix_mode.and_then(sanitize_unix_mode) {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(safe_mode)) {
                tracing::warn!(
                    path = %out_path.display(),
                    mode = format_args!("{safe_mode:o}"),
                    error = %e,
                    "mioclip.archive.unzip failed to restore unix permissions"
                );
            }
        }
        if let Err(e) = rename_replacing_extracted(&tmp_path, &out_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("failed to finalize extracted file: {e}"));
        }

        total_bytes = total_bytes.saturating_add(written);
        files.push(path_to_posix(&rel_path));
    }

    tracing::info!(
        entries = files.len(),
        bytes = total_bytes,
        "mioclip.archive.unzip"
    );
    Ok(UnzipResult {
        dest_dir: dest_dir.to_string_lossy().into_owned(),
        entries: files.len(),
        files,
        bytes: total_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("mioclip_archive_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn zip_list_and_unzip_roundtrip_with_mapped_names() {
        let root = temp_root("roundtrip");
        let src_dir = root.join("src");
        let nested = src_dir.join("blobs");
        fs::create_dir_all(&nested).unwrap();
        let index_file = src_dir.join("index.json");
        let blob_file = nested.join("a.txt");
        let extra_file = root.join("note.md");
        fs::write(&index_file, r#"[{"id":1}]"#).unwrap();
        fs::write(&blob_file, "hello clipboard blob").unwrap();
        fs::write(&extra_file, "# extra").unwrap();

        let archive_path = root.join("out.zip");
        let zres = zip_paths(
            &[
                ZipSourceInput::Path(index_file.to_string_lossy().into_owned()),
                ZipSourceInput::Mapped {
                    path: nested.to_string_lossy().into_owned(),
                    name: Some("data/blobs".into()),
                },
                ZipSourceInput::Mapped {
                    path: extra_file.to_string_lossy().into_owned(),
                    name: Some("docs/note.md".into()),
                },
            ],
            &archive_path.to_string_lossy(),
            &ZipOptions::default(),
        )
        .unwrap();
        assert_eq!(zres.entries, 3);
        assert!(zres.bytes > 0);

        // overwrite: false must reject existing destination
        assert!(
            zip_paths(
                &[ZipSourceInput::Path(
                    index_file.to_string_lossy().into_owned()
                )],
                &archive_path.to_string_lossy(),
                &ZipOptions {
                    level: None,
                    overwrite: Some(false),
                },
            )
            .is_err()
        );

        let listed = list_zip(&archive_path.to_string_lossy()).unwrap();
        let names: Vec<_> = listed.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"index.json"));
        assert!(names.contains(&"data/blobs/a.txt"));
        assert!(names.contains(&"docs/note.md"));

        let extract_dir = root.join("extracted");
        let ures = unzip_to_dir(
            &archive_path.to_string_lossy(),
            &extract_dir.to_string_lossy(),
            &UnzipOptions::default(),
        )
        .unwrap();
        assert_eq!(ures.entries, 3);
        assert_eq!(
            fs::read_to_string(extract_dir.join("index.json")).unwrap(),
            r#"[{"id":1}]"#
        );
        assert_eq!(
            fs::read_to_string(extract_dir.join("data/blobs/a.txt")).unwrap(),
            "hello clipboard blob"
        );
        assert_eq!(
            fs::read_to_string(extract_dir.join("docs/note.md")).unwrap(),
            "# extra"
        );

        // overwrite: false must fail on existing extracted files
        assert!(
            unzip_to_dir(
                &archive_path.to_string_lossy(),
                &extract_dir.to_string_lossy(),
                &UnzipOptions {
                    overwrite: Some(false),
                    max_bytes: None,
                    max_entries: None,
                },
            )
            .is_err()
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_zip_slip_entries() {
        let root = temp_root("zipslip");
        for bad in [
            "../evil.txt",
            "/abs.txt",
            "\\win.txt",
            "C:evil.txt",
            "a/../../b",
        ] {
            assert!(
                sanitize_zip_entry_path(bad).is_err(),
                "expected error for {bad}"
            );
            let bad_zip = root.join("bad.zip");
            let f = File::create(&bad_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            zw.start_file(bad, SimpleFileOptions::default()).unwrap();
            zw.write_all(b"pwned").unwrap();
            zw.finish().unwrap();
            let dest = root.join("dest");
            assert!(
                unzip_to_dir(
                    &bad_zip.to_string_lossy(),
                    &dest.to_string_lossy(),
                    &UnzipOptions::default()
                )
                .is_err(),
                "expected unzip rejection for {bad}"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn blocks_protected_secret_storage_paths() {
        let root = temp_root("secret_guard");
        let secret_dir = root.join("local").join("secret_storage");
        fs::create_dir_all(&secret_dir).unwrap();
        let secret_file = secret_dir.join("tok.json");
        fs::write(&secret_file, b"secret").unwrap();
        let ok_file = root.join("ok.txt");
        fs::write(&ok_file, b"ok").unwrap();
        let archive_path = root.join("ok.zip");
        zip_paths(
            &[ZipSourceInput::Path(ok_file.to_string_lossy().into_owned())],
            &archive_path.to_string_lossy(),
            &ZipOptions::default(),
        )
        .unwrap();

        crate::with_extension_scope_full(
            None,
            None,
            Some(secret_dir.clone()),
            None,
            "ext.demo".into(),
            || {
                assert!(
                    zip_paths(
                        &[ZipSourceInput::Path(
                            secret_file.to_string_lossy().into_owned()
                        )],
                        &root.join("leak.zip").to_string_lossy(),
                        &ZipOptions::default(),
                    )
                    .is_err()
                );
                assert!(
                    zip_paths(
                        &[ZipSourceInput::Path(ok_file.to_string_lossy().into_owned())],
                        &secret_dir.join("out.zip").to_string_lossy(),
                        &ZipOptions::default(),
                    )
                    .is_err()
                );
                assert!(
                    unzip_to_dir(
                        &archive_path.to_string_lossy(),
                        &secret_dir.to_string_lossy(),
                        &UnzipOptions::default(),
                    )
                    .is_err()
                );
            },
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sanitize_unix_mode_strips_special_bits() {
        assert_eq!(sanitize_unix_mode(0o100755), Some(0o755));
        assert_eq!(sanitize_unix_mode(0o104755), Some(0o755));
        assert_eq!(sanitize_unix_mode(0o102755), Some(0o755));
        assert_eq!(sanitize_unix_mode(0o101777), Some(0o777));
        assert_eq!(sanitize_unix_mode(0), None);
    }

    #[cfg(windows)]
    #[test]
    fn unzip_replaces_real_running_exe_process() {
        use std::process::{Child, Command, Stdio};

        struct ChildGuard(Option<Child>);
        impl Drop for ChildGuard {
            fn drop(&mut self) {
                if let Some(mut c) = self.0.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
        }

        let cmd_src = std::env::var_os("COMSPEC")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        let root = temp_root("win_real_running_exe");
        let dest = root.join("dest");
        fs::create_dir_all(&dest).unwrap();
        let exe_path = dest.join("live_tool.exe");
        fs::copy(&cmd_src, &exe_path).unwrap();

        let child = Command::new(&exe_path)
            .args(["/C", "ping", "-n", "15", "127.0.0.1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut guard = ChildGuard(Some(child));
        std::thread::sleep(std::time::Duration::from_millis(120));
        assert!(
            guard.0.as_mut().unwrap().try_wait().unwrap().is_none(),
            "expected live_tool.exe process to still be running"
        );

        let make_zip = |name: &str, content: &[u8]| {
            let zip_path = root.join(name);
            let f = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            zw.start_file("live_tool.exe", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(content).unwrap();
            zw.finish().unwrap();
            zip_path
        };

        let zip_v2 = make_zip("v2.zip", b"replaced-while-running-v2");
        unzip_to_dir(
            &zip_v2.to_string_lossy(),
            &dest.to_string_lossy(),
            &UnzipOptions {
                overwrite: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(fs::read(&exe_path).unwrap(), b"replaced-while-running-v2");
        assert!(
            guard.0.as_mut().unwrap().try_wait().unwrap().is_none(),
            "old process should still be alive right after atomic move-aside"
        );

        drop(guard);
        std::thread::sleep(std::time::Duration::from_millis(100));
        let zip_v3 = make_zip("v3.zip", b"replaced-v3");
        unzip_to_dir(
            &zip_v3.to_string_lossy(),
            &dest.to_string_lossy(),
            &UnzipOptions {
                overwrite: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(fs::read(&exe_path).unwrap(), b"replaced-v3");
        let leftovers: Vec<_> = fs::read_dir(&dest)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.contains(".mioclip-old-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "expected old siblings cleaned after process exit: {leftovers:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn unzip_replaces_locked_executable_by_moving_aside() {
        use std::os::windows::fs::OpenOptionsExt;

        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_DELETE: u32 = 0x0000_0004;

        let root = temp_root("win_locked_exe");
        let dest = root.join("dest");
        fs::create_dir_all(&dest).unwrap();
        let exe_path = dest.join("tool.exe");
        fs::write(&exe_path, b"old-binary-v1").unwrap();

        let make_zip = |name: &str, content: &[u8]| {
            let zip_path = root.join(name);
            let f = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            zw.start_file("tool.exe", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(content).unwrap();
            zw.finish().unwrap();
            zip_path
        };

        let zip_v2 = make_zip("v2.zip", b"new-binary-v2");
        // Hold a handle simulating a running Windows executable (no write share, delete/rename share allowed).
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(&exe_path)
            .unwrap();

        unzip_to_dir(
            &zip_v2.to_string_lossy(),
            &dest.to_string_lossy(),
            &UnzipOptions {
                overwrite: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(fs::read(&exe_path).unwrap(), b"new-binary-v2");

        drop(locked);
        let zip_v3 = make_zip("v3.zip", b"new-binary-v3");
        unzip_to_dir(
            &zip_v3.to_string_lossy(),
            &dest.to_string_lossy(),
            &UnzipOptions {
                overwrite: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(fs::read(&exe_path).unwrap(), b"new-binary-v3");
        let leftovers: Vec<_> = fs::read_dir(&dest)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.contains(".mioclip-old-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "expected old siblings cleaned: {leftovers:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn unzip_restores_safe_unix_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_root("unix_perms");
        let zip_path = root.join("tool.zip");
        let f = File::create(&zip_path).unwrap();
        let mut zw = ZipWriter::new(f);
        zw.start_file(
            "tool",
            SimpleFileOptions::default().unix_permissions(0o104755),
        )
        .unwrap();
        zw.write_all(b"#!/bin/sh\necho ok\n").unwrap();
        zw.finish().unwrap();

        let dest = root.join("dest");
        unzip_to_dir(
            &zip_path.to_string_lossy(),
            &dest.to_string_lossy(),
            &UnzipOptions::default(),
        )
        .unwrap();
        let mode = fs::metadata(dest.join("tool"))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(mode, 0o755);

        let _ = fs::remove_dir_all(&root);
    }
}
