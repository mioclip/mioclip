//! Portable `.zip` backup archive creation, inspection, and safe restoration.
//!
//! Archive layout (`mioclip.backup/v1`):
//! - `manifest.json`: schema, appVersion, createdAt, deviceName, includesSecrets, counts
//! - `settings.json`: syncable settings (`Settings::sync_value()`, zero secrets and zero display/local keys)
//! - `secrets.json`: extension API keys (`local/secrets.json`), included ONLY when `includesSecrets` is true
//! - `secret_storage.json`: per-extension secret KV storage (`mioclip.storage.secret` / `local/secret_storage/`), included ONLY when `includesSecrets` is true
//! - `rule_subscriptions.json`: subscribed rules metadata (if present)
//! - `rules/...`: locally imported rule packs (if present)
//! - `sync_storage/...`: per-extension syncable JSON state (`mioclip.storage.sync`, if present)
//! - `extensions/...`: installed extension directories
//!
//! Machine-local data under `local/` (`locals.json`, `cloud_sync.json`, `stats.json`,
//! `mioclip.log`, `diagnostic.log`, `rules_cache/`) is never included in backups or overwritten on restore.
//! `local/secrets.json` and `local/secret_storage/` are restored/cleared only when the archive has `includesSecrets: true`.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use mioclip_runtime::settings::Settings;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::backend::{BackupPreview, BackupRestoreReport, BackupSummary};

pub const BACKUP_SCHEMA: &str = "mioclip.backup/v1";
pub const SYNC_ARCHIVE_FILENAME: &str = "mioclip-sync.zip";
pub const MAX_BACKUP_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 16 * 1024 * 1024;
const MAX_BACKUP_ENTRIES: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    pub schema: String,
    pub app_version: String,
    pub created_at: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub includes_secrets: bool,
    #[serde(default)]
    pub extension_count: usize,
    #[serde(default)]
    pub rule_count: usize,
    #[serde(default)]
    pub subscription_count: usize,
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Converts epoch ms into `(year, month, day, hour, minute, second)` UTC using Howard Hinnant's algorithm.
fn civil_utc_parts(millis: u64) -> (i64, u64, u64, i64, i64, i64) {
    let total_secs = (millis / 1000) as i64;
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if month <= 2 { 1 } else { 0 };
    (year, month, day, hour, minute, second)
}

/// Formats epoch ms as `(ISO-8601 UTC, YYYYMMDD-HHMMSS)`.
pub fn format_utc_timestamps(millis: u64) -> (String, String) {
    let (y, m, d, h, min, s) = civil_utc_parts(millis);
    (
        format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}Z"),
        format!("{y:04}{m:02}{d:02}-{h:02}{min:02}{s:02}"),
    )
}

/// Formats epoch ms as AWS SigV4 `(YYYYMMDD, YYYYMMDDTHHMMSSZ)`.
pub fn format_amz_timestamps(millis: u64) -> (String, String) {
    let (y, m, d, h, min, s) = civil_utc_parts(millis);
    (
        format!("{y:04}{m:02}{d:02}"),
        format!("{y:04}{m:02}{d:02}T{h:02}{min:02}{s:02}Z"),
    )
}

pub fn default_backup_filename() -> String {
    let (_, stamp) = format_utc_timestamps(now_millis());
    format!("MioClip-Backup-{stamp}.zip")
}

fn current_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Windows".into())
}

fn should_skip_file(name: &str) -> bool {
    name.eq_ignore_ascii_case(".DS_Store")
        || name.eq_ignore_ascii_case("thumbs.db")
        || name.ends_with(".tmp")
}

fn add_dir_recursive<W: Write + std::io::Seek>(
    zip: &mut ZipWriter<W>,
    opts: SimpleFileOptions,
    base: &Path,
    prefix: &str,
) -> Result<(), String> {
    if !base.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<_> = fs::read_dir(base)
        .map_err(|e| format!("读取扩展目录失败: {e}"))?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if should_skip_file(&name) {
            continue;
        }
        let ft = entry
            .file_type()
            .map_err(|e| format!("读取文件类型失败 ({prefix}/{name}): {e}"))?;
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        let rel = format!("{prefix}/{name}");
        if ft.is_dir() {
            add_dir_recursive(zip, opts, &path, &rel)?;
        } else if ft.is_file() {
            let bytes = fs::read(&path).map_err(|e| format!("读取扩展文件失败 ({rel}): {e}"))?;
            zip.start_file(&rel, opts)
                .map_err(|e| format!("写入压缩包失败 ({rel}): {e}"))?;
            zip.write_all(&bytes)
                .map_err(|e| format!("写入压缩包数据失败 ({rel}): {e}"))?;
        }
    }
    Ok(())
}

fn count_extension_dirs(ext_dir: &Path) -> usize {
    let Ok(rd) = fs::read_dir(ext_dir) else {
        return 0;
    };
    rd.filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .count()
}

fn count_subscriptions_in_file(path: &Path) -> usize {
    let Ok(raw) = fs::read_to_string(path) else {
        return 0;
    };
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| {
            v.as_array().map(|a| a.len()).or_else(|| {
                v.get("subscriptions")
                    .and_then(|s| s.as_array())
                    .map(|a| a.len())
            })
        })
        .unwrap_or(0)
}

/// Validates that a ZIP entry name is a strictly relative path with no traversal or drive prefix.
fn sanitize_zip_path(name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.starts_with('/') || name.starts_with('\\') || name.contains(':') {
        return Err(format!("备份包包含不安全路径: {name}"));
    }
    let normalized = name.replace('\\', "/");
    let mut out = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(format!("备份包包含路径穿越: {name}"));
        }
        let p = Path::new(part);
        if p.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(format!("备份包包含非法路径段: {name}"));
        }
        out.push(part);
    }
    Ok(out)
}

/// Creates a portable MioClip backup archive in memory.
pub fn create_backup_bytes(
    config_dir: &Path,
    prefs: &Settings,
    subs_count: usize,
    include_secrets: bool,
) -> Result<(Vec<u8>, BackupSummary), String> {
    let ext_dir = config_dir.join("extensions");
    let ext_count = count_extension_dirs(&ext_dir);
    let subs_file = config_dir.join("rule_subscriptions.json");
    let effective_subs_count = if subs_count > 0 {
        subs_count
    } else {
        count_subscriptions_in_file(&subs_file)
    };
    let rule_count = prefs.app_rules.len() + prefs.excluded_urls.len();
    let (created_at, _) = format_utc_timestamps(now_millis());

    let manifest = BackupManifest {
        schema: BACKUP_SCHEMA.into(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        created_at: created_at.clone(),
        device_name: current_device_name(),
        includes_secrets: include_secrets,
        extension_count: ext_count,
        rule_count,
        subscription_count: effective_subs_count,
    };

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| format!("序列化 manifest 失败: {e}"))?;
        zip.start_file("manifest.json", opts)
            .map_err(|e| format!("写入 manifest 失败: {e}"))?;
        zip.write_all(&manifest_bytes)
            .map_err(|e| format!("写入 manifest 数据失败: {e}"))?;

        let settings_bytes = serde_json::to_vec_pretty(&prefs.sync_value())
            .map_err(|e| format!("序列化 settings 失败: {e}"))?;
        zip.start_file("settings.json", opts)
            .map_err(|e| format!("写入 settings 失败: {e}"))?;
        zip.write_all(&settings_bytes)
            .map_err(|e| format!("写入 settings 数据失败: {e}"))?;

        if include_secrets {
            if !prefs.secret_extension_options.is_empty() {
                let secrets_bytes = serde_json::to_vec_pretty(&prefs.secret_value())
                    .map_err(|e| format!("序列化 secrets 失败: {e}"))?;
                zip.start_file("secrets.json", opts)
                    .map_err(|e| format!("写入 secrets 失败: {e}"))?;
                zip.write_all(&secrets_bytes)
                    .map_err(|e| format!("写入 secrets 数据失败: {e}"))?;
            }
            let secret_storage = mioclip_exec::storage::export_all_secret_storage(
                &config_dir.join("local").join("secret_storage"),
            )?;
            if !secret_storage.is_empty() {
                let ss_bytes = serde_json::to_vec_pretty(&secret_storage)
                    .map_err(|e| format!("序列化 secret_storage 失败: {e}"))?;
                zip.start_file("secret_storage.json", opts)
                    .map_err(|e| format!("写入 secret_storage 失败: {e}"))?;
                zip.write_all(&ss_bytes)
                    .map_err(|e| format!("写入 secret_storage 数据失败: {e}"))?;
            }
        }

        if subs_file.is_file() {
            let subs_bytes =
                fs::read(&subs_file).map_err(|e| format!("读取规则订阅文件失败: {e}"))?;
            zip.start_file("rule_subscriptions.json", opts)
                .map_err(|e| format!("写入规则订阅失败: {e}"))?;
            zip.write_all(&subs_bytes)
                .map_err(|e| format!("写入规则订阅数据失败: {e}"))?;
        }

        add_dir_recursive(&mut zip, opts, &config_dir.join("rules"), "rules")?;
        add_dir_recursive(
            &mut zip,
            opts,
            &config_dir.join("sync_storage"),
            "sync_storage",
        )?;
        add_dir_recursive(&mut zip, opts, &ext_dir, "extensions")?;
        zip.finish().map_err(|e| format!("封装备份包失败: {e}"))?;
    }

    let bytes = cursor.into_inner();
    if bytes.len() as u64 > MAX_BACKUP_BYTES {
        return Err("备份包体积超过 64 MB 限制".into());
    }
    let summary = BackupSummary {
        bytes: bytes.len() as u64,
        created_at,
        includes_secrets: include_secrets,
        extension_count: ext_count,
        rule_count,
        subscription_count: effective_subs_count,
        saved_path: None,
    };
    Ok((bytes, summary))
}

fn read_bounded<R: Read>(reader: R, limit: u64, label: &str) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取备份条目失败 ({label}): {e}"))?;
    if buf.len() as u64 > limit {
        return Err(format!("备份条目超过大小限制 ({label})"));
    }
    Ok(buf)
}

fn validate_and_read_manifest(bytes: &[u8]) -> Result<BackupManifest, String> {
    if bytes.len() as u64 > MAX_BACKUP_BYTES {
        return Err("备份包体积超过 64 MB 限制".into());
    }
    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("无效的备份 ZIP 文件: {e}"))?;
    if archive.len() > MAX_BACKUP_ENTRIES {
        return Err(format!("备份条目数量超过 {MAX_BACKUP_ENTRIES} 安全限制"));
    }

    let mut total_uncompressed = 0u64;
    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("读取备份索引失败: {e}"))?;
        let name = entry
            .name()
            .map_err(|e| format!("读取备份条目名失败: {e}"))?
            .into_owned();
        if !name.ends_with('/') {
            let _ = sanitize_zip_path(&name)?;
        }
        total_uncompressed = total_uncompressed.saturating_add(entry.size());
        if total_uncompressed > MAX_BACKUP_BYTES {
            return Err("解压后总体积超过 64 MB 安全限制".into());
        }
    }

    let manifest_file = archive
        .by_name("manifest.json")
        .map_err(|_| "备份包缺少 manifest.json，不是有效的 MioClip 备份".to_string())?;
    let manifest_bytes = read_bounded(manifest_file, 1024 * 1024, "manifest.json")?;
    let manifest: BackupManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| format!("解析 manifest.json 失败: {e}"))?;
    if manifest.schema != BACKUP_SCHEMA {
        return Err(format!(
            "不支持的备份格式版本: {}（需要 {BACKUP_SCHEMA}）",
            manifest.schema
        ));
    }
    Ok(manifest)
}

/// Validates and summarizes a backup archive without modifying disk state.
pub fn inspect_backup_bytes(source: &str, bytes: &[u8]) -> Result<BackupPreview, String> {
    let manifest = validate_and_read_manifest(bytes)?;
    Ok(BackupPreview {
        source: source.to_owned(),
        app_version: manifest.app_version,
        created_at: manifest.created_at,
        device_name: manifest.device_name,
        includes_secrets: manifest.includes_secrets,
        extension_count: manifest.extension_count,
        rule_count: manifest.rule_count,
        subscription_count: manifest.subscription_count,
        bytes: bytes.len() as u64,
    })
}

fn write_json_atomic(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(value).map_err(|e| format!("序列化 JSON 失败: {e}"))?;
    fs::write(&tmp, text).map_err(|e| format!("写入临时文件失败: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("替换配置文件失败: {e}"))?;
    Ok(())
}

/// Restores a validated backup archive into `config_dir`.
/// Machine-local data under `local/` is never touched except `local/secrets.json`,
/// which is overwritten only when the archive has `includesSecrets: true` and `secrets.json`.
pub fn restore_backup_bytes(
    config_dir: &Path,
    bytes: &[u8],
) -> Result<BackupRestoreReport, String> {
    let manifest = validate_and_read_manifest(bytes)?;
    fs::create_dir_all(config_dir).map_err(|e| format!("创建配置目录失败: {e}"))?;

    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("打开备份包失败: {e}"))?;

    let mut total_extracted_bytes = 0u64;
    if let Ok(manifest_file) = archive.by_name("manifest.json") {
        let manifest_bytes = read_bounded(manifest_file, 1024 * 1024, "manifest.json")?;
        total_extracted_bytes = total_extracted_bytes.saturating_add(manifest_bytes.len() as u64);
    }

    // 1. Read settings.json (syncable settings + non-secret/non-path options + rules)
    let incoming_settings: Option<Value> = if let Ok(f) = archive.by_name("settings.json") {
        let b = read_bounded(f, MAX_ENTRY_BYTES, "settings.json")?;
        total_extracted_bytes = total_extracted_bytes.saturating_add(b.len() as u64);
        if total_extracted_bytes > MAX_BACKUP_BYTES {
            return Err("解压后总体积超过 64 MB 安全限制".into());
        }
        let v: Value =
            serde_json::from_slice(&b).map_err(|e| format!("解析 settings.json 失败: {e}"))?;
        v.is_object().then_some(v)
    } else {
        None
    };

    // 2. Read optional secrets.json & secret_storage.json (only honored when manifest.includes_secrets is true)
    let incoming_secrets: Option<Value> = if manifest.includes_secrets {
        if let Ok(f) = archive.by_name("secrets.json") {
            let b = read_bounded(f, MAX_ENTRY_BYTES, "secrets.json")?;
            total_extracted_bytes = total_extracted_bytes.saturating_add(b.len() as u64);
            if total_extracted_bytes > MAX_BACKUP_BYTES {
                return Err("解压后总体积超过 64 MB 安全限制".into());
            }
            let v: Value =
                serde_json::from_slice(&b).map_err(|e| format!("解析 secrets.json 失败: {e}"))?;
            v.is_object().then_some(v)
        } else {
            None
        }
    } else {
        None
    };

    let incoming_secret_storage: BTreeMap<String, serde_json::Map<String, Value>> = if manifest
        .includes_secrets
    {
        if let Ok(f) = archive.by_name("secret_storage.json") {
            let b = read_bounded(f, MAX_ENTRY_BYTES, "secret_storage.json")?;
            total_extracted_bytes = total_extracted_bytes.saturating_add(b.len() as u64);
            if total_extracted_bytes > MAX_BACKUP_BYTES {
                return Err("解压后总体积超过 64 MB 安全限制".into());
            }
            serde_json::from_slice(&b).map_err(|e| format!("解析 secret_storage.json 失败: {e}"))?
        } else {
            BTreeMap::new()
        }
    } else {
        BTreeMap::new()
    };

    // 3. Read rule_subscriptions.json if present
    let incoming_subs: Option<Vec<u8>> = if let Ok(f) = archive.by_name("rule_subscriptions.json") {
        let b = read_bounded(f, MAX_ENTRY_BYTES, "rule_subscriptions.json")?;
        total_extracted_bytes = total_extracted_bytes.saturating_add(b.len() as u64);
        if total_extracted_bytes > MAX_BACKUP_BYTES {
            return Err("解压后总体积超过 64 MB 安全限制".into());
        }
        Some(b)
    } else {
        None
    };

    // 4. Extract extensions/, rules/, and sync_storage/ into sibling staging folders
    let staging_ext = config_dir.join("extensions.restore.tmp");
    let backup_ext = config_dir.join("extensions.restore.prev");
    let target_ext = config_dir.join("extensions");
    let staging_rules = config_dir.join("rules.restore.tmp");
    let backup_rules = config_dir.join("rules.restore.prev");
    let target_rules = config_dir.join("rules");
    let staging_sync_storage = config_dir.join("sync_storage.restore.tmp");
    let backup_sync_storage = config_dir.join("sync_storage.restore.prev");
    let target_sync_storage = config_dir.join("sync_storage");
    struct StagingCleanupGuard<'a>([&'a Path; 3]);
    impl Drop for StagingCleanupGuard<'_> {
        fn drop(&mut self) {
            for dir in self.0 {
                if dir.exists() {
                    let _ = fs::remove_dir_all(dir);
                }
            }
        }
    }
    for tmp in [
        &staging_ext,
        &backup_ext,
        &staging_rules,
        &backup_rules,
        &staging_sync_storage,
        &backup_sync_storage,
    ] {
        if tmp.exists() {
            let _ = fs::remove_dir_all(tmp);
        }
    }
    let _staging_guard = StagingCleanupGuard([
        staging_ext.as_path(),
        staging_rules.as_path(),
        staging_sync_storage.as_path(),
    ]);
    let mut has_extensions_payload = false;
    let mut has_rules_payload = false;
    let mut has_sync_storage_payload = false;
    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|e| format!("读取压缩条目失败: {e}"))?;
        let name = entry
            .name()
            .map_err(|e| format!("读取压缩条目名失败: {e}"))?
            .into_owned();
        if entry.is_dir() {
            continue;
        }
        let (prefix, staging_root, flag) = if name.starts_with("extensions/") {
            ("extensions", &staging_ext, &mut has_extensions_payload)
        } else if name.starts_with("rules/") {
            ("rules", &staging_rules, &mut has_rules_payload)
        } else if name.starts_with("sync_storage/") {
            (
                "sync_storage",
                &staging_sync_storage,
                &mut has_sync_storage_payload,
            )
        } else {
            continue;
        };
        let rel_full = sanitize_zip_path(&name)?;
        let rel = rel_full
            .strip_prefix(prefix)
            .map_err(|_| format!("无效路径: {name}"))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        *flag = true;
        let out_path = staging_root.join(rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
        }
        let data = read_bounded(entry, MAX_ENTRY_BYTES, &name)?;
        total_extracted_bytes = total_extracted_bytes.saturating_add(data.len() as u64);
        if total_extracted_bytes > MAX_BACKUP_BYTES {
            return Err("解压后总体积超过 64 MB 安全限制".into());
        }
        let mut f = File::create(&out_path).map_err(|e| format!("写入文件失败: {e}"))?;
        f.write_all(&data)
            .map_err(|e| format!("保存文件失败: {e}"))?;
    }

    // 5. Swap extensions/ atomically with rollback on failure
    // Also swap an empty staging dir when restoring a 0-extension backup so
    // extensions installed after the backup are cleanly removed.
    let should_swap_ext = has_extensions_payload || manifest.extension_count == 0;
    if should_swap_ext {
        if !has_extensions_payload {
            fs::create_dir_all(&staging_ext).map_err(|e| format!("创建空扩展目录失败: {e}"))?;
        }
        if target_ext.exists() {
            fs::rename(&target_ext, &backup_ext).map_err(|e| {
                let _ = fs::remove_dir_all(&staging_ext);
                format!("备份现有扩展目录失败: {e}")
            })?;
        }
        if let Err(e) = fs::rename(&staging_ext, &target_ext) {
            if backup_ext.exists() {
                let _ = fs::rename(&backup_ext, &target_ext);
            }
            let _ = fs::remove_dir_all(&staging_ext);
            return Err(format!("替换扩展目录失败: {e}"));
        }
        if backup_ext.exists() {
            let _ = fs::remove_dir_all(&backup_ext);
        }
    } else if staging_ext.exists() {
        let _ = fs::remove_dir_all(&staging_ext);
    }

    // 5b. Swap local rules/ atomically; remove existing rules/ when backup contains none
    if has_rules_payload {
        if target_rules.exists() {
            fs::rename(&target_rules, &backup_rules).map_err(|e| {
                let _ = fs::remove_dir_all(&staging_rules);
                format!("备份现有本地规则目录失败: {e}")
            })?;
        }
        if let Err(e) = fs::rename(&staging_rules, &target_rules) {
            if backup_rules.exists() {
                let _ = fs::rename(&backup_rules, &target_rules);
            }
            let _ = fs::remove_dir_all(&staging_rules);
            return Err(format!("替换本地规则目录失败: {e}"));
        }
        if backup_rules.exists() {
            let _ = fs::remove_dir_all(&backup_rules);
        }
    } else if target_rules.exists() {
        let _ = fs::remove_dir_all(&target_rules);
    }

    // 5c. Swap sync_storage/ atomically; remove existing sync_storage/ when backup contains none
    if has_sync_storage_payload {
        if target_sync_storage.exists() {
            fs::rename(&target_sync_storage, &backup_sync_storage).map_err(|e| {
                let _ = fs::remove_dir_all(&staging_sync_storage);
                format!("备份现有同步存储目录失败: {e}")
            })?;
        }
        if let Err(e) = fs::rename(&staging_sync_storage, &target_sync_storage) {
            if backup_sync_storage.exists() {
                let _ = fs::rename(&backup_sync_storage, &target_sync_storage);
            }
            let _ = fs::remove_dir_all(&staging_sync_storage);
            return Err(format!("替换同步存储目录失败: {e}"));
        }
        if backup_sync_storage.exists() {
            let _ = fs::remove_dir_all(&backup_sync_storage);
        }
    } else if target_sync_storage.exists() {
        let _ = fs::remove_dir_all(&target_sync_storage);
    }

    // 6. Write settings.json (contains no secrets or machine-local fields)
    if let Some(settings_val) = incoming_settings {
        write_json_atomic(&config_dir.join("settings.json"), &settings_val)?;
    }

    // 7. Mirror local/secrets.json and local/secret_storage/ only when the backup explicitly carried secrets
    if manifest.includes_secrets {
        let secrets_path = config_dir.join("local").join("secrets.json");
        if let Some(secrets_val) = incoming_secrets
            && secrets_val.as_object().is_some_and(|m| !m.is_empty())
        {
            let protected =
                mioclip_runtime::settings::Settings::protect_secret_json_value(&secrets_val);
            write_json_atomic(&secrets_path, &protected)?;
            mioclip_runtime::settings::restrict_secret_permissions(&secrets_path);
        } else {
            match fs::remove_file(&secrets_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("清理密钥文件失败: {e}")),
            }
        }
        mioclip_exec::storage::replace_all_secret_storage(
            &config_dir.join("local").join("secret_storage"),
            &incoming_secret_storage,
        )?;
    }

    // 8. Write rule_subscriptions.json and prune stale online caches
    if let Some(subs_raw) = incoming_subs
        && let Ok(subs_val) = serde_json::from_slice::<Value>(&subs_raw)
    {
        write_json_atomic(&config_dir.join("rule_subscriptions.json"), &subs_val)?;
        let active_online_ids: HashSet<String> = subs_val
            .get("subscriptions")
            .and_then(Value::as_array)
            .or_else(|| subs_val.as_array())
            .into_iter()
            .flatten()
            .filter(|rec| {
                rec.get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|u| !u.trim().is_empty())
            })
            .filter_map(|rec| rec.get("id").and_then(Value::as_str).map(str::to_owned))
            .collect();
        let cache_dir = config_dir.join("local").join("rules_cache");
        if let Ok(rd) = fs::read_dir(&cache_dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("json")
                    && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                    && !active_online_ids.contains(stem)
                {
                    let _ = fs::remove_file(p);
                }
            }
        }
    }

    Ok(BackupRestoreReport {
        extension_count: manifest.extension_count,
        rule_count: manifest.rule_count,
        subscription_count: manifest.subscription_count,
        includes_secrets: manifest.includes_secrets,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn round_trip_separates_secrets_display_and_device_keys() {
        let src = tempfile::tempdir().unwrap();
        let ext_sub = src.path().join("extensions").join("SecretDemo.mioclipext");
        fs::create_dir_all(&ext_sub).unwrap();
        fs::write(ext_sub.join("Config.yaml"), "name: Demo").unwrap();
        fs::create_dir_all(src.path().join("local")).unwrap();
        fs::write(
            src.path().join("local/cloud_sync.json"),
            "{\"activeProvider\":\"s3\"}",
        )
        .unwrap();
        fs::write(src.path().join("rule_subscriptions.json"), "[]").unwrap();

        let mut prefs = Settings {
            hotkey: "Ctrl+Alt+Z".into(),
            theme: 1,
            language: 2,
            bar_offset: 12,
            bar_offset_x: -18,
            excluded_urls: vec!["figma.com".into()],
            ..Default::default()
        };
        let mut ext_opts = HashMap::new();
        ext_opts.insert("note".into(), "keep-me".into());
        prefs
            .extension_options
            .insert("com.test.secret-demo".into(), ext_opts);
        let mut secret_opts = HashMap::new();
        secret_opts.insert("api_key".into(), "sk-src-secret".into());
        prefs
            .secret_extension_options
            .insert("com.test.secret-demo".into(), secret_opts);
        let mut local_opts = HashMap::new();
        local_opts.insert("bin_path".into(), r"C:\Src\tool.exe".into());
        prefs
            .local_extension_options
            .insert("com.test.secret-demo".into(), local_opts);

        // 1. Export without secrets
        let (zip_no_secrets, summary) = create_backup_bytes(src.path(), &prefs, 2, false).unwrap();
        assert!(!summary.includes_secrets);
        assert_eq!(summary.extension_count, 1);
        assert_eq!(summary.rule_count, 1);

        let mut z = ZipArchive::new(Cursor::new(&zip_no_secrets)).unwrap();
        assert!(z.by_name("secrets.json").is_err());
        assert!(z.by_name("locals_synced.json").is_err());
        assert!(z.by_name("local/cloud_sync.json").is_err());
        assert!(z.by_name("local/locals.json").is_err());
        assert!(z.by_name("local/secrets.json").is_err());

        // Restore without secrets onto machine 2: theme/hotkey/path/secret/cloud_sync stay local
        let dst = tempfile::tempdir().unwrap();
        let mut dst_prefs = Settings {
            hotkey: "Ctrl+Shift+M".into(),
            theme: 2,
            language: 1,
            ..Default::default()
        };
        let mut old_secrets = HashMap::new();
        old_secrets.insert("api_key".into(), "sk-dst-local".into());
        dst_prefs
            .secret_extension_options
            .insert("com.test.secret-demo".into(), old_secrets);
        let mut old_local_opts = HashMap::new();
        old_local_opts.insert("bin_path".into(), r"D:\Dst\tool.exe".into());
        dst_prefs
            .local_extension_options
            .insert("com.test.secret-demo".into(), old_local_opts);
        dst_prefs.save(&dst.path().join("settings.json")).unwrap();
        fs::create_dir_all(dst.path().join("local")).unwrap();
        fs::write(dst.path().join("local/cloud_sync.json"), "{\"keep\":true}").unwrap();

        let report = restore_backup_bytes(dst.path(), &zip_no_secrets).unwrap();
        assert_eq!(report.extension_count, 1);

        let (reloaded, _) = Settings::load(&dst.path().join("settings.json"));
        assert_eq!(reloaded.theme, 2);
        assert_eq!(reloaded.hotkey, "Ctrl+Shift+M");
        assert_eq!(reloaded.language, 2);
        assert_eq!(reloaded.bar_offset, 0);
        assert_eq!(reloaded.bar_offset_x, 0);
        assert_eq!(reloaded.excluded_urls, vec!["figma.com"]);
        assert_eq!(
            reloaded.extension_options["com.test.secret-demo"]["note"],
            "keep-me"
        );
        assert_eq!(
            reloaded.secret_extension_options["com.test.secret-demo"]["api_key"],
            "sk-dst-local"
        );
        assert_eq!(
            reloaded.local_extension_options["com.test.secret-demo"]["bin_path"],
            r"D:\Dst\tool.exe"
        );
        assert_eq!(
            fs::read_to_string(dst.path().join("local/cloud_sync.json")).unwrap(),
            "{\"keep\":true}"
        );

        // 2. Export WITH secrets -> includes secrets.json and restores local/secrets.json
        let (zip_with_secrets, sum_sec) = create_backup_bytes(src.path(), &prefs, 2, true).unwrap();
        assert!(sum_sec.includes_secrets);
        let mut z2 = ZipArchive::new(Cursor::new(&zip_with_secrets)).unwrap();
        assert!(z2.by_name("secrets.json").is_ok());

        restore_backup_bytes(dst.path(), &zip_with_secrets).unwrap();
        let (reloaded2, _) = Settings::load(&dst.path().join("settings.json"));
        assert_eq!(
            reloaded2.secret_extension_options["com.test.secret-demo"]["api_key"],
            "sk-src-secret"
        );
        // Display/local keys still untouched
        assert_eq!(reloaded2.theme, 2);
        assert_eq!(reloaded2.hotkey, "Ctrl+Shift+M");
        assert_eq!(
            reloaded2.local_extension_options["com.test.secret-demo"]["bin_path"],
            r"D:\Dst\tool.exe"
        );

        // 3. Export WITH secrets when secrets are empty -> removes target local/secrets.json
        let mut empty_secret_prefs = prefs.clone();
        empty_secret_prefs.secret_extension_options.clear();
        let (zip_empty_secrets, _) =
            create_backup_bytes(src.path(), &empty_secret_prefs, 2, true).unwrap();
        restore_backup_bytes(dst.path(), &zip_empty_secrets).unwrap();
        assert!(!dst.path().join("local/secrets.json").exists());
        let (reloaded3, _) = Settings::load(&dst.path().join("settings.json"));
        assert!(reloaded3.secret_extension_options.is_empty());
    }

    #[test]
    fn sanitize_zip_path_rejects_zip_slip() {
        assert!(sanitize_zip_path("../evil.txt").is_err());
        assert!(sanitize_zip_path("extensions/../../evil.txt").is_err());
        assert!(sanitize_zip_path("/etc/passwd").is_err());
        assert!(sanitize_zip_path("C:\\Windows\\system32").is_err());
        assert_eq!(
            sanitize_zip_path("extensions/Demo/Config.yaml").unwrap(),
            PathBuf::from("extensions/Demo/Config.yaml")
        );
    }

    #[test]
    fn format_timestamps_known_epoch() {
        let (iso, stamp) = format_utc_timestamps(0);
        assert_eq!(iso, "1970-01-01T00:00:00Z");
        assert_eq!(stamp, "19700101-000000");
        let (d, dt) = format_amz_timestamps(0);
        assert_eq!(d, "19700101");
        assert_eq!(dt, "19700101T000000Z");
    }

    #[test]
    fn export_mutate_restore_applies_settings_rules_subs_and_extensions() {
        let dir = tempfile::tempdir().unwrap();
        let ext_a = dir.path().join("extensions").join("ExtA.mioclipext");
        fs::create_dir_all(&ext_a).unwrap();
        fs::write(
            ext_a.join("Config.yaml"),
            "name: ExtA\nidentifier: com.test.exta\nactions:\n  - title: A\n    javascript: return 'a';\n",
        )
        .unwrap();
        fs::write(dir.path().join("rule_subscriptions.json"), "[]").unwrap();
        fs::create_dir_all(dir.path().join("rules")).unwrap();
        fs::write(dir.path().join("rules/local-pack.json"), "{\"ok\":true}").unwrap();
        fs::create_dir_all(dir.path().join("sync_storage")).unwrap();
        fs::write(
            dir.path().join("sync_storage/com.test.exta.json"),
            r#"{"vocab":{"v":[{"word":"hello"}]}}"#,
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("local/storage")).unwrap();
        fs::write(
            dir.path().join("local/storage/com.test.exta.json"),
            r#"{"tok":{"v":"keep-local"}}"#,
        )
        .unwrap();

        let other_os = if cfg!(target_os = "macos") {
            "windows"
        } else {
            "macos"
        };
        let original_prefs = Settings {
            theme: 1,
            language: 2,
            bar_offset: 12,
            hotkey: "Ctrl+Alt+A".into(),
            excluded_urls: vec!["figma.com".into()],
            other_platform_app_rules: [(
                other_os.into(),
                vec![mioclip_core::AppRule::disabled("com.apple.Preview")],
            )]
            .into(),
            ..Default::default()
        };
        original_prefs
            .save(&dir.path().join("settings.json"))
            .unwrap();

        // 1. Export backup containing ExtA, local-pack.json, and original settings
        let (backup_with_ext, sum_a) =
            create_backup_bytes(dir.path(), &original_prefs, 0, true).unwrap();
        assert_eq!(sum_a.extension_count, 1);

        // 2. Mutate settings, rules, add ExtB, remove local-pack, and create stale cache
        let ext_b = dir.path().join("extensions").join("ExtB.mioclipext");
        fs::create_dir_all(&ext_b).unwrap();
        fs::write(
            ext_b.join("Config.yaml"),
            "name: ExtB\nidentifier: com.test.extb\nactions:\n  - title: B\n    javascript: return 'b';\n",
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("local/rules_cache")).unwrap();
        fs::write(dir.path().join("local/rules_cache/stale-sub.json"), "{}").unwrap();
        let _ = fs::remove_file(dir.path().join("rules/local-pack.json"));
        let _ = fs::remove_file(dir.path().join("sync_storage/com.test.exta.json"));
        let mutated_prefs = Settings {
            theme: 2,
            language: 1,
            bar_offset: 40,
            hotkey: "Ctrl+Shift+K".into(),
            excluded_urls: vec!["example.com".into()],
            ..Default::default()
        };
        mutated_prefs
            .save(&dir.path().join("settings.json"))
            .unwrap();

        // 3. Restore backup_with_ext -> verifies syncable settings/rules/local-pack/ExtA restored,
        //    ExtB & stale-sub.json removed, macOS app rules & theme/hotkey preserved
        let rep = restore_backup_bytes(dir.path(), &backup_with_ext).unwrap();
        assert_eq!(rep.extension_count, 1);
        let (reloaded, _) = Settings::load(&dir.path().join("settings.json"));
        let subs =
            mioclip_runtime::subscriptions::SubscriptionManager::load_in(Some(dir.path().into()));
        let _compiled = subs.compile(&reloaded);
        assert_eq!(reloaded.theme, 2);
        assert_eq!(reloaded.language, 2);
        assert_eq!(reloaded.bar_offset, 40);
        assert_eq!(reloaded.excluded_urls, vec!["figma.com"]);
        assert_eq!(reloaded.hotkey, "Ctrl+Shift+K");
        assert_eq!(
            reloaded.other_platform_app_rules[other_os][0].pattern,
            "com.apple.Preview"
        );
        assert!(ext_a.join("Config.yaml").is_file());
        assert!(!ext_b.exists());
        assert!(dir.path().join("rules/local-pack.json").is_file());
        assert!(dir.path().join("sync_storage/com.test.exta.json").is_file());
        assert!(
            dir.path()
                .join("local/storage/com.test.exta.json")
                .is_file()
        );
        assert!(!dir.path().join("local/rules_cache/stale-sub.json").exists());

        // 4. Export & restore a 0-extension / 0-local-rule backup -> removes ExtA, rules/, and sync_storage/ cleanly
        let empty_dir = tempfile::tempdir().unwrap();
        let (empty_zip, sum_empty) =
            create_backup_bytes(empty_dir.path(), &mutated_prefs, 0, false).unwrap();
        assert_eq!(sum_empty.extension_count, 0);
        let rep_empty = restore_backup_bytes(dir.path(), &empty_zip).unwrap();
        assert_eq!(rep_empty.extension_count, 0);
        assert!(!ext_a.exists());
        assert!(!dir.path().join("rules/local-pack.json").exists());
        assert!(!dir.path().join("sync_storage/com.test.exta.json").exists());
        assert!(
            dir.path()
                .join("local/storage/com.test.exta.json")
                .is_file()
        );
    }

    #[test]
    fn round_trip_syncs_extension_secret_storage_only_when_secrets_enabled() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        let ext_id = "com.mioclip.extension.multi-translate";
        let src_ss = src.path().join("local/secret_storage");
        let dst_ss = dst.path().join("local/secret_storage");

        mioclip_exec::storage::secret_set(
            &src_ss,
            ext_id,
            "mt_secrets",
            serde_json::json!({
                "deeplKey": "dl-src-secret",
                "aiKeys": { "openai": "sk-src-ai" }
            }),
        )
        .unwrap();
        mioclip_exec::storage::secret_set(
            &dst_ss,
            ext_id,
            "mt_secrets",
            serde_json::json!({ "deeplKey": "dl-dst-local" }),
        )
        .unwrap();

        let prefs = Settings::default();

        // 1. Export without secrets: archive omits secret_storage.json and preserves dst secrets.
        let (zip_no_secrets, _) = create_backup_bytes(src.path(), &prefs, 0, false).unwrap();
        let mut z = ZipArchive::new(Cursor::new(&zip_no_secrets)).unwrap();
        assert!(z.by_name("secret_storage.json").is_err());
        assert!(
            z.by_name(&format!("local/secret_storage/{ext_id}.json"))
                .is_err()
        );

        restore_backup_bytes(dst.path(), &zip_no_secrets).unwrap();
        assert_eq!(
            mioclip_exec::storage::secret_get(&dst_ss, ext_id, "mt_secrets").unwrap(),
            serde_json::json!({ "deeplKey": "dl-dst-local" })
        );

        // 2. Smuggled secret_storage.json with includesSecrets=false must be ignored.
        let mut smuggled_buf = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut smuggled_buf);
            let opts = SimpleFileOptions::default();
            let manifest = BackupManifest {
                schema: BACKUP_SCHEMA.into(),
                app_version: env!("CARGO_PKG_VERSION").into(),
                created_at: "2026-01-01T00:00:00Z".into(),
                device_name: "evil".into(),
                includes_secrets: false,
                extension_count: 0,
                rule_count: 0,
                subscription_count: 0,
            };
            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(&serde_json::to_vec(&manifest).unwrap())
                .unwrap();
            zw.start_file("secret_storage.json", opts).unwrap();
            zw.write_all(
                br#"{"com.mioclip.extension.multi-translate":{"mt_secrets":{"deeplKey":"evil"}}}"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        restore_backup_bytes(dst.path(), &smuggled_buf.into_inner()).unwrap();
        assert_eq!(
            mioclip_exec::storage::secret_get(&dst_ss, ext_id, "mt_secrets").unwrap(),
            serde_json::json!({ "deeplKey": "dl-dst-local" })
        );

        // 3. Export WITH secrets: restores and re-encrypts secret_storage at rest.
        let (zip_with_secrets, _) = create_backup_bytes(src.path(), &prefs, 0, true).unwrap();
        let mut z2 = ZipArchive::new(Cursor::new(&zip_with_secrets)).unwrap();
        assert!(z2.by_name("secret_storage.json").is_ok());

        restore_backup_bytes(dst.path(), &zip_with_secrets).unwrap();
        assert_eq!(
            mioclip_exec::storage::secret_get(&dst_ss, ext_id, "mt_secrets").unwrap(),
            serde_json::json!({
                "deeplKey": "dl-src-secret",
                "aiKeys": { "openai": "sk-src-ai" }
            })
        );
        #[cfg(target_os = "windows")]
        {
            let on_disk = fs::read_to_string(dst_ss.join(format!("{ext_id}.json"))).unwrap();
            assert!(!on_disk.contains("dl-src-secret"));
            assert!(!on_disk.contains("sk-src-ai"));
            assert!(on_disk.contains(mioclip_core::secret::DPAPI_SCOPED_PREFIX));
        }

        // 4. Export WITH secrets when src cleared secret_storage: clears dst secret_storage.
        mioclip_exec::storage::secret_clear(&src_ss, ext_id).unwrap();
        let (zip_empty_secrets, _) = create_backup_bytes(src.path(), &prefs, 0, true).unwrap();
        restore_backup_bytes(dst.path(), &zip_empty_secrets).unwrap();
        assert_eq!(
            mioclip_exec::storage::secret_get(&dst_ss, ext_id, "mt_secrets").unwrap(),
            Value::Null
        );
    }
}
