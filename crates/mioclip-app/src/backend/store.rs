//! In-app extension store index fetching, mirror fallback, caching, and status classification.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::backend::types::{StoreCatalog, StoreExtensionItem};

pub const OFFICIAL_STORE_INDEX_URL: &str =
    "https://mioclip.github.io/downloads/extensions/index.json";
pub const RAW_STORE_INDEX_URL: &str = "https://raw.githubusercontent.com/mioclip/mioclip.github.io/main/public/downloads/extensions/index.json";
pub const OFFICIAL_DOWNLOAD_PREFIX: &str = "https://mioclip.github.io/downloads/extensions/";
pub const RAW_DOWNLOAD_PREFIX: &str =
    "https://raw.githubusercontent.com/mioclip/mioclip.github.io/main/public/downloads/extensions/";
pub const CACHE_TTL_SECS: u64 = 6 * 3600;
const MAX_INDEX_BYTES: u64 = 2 * 1024 * 1024;
const CACHE_FILE_NAME: &str = "store_index_cache.json";

const MIRROR_PREFIXES: &[&str] = &["https://gh-proxy.com/", "https://gh-proxy.org/"];

static MEMORY_CACHE: Mutex<Option<StoreCatalog>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreItemStatus {
    NotInstalled,
    Installed,
    UpdateAvailable {
        current: Option<String>,
        latest: String,
    },
    Incompatible {
        required: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawStoreIndex {
    #[serde(default)]
    extensions: Vec<StoreExtensionItem>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskStoreCache {
    fetched_at_unix: u64,
    extensions: Vec<StoreExtensionItem>,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn parse_version(raw: &str) -> Option<Version> {
    Version::parse(raw.trim().trim_start_matches('v')).ok()
}

fn is_safe_archive_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.contains('?')
        && !name.contains('#')
}

/// Returns candidate URLs for the store index respecting `update_priority`.
pub fn index_candidate_urls(update_priority: &str) -> Vec<String> {
    let mut mirrors: Vec<String> = MIRROR_PREFIXES
        .iter()
        .map(|p| format!("{p}{RAW_STORE_INDEX_URL}"))
        .collect();
    if update_priority == "official" {
        let mut out = Vec::with_capacity(2 + mirrors.len());
        out.push(OFFICIAL_STORE_INDEX_URL.to_owned());
        out.push(RAW_STORE_INDEX_URL.to_owned());
        out.append(&mut mirrors);
        out
    } else {
        let mut out = mirrors;
        out.push(OFFICIAL_STORE_INDEX_URL.to_owned());
        out.push(RAW_STORE_INDEX_URL.to_owned());
        out
    }
}

/// Returns candidate download URLs for an extension package respecting `update_priority`.
pub fn package_candidate_urls(canonical_url: &str, update_priority: &str) -> Vec<String> {
    if let Some(file) = canonical_url.strip_prefix(OFFICIAL_DOWNLOAD_PREFIX)
        && is_safe_archive_name(file)
    {
        let raw_url = format!("{RAW_DOWNLOAD_PREFIX}{file}");
        let mut mirrors: Vec<String> = MIRROR_PREFIXES
            .iter()
            .map(|p| format!("{p}{raw_url}"))
            .collect();
        if update_priority == "official" {
            let mut out = Vec::with_capacity(2 + mirrors.len());
            out.push(canonical_url.to_owned());
            out.push(raw_url);
            out.append(&mut mirrors);
            return out;
        }
        mirrors.push(canonical_url.to_owned());
        mirrors.push(raw_url);
        return mirrors;
    }
    vec![canonical_url.to_owned()]
}

fn cache_path() -> Option<PathBuf> {
    mioclip_runtime::settings::local_dir().map(|d| d.join(CACHE_FILE_NAME))
}

fn sanitize_items(items: Vec<StoreExtensionItem>) -> Vec<StoreExtensionItem> {
    items
        .into_iter()
        .filter(|item| {
            !item.id.trim().is_empty() && item.download_url.trim().starts_with("https://")
        })
        .collect()
}

fn parse_index_bytes(bytes: &[u8], fetched_at_unix: u64) -> Result<StoreCatalog, String> {
    let raw: RawStoreIndex =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid store index JSON: {e}"))?;
    let extensions = sanitize_items(raw.extensions);
    if extensions.is_empty() {
        return Err("Store index contains no valid extensions".to_owned());
    }
    Ok(StoreCatalog {
        extensions,
        from_cache: false,
        stale: false,
        fetched_at_unix,
    })
}

pub fn load_cache_from(path: &Path) -> Option<StoreCatalog> {
    let bytes = fs::read(path).ok()?;
    let disk: DiskStoreCache = serde_json::from_slice(&bytes).ok()?;
    let extensions = sanitize_items(disk.extensions);
    if extensions.is_empty() {
        return None;
    }
    Some(StoreCatalog {
        extensions,
        from_cache: true,
        stale: false,
        fetched_at_unix: disk.fetched_at_unix,
    })
}

pub fn save_cache_to(path: &Path, catalog: &StoreCatalog) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let payload = DiskStoreCache {
        fetched_at_unix: catalog.fetched_at_unix,
        extensions: catalog.extensions.clone(),
    };
    let Ok(bytes) = serde_json::to_vec(&payload) else {
        return;
    };
    let tmp = parent.join(format!("{CACHE_FILE_NAME}.tmp"));
    if fs::write(&tmp, bytes).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

fn is_fresh(catalog: &StoreCatalog, now: u64) -> bool {
    !catalog.extensions.is_empty() && now.saturating_sub(catalog.fetched_at_unix) < CACHE_TTL_SECS
}

/// Returns true once a cached catalog has reached or exceeded the 6-hour refresh TTL.
pub fn is_catalog_expired(fetched_at_unix: u64) -> bool {
    fetched_at_unix == 0 || now_unix_secs().saturating_sub(fetched_at_unix) >= CACHE_TTL_SECS
}

fn fetch_catalog_with_cache(
    force: bool,
    update_priority: &str,
    disk_path: Option<&Path>,
    now: u64,
) -> Result<StoreCatalog, String> {
    if !force {
        if let Some(mem) = MEMORY_CACHE.lock().unwrap().clone()
            && !mem.extensions.is_empty()
        {
            let mut hit = mem;
            hit.from_cache = true;
            hit.stale = !is_fresh(&hit, now);
            return Ok(hit);
        }
        if let Some(p) = disk_path
            && let Some(mut disk) = load_cache_from(p)
        {
            disk.from_cache = true;
            disk.stale = !is_fresh(&disk, now);
            *MEMORY_CACHE.lock().unwrap() = Some(disk.clone());
            return Ok(disk);
        }
    }

    let agent = mioclip_exec::http::agent(Duration::from_secs(15), false);
    for candidate in index_candidate_urls(update_priority) {
        let Ok(mut resp) = agent.get(&candidate).call() else {
            continue;
        };
        let Ok(bytes) = resp
            .body_mut()
            .with_config()
            .limit(MAX_INDEX_BYTES)
            .read_to_vec()
        else {
            continue;
        };
        if let Ok(catalog) = parse_index_bytes(&bytes, now) {
            *MEMORY_CACHE.lock().unwrap() = Some(catalog.clone());
            if let Some(p) = disk_path {
                save_cache_to(p, &catalog);
            }
            return Ok(catalog);
        }
    }

    if !force
        && let Some(p) = disk_path
        && let Some(mut stale) = load_cache_from(p)
    {
        stale.from_cache = true;
        stale.stale = true;
        *MEMORY_CACHE.lock().unwrap() = Some(stale.clone());
        return Ok(stale);
    }

    Err("获取扩展商店索引失败 / Failed to load extension store".to_owned())
}

/// Fetches the official extension store catalog with memory/disk caching and mirror fallback.
pub fn fetch_catalog(force: bool, update_priority: &str) -> Result<StoreCatalog, String> {
    if let Ok(local_file) = std::env::var("MIOCLIP_STORE_INDEX_FILE") {
        let trimmed = local_file.trim();
        if !trimmed.is_empty() {
            let bytes = fs::read(trimmed).map_err(|_| {
                "读取本地扩展商店索引失败 / Failed to read local store index file".to_owned()
            })?;
            return parse_index_bytes(&bytes, now_unix_secs());
        }
    }

    let now = now_unix_secs();
    let disk_path = cache_path();
    fetch_catalog_with_cache(force, update_priority, disk_path.as_deref(), now)
}

/// Classifies a store item against the local installed version and running MioClip version.
pub fn classify_store_item(
    item: &StoreExtensionItem,
    installed_version: Option<Option<&str>>,
    current_app_version: &str,
) -> StoreItemStatus {
    if let (Some(req_raw), Some(cur_app)) = (
        item.min_app_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        parse_version(current_app_version),
    ) && let Some(req_ver) = parse_version(req_raw)
        && req_ver.cmp_precedence(&cur_app) == std::cmp::Ordering::Greater
    {
        return StoreItemStatus::Incompatible {
            required: req_raw.trim_start_matches('v').to_owned(),
        };
    }

    let Some(installed_opt) = installed_version else {
        return StoreItemStatus::NotInstalled;
    };

    if let Some(latest_raw) = item
        .version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let should_update = match (
            installed_opt.and_then(parse_version),
            parse_version(latest_raw),
        ) {
            (None, Some(_)) => true,
            (Some(cur), Some(latest)) => latest.cmp_precedence(&cur) == std::cmp::Ordering::Greater,
            _ => false,
        };
        if should_update {
            return StoreItemStatus::UpdateAvailable {
                current: installed_opt.map(str::to_owned),
                latest: latest_raw.trim_start_matches('v').to_owned(),
            };
        }
    }

    StoreItemStatus::Installed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_item(version: Option<&str>, min_app: Option<&str>) -> StoreExtensionItem {
        StoreExtensionItem {
            id: "com.mioclip.extension.demo".into(),
            folder_name: "Demo".into(),
            name: "Demo".into(),
            name_zh: "示例".into(),
            name_en: "Demo".into(),
            description: "Demo desc".into(),
            description_zh: "示例描述".into(),
            category: "developer".into(),
            icon: "sparkles".into(),
            version: version.map(str::to_owned),
            min_app_version: min_app.map(str::to_owned),
            author: None,
            author_url: None,
            featured: false,
            featured_order: None,
            r#type: "js".into(),
            has_options: false,
            download_url: format!("{OFFICIAL_DOWNLOAD_PREFIX}Demo.mioclipextz"),
        }
    }

    #[test]
    fn candidate_urls_respect_priority_and_guard_traversal() {
        let mirror_idx = index_candidate_urls("mirror");
        assert!(mirror_idx[0].starts_with("https://gh-proxy.com/"));
        assert!(mirror_idx[1].starts_with("https://gh-proxy.org/"));
        assert_eq!(mirror_idx[2], OFFICIAL_STORE_INDEX_URL);
        assert_eq!(mirror_idx[3], RAW_STORE_INDEX_URL);

        let official_idx = index_candidate_urls("official");
        assert_eq!(official_idx[0], OFFICIAL_STORE_INDEX_URL);
        assert_eq!(official_idx[1], RAW_STORE_INDEX_URL);
        assert!(official_idx[2].starts_with("https://gh-proxy.com/"));

        let pkg_url = format!("{OFFICIAL_DOWNLOAD_PREFIX}AIRewrite.mioclipextz");
        let mirror_pkg = package_candidate_urls(&pkg_url, "mirror");
        assert!(mirror_pkg[0].starts_with("https://gh-proxy.com/"));
        assert_eq!(mirror_pkg[2], pkg_url);
        assert_eq!(
            mirror_pkg[3],
            format!("{RAW_DOWNLOAD_PREFIX}AIRewrite.mioclipextz")
        );

        let official_pkg = package_candidate_urls(&pkg_url, "official");
        assert_eq!(official_pkg[0], pkg_url);

        let traversal = format!("{OFFICIAL_DOWNLOAD_PREFIX}../evil.mioclipextz");
        assert_eq!(
            package_candidate_urls(&traversal, "mirror"),
            vec![traversal]
        );
    }

    #[test]
    fn cache_round_trip_and_ttl() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CACHE_FILE_NAME);
        let now = 1_700_000_000;
        let catalog = StoreCatalog {
            extensions: vec![sample_item(Some("1.0.0"), None)],
            from_cache: false,
            stale: false,
            fetched_at_unix: now,
        };
        save_cache_to(&path, &catalog);
        let loaded = load_cache_from(&path).expect("cache should load");
        assert!(loaded.from_cache);
        assert_eq!(loaded.extensions.len(), 1);
        assert!(is_fresh(&loaded, now + CACHE_TTL_SECS - 1));
        assert!(!is_fresh(&loaded, now + CACHE_TTL_SECS));

        *MEMORY_CACHE.lock().unwrap() = None;
        let fresh = fetch_catalog_with_cache(false, "mirror", Some(&path), now + 60)
            .expect("fresh cache hit");
        assert!(fresh.from_cache);
        assert!(!fresh.stale);

        *MEMORY_CACHE.lock().unwrap() = None;
        let stale = fetch_catalog_with_cache(false, "mirror", Some(&path), now + CACHE_TTL_SECS)
            .expect("expired cache returns stale immediately");
        assert!(stale.from_cache);
        assert!(stale.stale);
    }

    #[test]
    fn classify_covers_all_states() {
        let basic = sample_item(Some("1.2.0"), Some("0.4.0"));
        assert_eq!(
            classify_store_item(&basic, None, "0.4.0"),
            StoreItemStatus::NotInstalled
        );
        assert_eq!(
            classify_store_item(&basic, Some(Some("1.2.0")), "0.4.0"),
            StoreItemStatus::Installed
        );
        assert_eq!(
            classify_store_item(&basic, Some(Some("1.1.0")), "0.4.0"),
            StoreItemStatus::UpdateAvailable {
                current: Some("1.1.0".into()),
                latest: "1.2.0".into(),
            }
        );
        assert_eq!(
            classify_store_item(&basic, Some(None), "0.4.0"),
            StoreItemStatus::UpdateAvailable {
                current: None,
                latest: "1.2.0".into(),
            }
        );
        assert_eq!(
            classify_store_item(&basic, Some(Some("2.0.0")), "0.4.0"),
            StoreItemStatus::Installed
        );

        let future = sample_item(Some("2.0.0"), Some("0.5.0"));
        assert_eq!(
            classify_store_item(&future, None, "0.4.0"),
            StoreItemStatus::Incompatible {
                required: "0.5.0".into(),
            }
        );
    }
}
