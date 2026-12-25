//! Installation is staged outside the extension scan directory until explicit approval.
use super::MODEL;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use mioclip_ext::registry;
use mioclip_runtime::{
    settings,
    types::{entry_id, is_builtin, is_separator},
};
use semver::Version;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tempfile::TempDir;
use url::Url;

const LIMIT: usize = 8 * 1024 * 1024;
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
struct Pending {
    temp: TempDir,
    target: PathBuf,
    id: String,
    source: Option<String>,
    old: Option<Option<String>>,
}
fn ticket(temp: &TempDir) -> String {
    temp.path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}
fn parse(v: &str) -> Option<Version> {
    Version::parse(v.trim().trim_start_matches('v')).ok()
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VersionCompare {
    Upgrade,
    Same,
    Older,
}
fn check_version(old: Option<&str>, new: Option<&str>) -> VersionCompare {
    if let (Some(a), Some(b)) = (old.and_then(parse), new.and_then(parse)) {
        match b.cmp_precedence(&a) {
            std::cmp::Ordering::Less => VersionCompare::Older,
            std::cmp::Ordering::Equal => VersionCompare::Same,
            std::cmp::Ordering::Greater => VersionCompare::Upgrade,
        }
    } else {
        VersionCompare::Upgrade
    }
}
fn compare(old: Option<&str>, new: Option<&str>) -> Result<()> {
    match check_version(old, new) {
        VersionCompare::Older => anyhow::bail!("目标版本低于已安装版本 / Older version"),
        VersionCompare::Same => anyhow::bail!("已是当前版本 / Already installed"),
        VersionCompare::Upgrade => Ok(()),
    }
}
fn current_update_priority() -> String {
    MODEL
        .lock()
        .unwrap()
        .prefs
        .extra
        .get("update priority")
        .and_then(|v| v.as_str())
        .filter(|s| *s == "official")
        .unwrap_or("mirror")
        .to_owned()
}
fn download_with_mirrors(canonical_url: &str, update_priority: &str) -> Result<Vec<u8>> {
    let u = Url::parse(canonical_url)?;
    ensure!(
        crate::backend::store::is_allowed_store_url(&u),
        "请使用 HTTPS 扩展包直链 / HTTPS package URL required"
    );
    let agent = if u.scheme().eq_ignore_ascii_case("https") {
        mioclip_exec::http::https_agent(Duration::from_secs(30), true)
    } else {
        mioclip_exec::http::loopback_http_agent(Duration::from_secs(30), true)
    };
    let mut last_err = None;
    for candidate in crate::backend::store::package_candidate_urls(u.as_str(), update_priority) {
        match agent.get(&candidate).call() {
            Ok(mut response) => {
                return Ok(response
                    .body_mut()
                    .with_config()
                    .limit(LIMIT as u64)
                    .read_to_vec()?);
            }
            Err(err) => last_err = Some(err.to_string()),
        }
    }
    let detail = last_err.unwrap_or_default();
    if let Some(code) = detail
        .strip_prefix("http status: ")
        .and_then(|s| s.split_whitespace().next())
    {
        anyhow::bail!("下载失败 (HTTP {code})，请检查链接 / Download failed (HTTP {code})");
    }
    anyhow::bail!("下载失败，请检查链接 / Download failed")
}
fn download(source: &str) -> Result<Vec<u8>> {
    let priority = current_update_priority();
    download_with_mirrors(source, &priority)
}
fn stage(bytes: &[u8], dir: &Path) -> Result<(TempDir, registry::ExtensionEntry)> {
    stage_for_app_version(bytes, dir, mioclip_core::manifest::CURRENT_APP_VERSION)
}
fn stage_for_app_version(
    bytes: &[u8],
    dir: &Path,
    current_app_version: &str,
) -> Result<(TempDir, registry::ExtensionEntry)> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= LIMIT,
        "Invalid package size"
    );
    let temp = tempfile::Builder::new()
        .prefix("install-")
        .tempdir_in(dir)?;
    let input = temp.path().join("incoming.mioclipextz");
    fs::write(&input, bytes)?;
    registry::install_package(&input, temp.path())?;
    let entry = registry::load_entry(temp.path().join("incoming.mioclipext"));
    let ext = entry
        .extension
        .as_ref()
        .context("扩展配置无效 / Invalid extension config")?;
    if let Some(msg) = ext.unsupported_platform_message() {
        anyhow::bail!(msg);
    }
    if let Some(req) = ext.required_app_upgrade(current_app_version) {
        anyhow::bail!(
            "需要 MioClip v{req} 或更高版本，请先更新主程序 / Requires MioClip v{req} or later"
        );
    }
    let compiled = mioclip_ext::compile_extension_in(ext, Some(&entry.path))?;
    ensure!(
        !compiled.actions.is_empty(),
        "没有可用动作 / Empty extension"
    );
    Ok((temp, entry))
}
pub fn prepare(kind: &str, value: String) -> Result<String> {
    let source = match kind {
        "file" | "drop" | "bytes" | "snippet" => None,
        "url" => Some(value.trim().to_owned()),
        "update" => Some(
            MODEL
                .lock()
                .unwrap()
                .prefs
                .extension_sources
                .get(&value)
                .context("Missing source")?
                .clone(),
        ),
        _ => anyhow::bail!("Invalid request"),
    };
    let bytes = if let Some(url) = &source {
        download(url)?
    } else if kind == "drop" {
        use std::io::Read;
        let uri = Url::parse(&value)?;
        ensure!(
            uri.scheme() == "file" && uri.host().is_none(),
            "Choose a local file"
        );
        let path = uri
            .to_file_path()
            .map_err(|_| anyhow::anyhow!("Invalid file path"))?;
        let suffix = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        ensure!(
            matches!(suffix.as_str(), "mioclipextz" | "popclipextz" | "zip") && path.is_file(),
            "请选择扩展压缩包 / Choose an extension archive"
        );
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)?;
        bytes
    } else if kind == "snippet" {
        build_snippet_archive(&value)?
    } else {
        ensure!(value.len() <= LIMIT.div_ceil(3) * 4, "Package too large");
        STANDARD.decode(&value)?
    };
    let root = settings::extensions_dir().context("Missing extension directory")?;
    fs::create_dir_all(&root)?;
    let (temp, entry) = stage(&bytes, &root)?;
    let id = entry_id(&entry);
    ensure!(
        !id.trim().is_empty() && id == id.trim() && !is_separator(&entry),
        "Invalid ID"
    );
    ensure!(
        kind != "update" || id == value,
        "扩展身份不匹配 / Extension ID mismatch"
    );
    let model = MODEL.lock().unwrap();
    let existing = model.entries.iter().find(|e| entry_id(e) == id);
    ensure!(
        !existing.is_some_and(is_builtin),
        "不能覆盖内置动作 / Reserved ID"
    );
    let old = existing.map(|e| e.extension.as_ref().and_then(|x| x.version.clone()));
    let version = entry.extension.as_ref().and_then(|e| e.version.as_deref());
    compare(old.as_ref().and_then(|v| v.as_deref()), version)?;
    let target = existing.map(|e| e.path.clone()).unwrap_or_else(|| {
        let slug: String = id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .take(120)
            .collect();
        root.join(format!("pkg-{slug}.mioclipext"))
    });
    ensure!(
        target.parent() == Some(root.as_path()) && (existing.is_some() || !target.exists()),
        "Package path conflict"
    );
    let result = json!({
        "ticket": ticket(&temp),
        "id": id,
        "name": entry.name,
        "source": source,
        "version": version,
        "existing": existing.is_some(),
        "previous": old,
        "actions": entry.action_count
    })
    .to_string();
    drop(model);
    *PENDING.lock().unwrap() = Some(Pending {
        temp,
        target,
        id,
        source,
        old,
    });
    Ok(result)
}

pub fn finish(key: &str, confirm: bool) -> Result<()> {
    let mut pending = PENDING.lock().unwrap();
    ensure!(
        pending.as_ref().is_some_and(|p| ticket(&p.temp) == key),
        "安装请求已失效 / Expired request"
    );
    let Pending {
        temp,
        target,
        id,
        source,
        old,
    } = pending.take().unwrap();
    drop(pending);
    if !confirm {
        return Ok(());
    }
    let mut model = MODEL.lock().unwrap();
    let backup = temp.path().join("previous");
    if old.is_some() {
        let current = registry::load_entry(target.clone());
        ensure!(
            entry_id(&current) == id && current.extension.map(|x| x.version) == old,
            "Extension changed during confirmation"
        );
        fs::rename(&target, &backup)?;
    } else {
        ensure!(!target.exists(), "Target already exists");
    }
    let new = temp.path().join("incoming.mioclipext");
    let before = model.prefs.extension_sources.clone();
    let result = (|| -> Result<()> {
        fs::rename(&new, &target)?;
        if let Some(url) = source {
            model.prefs.extension_sources.insert(id.clone(), url);
        } else {
            model.prefs.extension_sources.remove(&id);
        }
        model
            .change("refresh", "", true)
            .map_err(anyhow::Error::msg)
    })();
    if let Err(error) = result {
        model.prefs.extension_sources = before;
        let rollback = (|| -> Result<()> {
            if !new.exists() {
                fs::rename(&target, &new)?;
            }
            if backup.exists() {
                fs::rename(&backup, &target)?;
            }
            Ok(())
        })();
        if rollback.is_err() {
            anyhow::bail!("Recovery files: {}", temp.keep().display());
        }
        return Err(error);
    }
    if old.is_some() {
        crate::backend::revoke_extension_cards(&mut model, &id);
    }
    Ok(())
}

/// Downloads, validates, and atomically installs or updates an official store extension directly.
pub fn install_from_store(
    canonical_url: String,
    expected_id: Option<String>,
) -> Result<crate::backend::types::StoreInstallResult> {
    let url = canonical_url.trim().to_owned();
    let priority = current_update_priority();
    let bytes = download_with_mirrors(&url, &priority)?;
    let root = settings::extensions_dir().context("Missing extension directory")?;
    fs::create_dir_all(&root)?;
    let (temp, entry) = stage(&bytes, &root)?;
    let id = entry_id(&entry);
    ensure!(
        !id.trim().is_empty() && id == id.trim() && !is_separator(&entry),
        "Invalid ID"
    );
    if let Some(expected) = expected_id.as_deref() {
        ensure!(id == expected, "扩展身份不匹配 / Extension ID mismatch");
    }

    let mut model = MODEL.lock().unwrap();
    let existing = model.entries.iter().find(|e| entry_id(e) == id);
    ensure!(
        !existing.is_some_and(is_builtin),
        "不能覆盖内置动作 / Reserved ID"
    );
    let updated = existing.is_some();
    let old = existing.map(|e| e.extension.as_ref().and_then(|x| x.version.clone()));
    let new_version = entry.extension.as_ref().and_then(|e| e.version.clone());
    compare(
        old.as_ref().and_then(|v| v.as_deref()),
        new_version.as_deref(),
    )?;
    let target = existing.map(|e| e.path.clone()).unwrap_or_else(|| {
        let slug: String = id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .take(120)
            .collect();
        root.join(format!("pkg-{slug}.mioclipext"))
    });
    ensure!(
        target.parent() == Some(root.as_path()) && (updated || !target.exists()),
        "Package path conflict"
    );

    let backup = temp.path().join("previous");
    if updated {
        fs::rename(&target, &backup)?;
    }
    let new_dir = temp.path().join("incoming.mioclipext");
    let before = model.prefs.extension_sources.clone();
    let result = (|| -> Result<()> {
        fs::rename(&new_dir, &target)?;
        model.prefs.extension_sources.insert(id.clone(), url);
        model
            .change("refresh", "", true)
            .map_err(anyhow::Error::msg)
    })();
    if let Err(error) = result {
        model.prefs.extension_sources = before;
        let rollback = (|| -> Result<()> {
            if !new_dir.exists() {
                fs::rename(&target, &new_dir)?;
            }
            if backup.exists() {
                fs::rename(&backup, &target)?;
            }
            Ok(())
        })();
        if rollback.is_err() {
            anyhow::bail!("Recovery files: {}", temp.keep().display());
        }
        return Err(error);
    }
    if updated {
        crate::backend::revoke_extension_cards(&mut model, &id);
    }

    Ok(crate::backend::types::StoreInstallResult {
        id,
        name: entry.name,
        version: new_version,
        updated,
    })
}

struct PendingBatchItem {
    temp: TempDir,
    target: PathBuf,
    id: String,
    name: String,
    source: String,
    old: Option<String>,
    version: Option<String>,
}

struct PendingBatch {
    ticket: String,
    items: Vec<PendingBatchItem>,
}

static PENDING_BATCH: Mutex<Option<PendingBatch>> = Mutex::new(None);

enum BatchCheckOutcome {
    UpToDate,
    Update(PendingBatchItem),
    Failed {
        id: String,
        name: String,
        error: String,
    },
}

pub fn prepare_update_all() -> Result<String> {
    let targets: Vec<(String, String, PathBuf, Option<String>, String)> = {
        let model = MODEL.lock().unwrap();
        model
            .entries
            .iter()
            .filter_map(|e| {
                if is_builtin(e) || is_separator(e) {
                    return None;
                }
                let id = entry_id(e);
                let source = model.prefs.extension_sources.get(&id)?.clone();
                let old = e.extension.as_ref().and_then(|x| x.version.clone());
                Some((id, e.name.clone(), e.path.clone(), old, source))
            })
            .collect()
    };

    let checked = targets.len();
    if checked == 0 {
        *PENDING_BATCH.lock().unwrap() = None;
        return Ok(json!({
            "ticket": "",
            "checked": 0,
            "upToDate": 0,
            "updates": [],
            "failed": []
        })
        .to_string());
    }

    let root = settings::extensions_dir().context("Missing extension directory")?;
    fs::create_dir_all(&root)?;

    let outcomes: Vec<BatchCheckOutcome> = std::thread::scope(|scope| {
        let handles: Vec<_> = targets
            .into_iter()
            .map(|(id, name, target, old, source)| {
                let root = &root;
                scope.spawn(move || {
                    let res: Result<Option<PendingBatchItem>> = (|| {
                        ensure!(
                            target.parent() == Some(root.as_path()),
                            "无效的扩展路径 / Invalid extension path"
                        );
                        let bytes = download(&source)?;
                        let (temp, entry) = stage(&bytes, root)?;
                        let staged_id = entry_id(&entry);
                        ensure!(staged_id == id, "扩展身份不匹配 / Extension ID mismatch");
                        let version = entry.extension.as_ref().and_then(|x| x.version.clone());
                        match check_version(old.as_deref(), version.as_deref()) {
                            VersionCompare::Same | VersionCompare::Older => Ok(None),
                            VersionCompare::Upgrade => Ok(Some(PendingBatchItem {
                                temp,
                                target,
                                id: id.clone(),
                                name: entry.name.clone(),
                                source,
                                old,
                                version,
                            })),
                        }
                    })();
                    match res {
                        Ok(Some(item)) => BatchCheckOutcome::Update(item),
                        Ok(None) => BatchCheckOutcome::UpToDate,
                        Err(e) => BatchCheckOutcome::Failed {
                            id,
                            name,
                            error: format!("{e:#}"),
                        },
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| match h.join() {
                Ok(outcome) => outcome,
                Err(_) => BatchCheckOutcome::Failed {
                    id: String::new(),
                    name: String::new(),
                    error: "检查更新线程异常 / Update worker panicked".into(),
                },
            })
            .collect()
    });

    let mut up_to_date: usize = 0;
    let mut items = Vec::new();
    let mut failed = Vec::new();
    for outcome in outcomes {
        match outcome {
            BatchCheckOutcome::UpToDate => up_to_date += 1,
            BatchCheckOutcome::Update(item) => items.push(item),
            BatchCheckOutcome::Failed { id, name, error } => {
                failed.push(json!({ "id": id, "name": name, "error": error }));
            }
        }
    }

    let updates_json: Vec<_> = items
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "name": item.name,
                "previous": item.old,
                "version": item.version,
                "source": item.source,
            })
        })
        .collect();

    let ticket = if items.is_empty() {
        *PENDING_BATCH.lock().unwrap() = None;
        String::new()
    } else {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let t = format!("batch-{stamp}");
        *PENDING_BATCH.lock().unwrap() = Some(PendingBatch {
            ticket: t.clone(),
            items,
        });
        t
    };

    Ok(json!({
        "ticket": ticket,
        "checked": checked,
        "upToDate": up_to_date,
        "updates": updates_json,
        "failed": failed
    })
    .to_string())
}

pub fn finish_update_all(ticket: &str, confirm: bool, selected_ids: &[String]) -> Result<String> {
    let mut pending = PENDING_BATCH.lock().unwrap();
    ensure!(
        pending.as_ref().is_some_and(|p| p.ticket == ticket),
        "更新请求已失效 / Expired request"
    );
    let PendingBatch { items, .. } = pending.take().unwrap();
    drop(pending);
    if !confirm || selected_ids.is_empty() {
        return Ok(json!({ "updated": 0, "failed": [] }).to_string());
    }

    let mut model = MODEL.lock().unwrap();
    let mut updated: usize = 0;
    let mut failed = Vec::new();

    for item in items {
        if !selected_ids.iter().any(|s| s == &item.id) {
            continue;
        }
        let PendingBatchItem {
            temp,
            target,
            id,
            name,
            source,
            old,
            ..
        } = item;
        let backup = temp.path().join("previous");
        let new_dir = temp.path().join("incoming.mioclipext");

        let step = (|| -> Result<()> {
            if target.exists() {
                let current = registry::load_entry(target.clone());
                ensure!(
                    entry_id(&current) == id
                        && current.extension.as_ref().and_then(|x| x.version.clone()) == old,
                    "Extension changed during confirmation"
                );
                fs::rename(&target, &backup)?;
            }
            if let Err(err) = fs::rename(&new_dir, &target) {
                if backup.exists() && !target.exists() {
                    let _ = fs::rename(&backup, &target);
                }
                return Err(err.into());
            }
            model.prefs.extension_sources.insert(id.clone(), source);
            Ok(())
        })();

        match step {
            Ok(()) => {
                crate::backend::revoke_extension_cards(&mut model, &id);
                updated += 1;
            }
            Err(e) => failed.push(json!({
                "id": id,
                "name": name,
                "error": format!("{e:#}")
            })),
        }
    }

    if updated > 0 {
        model
            .change("refresh", "", true)
            .map_err(anyhow::Error::msg)?;
    }

    Ok(json!({ "updated": updated, "failed": failed }).to_string())
}

fn remove_extension_path(root: &Path, target: &Path) -> Result<()> {
    ensure!(
        target.parent() == Some(root),
        "无效的扩展路径 / Invalid extension path"
    );
    if target.exists() {
        let canon_root = fs::canonicalize(root)?;
        let canon_target = fs::canonicalize(target)?;
        ensure!(
            canon_target != canon_root && canon_target.parent() == Some(canon_root.as_path()),
            "拒绝删除扩展目录以外的路径 / Refusing to remove path outside extensions directory"
        );
        if canon_target.is_dir() {
            fs::remove_dir_all(&canon_target)?;
        } else {
            fs::remove_file(&canon_target)?;
        }
    }
    Ok(())
}

pub fn uninstall(id: &str) -> Result<()> {
    ensure!(!id.trim().is_empty(), "Invalid ID");
    let mut model = MODEL.lock().unwrap();
    let entry = model
        .entries
        .iter()
        .find(|e| entry_id(e) == id)
        .context("找不到扩展 / Extension not found")?
        .clone();
    ensure!(
        !is_builtin(&entry),
        "不能删除内置扩展 / Cannot remove built-in extension"
    );
    ensure!(!is_separator(&entry), "无效的扩展 / Invalid extension");
    let root = settings::extensions_dir().context("Missing extension directory")?;
    remove_extension_path(&root, &entry.path)?;

    let before = model.prefs.clone();
    model.prefs.remove_extension(id);
    if let Err(err) = model
        .change("refresh", "", true)
        .map_err(anyhow::Error::msg)
    {
        model.prefs = before;
        return Err(err);
    }
    super::revoke_extension_cards(&mut model, id);
    mioclip_exec::storage::purge_extension_storage(
        settings::extension_data_dir().as_deref(),
        settings::extension_cache_dir().as_deref(),
        settings::storage_dir().as_deref(),
        settings::secret_storage_dir().as_deref(),
        settings::sync_storage_dir().as_deref(),
        id,
    );
    Ok(())
}

fn build_snippet_archive(raw: &str) -> Result<Vec<u8>> {
    let parsed = mioclip_ext::snippet::parse_snippet(raw)
        .context("无法识别扩展代码片段 / Unrecognised extension snippet")?;
    let folder_slug: String = parsed
        .name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect();
    let dir_name = if folder_slug.is_empty() {
        "Snippet.mioclipext".to_owned()
    } else {
        format!("{folder_slug}.mioclipext")
    };
    let mut buf = std::io::Cursor::new(Vec::<u8>::new());
    {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file(format!("{dir_name}/Config.yaml"), opts)?;
        zip.write_all(parsed.config_yaml.as_bytes())?;
        if let Some(js) = parsed.module_js {
            zip.start_file(format!("{dir_name}/module.js"), opts)?;
            zip.write_all(js.as_bytes())?;
        }
        zip.finish()?;
    }
    Ok(buf.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_is_optional_and_comparisons_are_numeric() {
        assert!(compare(None, None).is_ok());
        assert!(compare(Some("1.0.0"), None).is_ok());
        assert!(compare(Some("1.9.0"), Some("v1.10.0")).is_ok());
        assert!(compare(Some("1.0.0"), Some("1.0.0")).is_err());
        assert!(compare(Some("2.0.0"), Some("1.0.0")).is_err());
    }
    #[test]
    fn invalid_package_and_insecure_links_fail_before_install() {
        let dir = tempfile::tempdir().unwrap();
        assert!(stage(b"broken", dir.path()).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        assert!(download("http://example.org/file.zip").is_err());
        assert!(download("file:///C:/example.zip").is_err());
    }
    #[test]
    fn remove_extension_path_deletes_child_and_rejects_escape() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("extensions");
        let outside = base.path().join("outside");
        let child = root.join("demo.mioclipext");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(child.join("Config.yaml"), "name: Demo").unwrap();
        fs::write(outside.join("keep.txt"), "safe").unwrap();

        assert!(remove_extension_path(&root, &root).is_err());
        assert!(remove_extension_path(&root, &outside).is_err());
        assert!(outside.exists());

        remove_extension_path(&root, &child).unwrap();
        assert!(!child.exists());
        assert!(outside.exists());
    }

    #[test]
    fn snippet_archives_stage_compile_and_populate_js_module_and_primary_submenu() {
        let dir = tempfile::tempdir().unwrap();

        let js_snippet = r#"// #popclip
// name: Quick Calc
// entitlements: [dynamic]
exports.actions = (input) => {
  const expr = input.text.trim();
  if (!/^\d+\s*\*\s*\d+$/.test(expr)) return [];
  const val = String(eval(expr));
  return [{
    title: `= ${val}`,
    icon: `text:= ${val}`,
    code: () => popclip.showText(val, { style: "large" })
  }];
};
"#;
        let js_bytes = build_snippet_archive(js_snippet).unwrap();
        let (_tmp1, entry1) = stage(&js_bytes, dir.path()).unwrap();
        assert_eq!(entry1.name, "Quick Calc");
        assert!(entry1.path.join("module.js").is_file());
        let compiled1 = mioclip_ext::compile_extension_in(
            entry1.extension.as_ref().unwrap(),
            Some(&entry1.path),
        )
        .unwrap();
        let mioclip_ext::runtime::CompiledKind::Module { source } = &compiled1.actions[0].kind
        else {
            panic!("expected CompiledKind::Module");
        };
        let opts = std::collections::HashMap::new();
        let inv = mioclip_exec::Invocation {
            full_text: "12 * 34",
            matched: "12 * 34",
            html: None,
            markdown: None,
            options: &opts,
            boolean_options: None,
            number_options: None,
            item: None,
            modifiers: mioclip_ext::keycombo::Modifiers::default(),
            can_paste: true,
            can_cut: true,
            app_name: "Test",
            process: "test.exe",
            copy_shortcut: Default::default(),
            paste_shortcut: Default::default(),
            paste_settle_ms: None,
        };
        let populated =
            mioclip_exec::module_rt::populate_module(source, Some(&entry1.path), &inv, 300)
                .unwrap();
        assert_eq!(populated.len(), 1);
        assert_eq!(populated[0].title, "= 408");

        let yaml_snippet = r#"# popclip
name: Quick Search
icon: magnifyingglass
url: https://www.google.com/search?q=***
submenu:
  - title: Bing
    url: https://www.bing.com/search?q=***
  - title: GitHub
    url: https://github.com/search?q=***
"#;
        let yaml_bytes = build_snippet_archive(yaml_snippet).unwrap();
        let (_tmp2, entry2) = stage(&yaml_bytes, dir.path()).unwrap();
        assert_eq!(entry2.name, "Quick Search");
        let compiled2 = mioclip_ext::compile_extension_in(
            entry2.extension.as_ref().unwrap(),
            Some(&entry2.path),
        )
        .unwrap();
        assert!(matches!(
            compiled2.actions[0].kind,
            mioclip_ext::runtime::CompiledKind::Url { .. }
        ));
        assert_eq!(compiled2.actions[0].submenu.len(), 2);
    }

    #[test]
    fn stage_enforces_mioclip_version_and_ignores_popclip_version() {
        let dir = tempfile::tempdir().unwrap();

        let gated_yaml = r#"# mioclip
name: Needs 0.2.0
mioclip version: "0.2.0"
url: https://example.com/search?q=***
"#;
        let gated_bytes = build_snippet_archive(gated_yaml).unwrap();
        let err = stage_for_app_version(&gated_bytes, dir.path(), "0.1.6")
            .unwrap_err()
            .to_string();
        assert!(err.contains("0.2.0"), "unexpected error: {err}");
        assert!(stage_for_app_version(&gated_bytes, dir.path(), "0.2.0").is_ok());

        let popclip_yaml = r#"# popclip
name: Imported PopClip
popclip version: 6159
url: https://example.com/search?q=***
"#;
        let popclip_bytes = build_snippet_archive(popclip_yaml).unwrap();
        assert!(stage_for_app_version(&popclip_bytes, dir.path(), "0.1.6").is_ok());
    }
}
