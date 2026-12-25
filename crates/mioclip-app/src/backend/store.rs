//! In-app extension store index fetching (official + custom sources), mirror fallback,
//! per-source 6-hour caching, fault isolation, URL policy, and status classification.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mioclip_runtime::settings::StoreSourceConfig;
use semver::Version;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::backend::types::{
    StoreCatalog, StoreExtensionItem, StoreSourceProbeResult, StoreSourceStatus,
};

pub const OFFICIAL_SOURCE_ID: &str = "official";
pub const OFFICIAL_SOURCE_NAME: &str = "MioClip 官方源";
pub const OFFICIAL_STORE_INDEX_URL: &str =
    "https://mioclip.github.io/downloads/extensions/index.json";
pub const RAW_STORE_INDEX_URL: &str = "https://raw.githubusercontent.com/mioclip/mioclip.github.io/main/public/downloads/extensions/index.json";
pub const OFFICIAL_DOWNLOAD_PREFIX: &str = "https://mioclip.github.io/downloads/extensions/";
pub const RAW_DOWNLOAD_PREFIX: &str =
    "https://raw.githubusercontent.com/mioclip/mioclip.github.io/main/public/downloads/extensions/";
pub const CACHE_TTL_SECS: u64 = 6 * 3600;
const MAX_INDEX_BYTES: u64 = 2 * 1024 * 1024;
pub const STORE_CACHE_DIR: &str = "store_cache";
const LEGACY_OFFICIAL_CACHE_FILE: &str = "store_index_cache.json";

const MIRROR_PREFIXES: &[&str] = &["https://gh-proxy.com/", "https://gh-proxy.org/"];

#[derive(Clone)]
struct MemoryCacheEntry {
    key: String,
    catalog: StoreCatalog,
}

static MEMORY_CACHE: Mutex<Option<MemoryCacheEntry>> = Mutex::new(None);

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
    name: Option<String>,
    #[serde(default)]
    extensions: Vec<StoreExtensionItem>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskStoreCache {
    fetched_at_unix: u64,
    #[serde(default)]
    source_url: String,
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

fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in input.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Returns `true` when `u` points at the local loopback interface (`localhost`, `127.0.0.0/8`, `::1`).
pub fn is_loopback_host(u: &Url) -> bool {
    match u.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Returns `true` when `u` is allowed for store index and package downloads:
/// HTTPS anywhere, or plain HTTP strictly on local loopback (`localhost` / `127.0.0.0/8` / `::1`),
/// with no embedded credentials or fragment.
pub fn is_allowed_store_url(u: &Url) -> bool {
    (u.scheme() == "https" || (u.scheme() == "http" && is_loopback_host(u)))
        && u.username().is_empty()
        && u.password().is_none()
        && u.fragment().is_none()
}

/// Validates and normalizes a store index URL entered by the user.
pub fn validate_store_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入商店源 URL / Please enter a store source URL".to_owned());
    }
    let parsed = Url::parse(trimmed).map_err(|_| "URL 格式无效 / Invalid URL format".to_owned())?;
    if !is_allowed_store_url(&parsed) {
        return Err(
            "仅支持 HTTPS 链接（本地调试允许 http://127.0.0.1 或 http://localhost） / HTTPS URL required (http://127.0.0.1 and http://localhost allowed for local testing)"
                .to_owned(),
        );
    }
    Ok(parsed.to_string())
}

/// Clears the merged in-memory store catalog cache (called after source mutations).
pub fn invalidate_memory_cache() {
    if let Ok(mut guard) = MEMORY_CACHE.lock() {
        *guard = None;
    }
}

/// Derives a readable, deterministic, non-reserved source ID from a canonical store URL.
pub fn make_source_id(canonical_url: &str) -> String {
    let parsed_host = Url::parse(canonical_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| "source".to_owned());
    let mut slug = String::new();
    let mut last_dash = true;
    for ch in parsed_host.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= 24 {
            break;
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "source" } else { slug };
    let hash = fnv1a_hex(canonical_url);
    format!("{slug}-{}", &hash[..8])
}

/// Returns the unified disk cache path for any source under `local/store_cache/`.
pub fn source_cache_path(local_dir: &Path, source_id: &str) -> PathBuf {
    let file = if source_id == OFFICIAL_SOURCE_ID {
        "official.json".to_owned()
    } else {
        format!("{}.json", fnv1a_hex(source_id))
    };
    local_dir.join(STORE_CACHE_DIR).join(file)
}

/// Deletes the persisted cache file for a removed custom store source.
pub fn delete_source_cache(source_id: &str) {
    if let Some(local_dir) = mioclip_runtime::settings::local_dir() {
        let _ = fs::remove_file(source_cache_path(&local_dir, source_id));
    }
}

/// Returns candidate URLs for the official store index respecting `update_priority`.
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

/// Returns candidate URLs for a custom store index (mirror-accelerating `raw.githubusercontent.com`).
pub fn custom_source_candidate_urls(canonical_url: &str, update_priority: &str) -> Vec<String> {
    if canonical_url.starts_with("https://raw.githubusercontent.com/") {
        let mut mirrors: Vec<String> = MIRROR_PREFIXES
            .iter()
            .map(|p| format!("{p}{canonical_url}"))
            .collect();
        if update_priority == "official" {
            let mut out = Vec::with_capacity(1 + mirrors.len());
            out.push(canonical_url.to_owned());
            out.append(&mut mirrors);
            return out;
        }
        mirrors.push(canonical_url.to_owned());
        return mirrors;
    }
    vec![canonical_url.to_owned()]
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
    let is_github_pkg = canonical_url.starts_with("https://raw.githubusercontent.com/")
        || (canonical_url.starts_with("https://github.com/")
            && canonical_url.contains("/releases/download/"));
    if is_github_pkg && Url::parse(canonical_url).is_ok_and(|u| is_allowed_store_url(&u)) {
        let mut mirrors: Vec<String> = MIRROR_PREFIXES
            .iter()
            .map(|p| format!("{p}{canonical_url}"))
            .collect();
        if update_priority == "official" {
            let mut out = Vec::with_capacity(1 + mirrors.len());
            out.push(canonical_url.to_owned());
            out.append(&mut mirrors);
            return out;
        }
        mirrors.push(canonical_url.to_owned());
        return mirrors;
    }
    vec![canonical_url.to_owned()]
}

fn sanitize_items(
    items: Vec<StoreExtensionItem>,
    base_url: Option<&Url>,
    source_id: &str,
    source_name: &str,
    is_official: bool,
) -> Vec<StoreExtensionItem> {
    items
        .into_iter()
        .filter_map(|mut item| {
            if item.id.trim().is_empty() {
                return None;
            }
            if item.name.trim().is_empty() {
                if !item.name_en.trim().is_empty() {
                    item.name = item.name_en.trim().to_owned();
                } else if !item.name_zh.trim().is_empty() {
                    item.name = item.name_zh.trim().to_owned();
                } else {
                    return None;
                }
            }
            let raw_dl = item.download_url.trim();
            if raw_dl.is_empty() {
                return None;
            }
            let resolved = Url::parse(raw_dl)
                .ok()
                .or_else(|| base_url.and_then(|b| b.join(raw_dl).ok()))?;
            if !is_allowed_store_url(&resolved) {
                return None;
            }
            item.download_url = resolved.to_string();
            item.source_id = source_id.to_owned();
            item.source_name = source_name.to_owned();
            if !is_official {
                item.featured = false;
                item.featured_order = None;
            }
            Some(item)
        })
        .collect()
}

fn parse_index_bytes_for(
    bytes: &[u8],
    fetched_at_unix: u64,
    base_url: Option<&Url>,
    source_id: &str,
    source_name: &str,
    is_official: bool,
) -> Result<(StoreCatalog, Option<String>), String> {
    let raw: RawStoreIndex =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid store index JSON: {e}"))?;
    let suggested_name = raw
        .name
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let extensions = sanitize_items(
        raw.extensions,
        base_url,
        source_id,
        source_name,
        is_official,
    );
    if extensions.is_empty() {
        return Err("Store index contains no valid extensions".to_owned());
    }
    Ok((
        StoreCatalog {
            extensions,
            sources: Vec::new(),
            from_cache: false,
            stale: false,
            fetched_at_unix,
        },
        suggested_name,
    ))
}

pub fn load_cache_from(path: &Path) -> Option<StoreCatalog> {
    load_cache_from_for(
        path,
        None,
        None,
        OFFICIAL_SOURCE_ID,
        OFFICIAL_SOURCE_NAME,
        true,
    )
}

fn load_cache_from_for(
    path: &Path,
    base_url: Option<&Url>,
    expected_url: Option<&str>,
    source_id: &str,
    source_name: &str,
    is_official: bool,
) -> Option<StoreCatalog> {
    let bytes = fs::read(path).ok()?;
    let disk: DiskStoreCache = serde_json::from_slice(&bytes).ok()?;
    if !disk.source_url.is_empty() && expected_url.is_some_and(|exp| disk.source_url != exp) {
        return None;
    }
    let extensions = sanitize_items(
        disk.extensions,
        base_url,
        source_id,
        source_name,
        is_official,
    );
    if extensions.is_empty() {
        return None;
    }
    Some(StoreCatalog {
        extensions,
        sources: Vec::new(),
        from_cache: true,
        stale: false,
        fetched_at_unix: disk.fetched_at_unix,
    })
}

pub fn save_cache_to(path: &Path, source_url: &str, catalog: &StoreCatalog) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let payload = DiskStoreCache {
        fetched_at_unix: catalog.fetched_at_unix,
        source_url: source_url.to_owned(),
        extensions: catalog.extensions.clone(),
    };
    let Ok(bytes) = serde_json::to_vec(&payload) else {
        return;
    };
    let tmp = parent.join(format!(
        "{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("store_cache")
    ));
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

type SourceFetchResult = (Vec<StoreExtensionItem>, StoreSourceStatus);

fn fetch_and_parse_index(
    candidates: &[String],
    base_url: Option<&Url>,
    source_id: &str,
    source_name: &str,
    is_official: bool,
    timeout_secs: u64,
    now: u64,
) -> Result<(StoreCatalog, Option<String>), String> {
    let https_agent = mioclip_exec::http::https_agent(Duration::from_secs(timeout_secs), false);
    let loopback_agent =
        mioclip_exec::http::loopback_http_agent(Duration::from_secs(timeout_secs), false);
    let mut last_err = None;
    for candidate in candidates {
        let is_https = candidate
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"));
        let agent = if is_https {
            &https_agent
        } else {
            &loopback_agent
        };
        let resp = match agent.get(candidate).call() {
            Ok(r) => r,
            Err(e) => {
                last_err = Some(e.to_string());
                continue;
            }
        };
        let status_code = resp.status().as_u16();
        if !(200..300).contains(&status_code) {
            last_err = Some(format!("HTTP {status_code}"));
            continue;
        }
        let mut resp = resp;
        let bytes = match resp
            .body_mut()
            .with_config()
            .limit(MAX_INDEX_BYTES)
            .read_to_vec()
        {
            Ok(b) => b,
            Err(e) => {
                last_err = Some(e.to_string());
                continue;
            }
        };
        match parse_index_bytes_for(&bytes, now, base_url, source_id, source_name, is_official) {
            Ok(parsed) => return Ok(parsed),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| "获取索引失败 / Failed to load index".to_owned()))
}

#[allow(clippy::too_many_arguments)]
fn fetch_single_source(
    source_id: &str,
    source_name: &str,
    canonical_url: &str,
    is_official: bool,
    force: bool,
    candidates: &[String],
    disk_path: Option<&Path>,
    timeout_secs: u64,
    now: u64,
) -> SourceFetchResult {
    let base_url = Url::parse(canonical_url).ok();
    if !force
        && let Some(p) = disk_path
        && let Some(disk) = load_cache_from_for(
            p,
            base_url.as_ref(),
            Some(canonical_url),
            source_id,
            source_name,
            is_official,
        )
    {
        let stale = !is_fresh(&disk, now);
        let status = StoreSourceStatus {
            id: source_id.to_owned(),
            name: source_name.to_owned(),
            url: canonical_url.to_owned(),
            enabled: true,
            builtin: is_official,
            item_count: disk.extensions.len(),
            from_cache: true,
            stale,
            fetched_at_unix: disk.fetched_at_unix,
            error: None,
        };
        return (disk.extensions, status);
    }

    match fetch_and_parse_index(
        candidates,
        base_url.as_ref(),
        source_id,
        source_name,
        is_official,
        timeout_secs,
        now,
    ) {
        Ok((catalog, _)) => {
            if let Some(p) = disk_path {
                save_cache_to(p, canonical_url, &catalog);
            }
            let status = StoreSourceStatus {
                id: source_id.to_owned(),
                name: source_name.to_owned(),
                url: canonical_url.to_owned(),
                enabled: true,
                builtin: is_official,
                item_count: catalog.extensions.len(),
                from_cache: false,
                stale: false,
                fetched_at_unix: now,
                error: None,
            };
            (catalog.extensions, status)
        }
        Err(err) => {
            if let Some(p) = disk_path
                && let Some(stale) = load_cache_from_for(
                    p,
                    base_url.as_ref(),
                    Some(canonical_url),
                    source_id,
                    source_name,
                    is_official,
                )
            {
                let status = StoreSourceStatus {
                    id: source_id.to_owned(),
                    name: source_name.to_owned(),
                    url: canonical_url.to_owned(),
                    enabled: true,
                    builtin: is_official,
                    item_count: stale.extensions.len(),
                    from_cache: true,
                    stale: true,
                    fetched_at_unix: stale.fetched_at_unix,
                    error: Some(err),
                };
                return (stale.extensions, status);
            }

            let status = StoreSourceStatus {
                id: source_id.to_owned(),
                name: source_name.to_owned(),
                url: canonical_url.to_owned(),
                enabled: true,
                builtin: is_official,
                item_count: 0,
                from_cache: false,
                stale: true,
                fetched_at_unix: 0,
                error: Some(err),
            };
            (Vec::new(), status)
        }
    }
}

/// Validates and probes a custom store index URL without touching disk cache.
pub fn probe_source(
    raw_url: &str,
    update_priority: &str,
) -> Result<StoreSourceProbeResult, String> {
    let url = validate_store_url(raw_url)?;
    let base_url = Url::parse(&url).ok();
    let candidates = custom_source_candidate_urls(&url, update_priority);
    let (catalog, suggested_name) = fetch_and_parse_index(
        &candidates,
        base_url.as_ref(),
        "probe",
        "probe",
        false,
        10,
        0,
    )?;
    Ok(StoreSourceProbeResult {
        item_count: catalog.extensions.len(),
        suggested_name,
    })
}

fn cache_key_for(update_priority: &str, custom_sources: &[StoreSourceConfig]) -> String {
    let mut key = format!("{update_priority}|");
    for src in custom_sources {
        key.push_str(&format!(
            "{}:{}:{}:{};",
            src.id, src.name, src.url, src.enabled
        ));
    }
    key
}

fn fetch_catalog_with_cache(
    force: bool,
    update_priority: &str,
    custom_sources: &[StoreSourceConfig],
    local_dir: Option<&Path>,
    now: u64,
) -> Result<StoreCatalog, String> {
    let mem_key = cache_key_for(update_priority, custom_sources);
    if !force
        && let Some(mem) = MEMORY_CACHE.lock().unwrap().clone()
        && mem.key == mem_key
        && !mem.catalog.extensions.is_empty()
    {
        let mut hit = mem.catalog;
        hit.from_cache = true;
        hit.stale = !is_fresh(&hit, now);
        return Ok(hit);
    }

    let official_candidates = index_candidate_urls(update_priority);
    let enabled_custom: Vec<&StoreSourceConfig> =
        custom_sources.iter().filter(|s| s.enabled).collect();
    let official_disk = local_dir.map(|d| source_cache_path(d, OFFICIAL_SOURCE_ID));

    let (official_res, custom_results): (SourceFetchResult, Vec<SourceFetchResult>) =
        std::thread::scope(|scope| {
            let off_disk_ref = official_disk.as_deref();
            let off_handle = scope.spawn(move || {
                fetch_single_source(
                    OFFICIAL_SOURCE_ID,
                    OFFICIAL_SOURCE_NAME,
                    OFFICIAL_STORE_INDEX_URL,
                    true,
                    force,
                    &official_candidates,
                    off_disk_ref,
                    15,
                    now,
                )
            });
            let custom_handles: Vec<_> = enabled_custom
                .iter()
                .map(|src| {
                    let candidates = custom_source_candidate_urls(&src.url, update_priority);
                    let disk = local_dir.map(|d| source_cache_path(d, &src.id));
                    scope.spawn(move || {
                        fetch_single_source(
                            &src.id,
                            &src.name,
                            &src.url,
                            false,
                            force,
                            &candidates,
                            disk.as_deref(),
                            10,
                            now,
                        )
                    })
                })
                .collect();
            let off = off_handle.join().unwrap_or_else(|_| {
                (
                    Vec::new(),
                    StoreSourceStatus {
                        id: OFFICIAL_SOURCE_ID.to_owned(),
                        name: OFFICIAL_SOURCE_NAME.to_owned(),
                        url: OFFICIAL_STORE_INDEX_URL.to_owned(),
                        enabled: true,
                        builtin: true,
                        item_count: 0,
                        from_cache: false,
                        stale: true,
                        fetched_at_unix: 0,
                        error: Some("Official source worker panicked".to_owned()),
                    },
                )
            });
            let customs = custom_handles
                .into_iter()
                .zip(enabled_custom.iter())
                .map(|(h, src)| {
                    h.join().unwrap_or_else(|_| {
                        (
                            Vec::new(),
                            StoreSourceStatus {
                                id: src.id.clone(),
                                name: src.name.clone(),
                                url: src.url.clone(),
                                enabled: true,
                                builtin: false,
                                item_count: 0,
                                from_cache: false,
                                stale: true,
                                fetched_at_unix: 0,
                                error: Some("Source worker panicked".to_owned()),
                            },
                        )
                    })
                })
                .collect();
            (off, customs)
        });

    let mut seen_ids = HashSet::new();
    let mut merged = Vec::new();
    let mut statuses = Vec::with_capacity(1 + custom_sources.len());

    let (off_items, off_status) = official_res;
    let mut all_from_cache = off_status.from_cache;
    let mut any_stale = off_status.stale;
    let mut oldest_fetched = off_status.fetched_at_unix;
    for item in off_items {
        if seen_ids.insert(item.id.clone()) {
            merged.push(item);
        }
    }
    statuses.push(off_status);

    let mut custom_map = std::collections::HashMap::new();
    for (src, res) in enabled_custom.into_iter().zip(custom_results) {
        custom_map.insert(src.id.clone(), res);
    }

    for src in custom_sources {
        if !src.enabled {
            statuses.push(StoreSourceStatus {
                id: src.id.clone(),
                name: src.name.clone(),
                url: src.url.clone(),
                enabled: false,
                builtin: false,
                item_count: 0,
                from_cache: false,
                stale: false,
                fetched_at_unix: 0,
                error: None,
            });
            continue;
        }
        if let Some((items, st)) = custom_map.remove(&src.id) {
            if st.item_count > 0 {
                all_from_cache &= st.from_cache;
                if st.fetched_at_unix > 0
                    && (oldest_fetched == 0 || st.fetched_at_unix < oldest_fetched)
                {
                    oldest_fetched = st.fetched_at_unix;
                }
            }
            any_stale |= st.stale;
            for item in items {
                if seen_ids.insert(item.id.clone()) {
                    merged.push(item);
                }
            }
            statuses.push(st);
        }
    }

    if merged.is_empty() {
        return Err("获取扩展商店索引失败 / Failed to load extension store".to_owned());
    }

    let catalog = StoreCatalog {
        extensions: merged,
        sources: statuses,
        from_cache: all_from_cache,
        stale: any_stale,
        fetched_at_unix: if oldest_fetched > 0 {
            oldest_fetched
        } else {
            now
        },
    };
    *MEMORY_CACHE.lock().unwrap() = Some(MemoryCacheEntry {
        key: mem_key,
        catalog: catalog.clone(),
    });
    Ok(catalog)
}

/// Fetches the merged official + custom extension store catalog with per-source 6h caching.
pub fn fetch_catalog(
    force: bool,
    update_priority: &str,
    custom_sources: &[StoreSourceConfig],
) -> Result<StoreCatalog, String> {
    if let Ok(local_file) = std::env::var("MIOCLIP_STORE_INDEX_FILE") {
        let trimmed = local_file.trim();
        if !trimmed.is_empty() {
            let bytes = fs::read(trimmed).map_err(|_| {
                "读取本地扩展商店索引失败 / Failed to read local store index file".to_owned()
            })?;
            return parse_index_bytes_for(
                &bytes,
                now_unix_secs(),
                None,
                OFFICIAL_SOURCE_ID,
                OFFICIAL_SOURCE_NAME,
                true,
            )
            .map(|(cat, _)| cat);
        }
    }

    let now = now_unix_secs();
    let local_dir = mioclip_runtime::settings::local_dir();
    if let Some(ref d) = local_dir {
        let legacy = d.join(LEGACY_OFFICIAL_CACHE_FILE);
        if legacy.exists() {
            let _ = fs::remove_file(legacy);
        }
    }
    fetch_catalog_with_cache(
        force,
        update_priority,
        custom_sources,
        local_dir.as_deref(),
        now,
    )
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

/// Lightweight version snapshot extracted from the store catalog for startup update checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreVersionEntry {
    pub id: String,
    pub version: Option<String>,
    pub min_app_version: Option<String>,
}

impl StoreVersionEntry {
    pub fn from_item(item: &StoreExtensionItem) -> Self {
        Self {
            id: item.id.clone(),
            version: item.version.clone(),
            min_app_version: item.min_app_version.clone(),
        }
    }
}

/// Counts installed non-builtin extensions that have a newer compatible version in the catalog.
pub fn count_available_updates(
    catalog: &[StoreVersionEntry],
    installed: &[crate::backend::types::ExtensionItem],
    current_app_version: &str,
) -> usize {
    if catalog.is_empty() || installed.is_empty() {
        return 0;
    }
    let cur_app = parse_version(current_app_version);
    let installed_map: std::collections::HashMap<String, Option<&str>> = installed
        .iter()
        .filter(|e| !e.builtin && !e.folder && !e.separator)
        .map(|e| (e.id.to_ascii_lowercase(), e.version.as_deref()))
        .collect();
    if installed_map.is_empty() {
        return 0;
    }
    let mut seen = HashSet::new();
    let mut updates = 0usize;
    for item in catalog {
        let key = item.id.to_ascii_lowercase();
        if !seen.insert(key.clone()) {
            continue;
        }
        let Some(&installed_ver) = installed_map.get(&key) else {
            continue;
        };
        if let (Some(req_raw), Some(cur_app_ver)) = (
            item.min_app_version
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            cur_app.as_ref(),
        ) && let Some(req_ver) = parse_version(req_raw)
            && req_ver.cmp_precedence(cur_app_ver) == std::cmp::Ordering::Greater
        {
            continue;
        }
        let Some(latest_raw) = item
            .version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let is_newer = match (
            installed_ver.and_then(parse_version),
            parse_version(latest_raw),
        ) {
            (None, Some(_)) => true,
            (Some(cur), Some(latest)) => latest.cmp_precedence(&cur) == std::cmp::Ordering::Greater,
            _ => false,
        };
        if is_newer {
            updates += 1;
        }
    }
    updates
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
            source_id: OFFICIAL_SOURCE_ID.into(),
            source_name: OFFICIAL_SOURCE_NAME.into(),
        }
    }

    #[test]
    fn validate_store_url_enforces_https_except_loopback() {
        assert!(validate_store_url("https://example.com/index.json").is_ok());
        assert!(validate_store_url("http://127.0.0.1:8080/index.json").is_ok());
        assert!(validate_store_url("http://localhost:3000/index.json").is_ok());
        assert!(validate_store_url("http://[::1]:9000/index.json").is_ok());
        assert!(validate_store_url("http://example.com/index.json").is_err());
        assert!(validate_store_url("http://192.168.1.5/index.json").is_err());
        assert!(validate_store_url("file:///C:/index.json").is_err());
        assert!(validate_store_url("https://user:pass@example.com/index.json").is_err());
        assert!(validate_store_url("https://example.com/index.json#frag").is_err());
    }

    #[test]
    fn make_source_id_is_readable_deterministic_and_non_official() {
        let id_local = make_source_id("http://127.0.0.1:8080/index.json");
        assert_eq!(id_local, make_source_id("http://127.0.0.1:8080/index.json"));
        assert_ne!(id_local, make_source_id("http://127.0.0.1:8081/index.json"));
        assert!(id_local.starts_with("127-0-0-1-"));
        assert_ne!(id_local, OFFICIAL_SOURCE_ID);

        let id_team = make_source_id("https://Team.Example.com/ext/index.json");
        assert!(id_team.starts_with("team-example-com-"));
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

        let gh_raw = "https://raw.githubusercontent.com/org/repo/main/pkg.mioclipextz";
        let gh_raw_mirror = package_candidate_urls(gh_raw, "mirror");
        assert!(gh_raw_mirror[0].starts_with("https://gh-proxy.com/"));
        assert_eq!(gh_raw_mirror.last().map(String::as_str), Some(gh_raw));
        let gh_raw_direct = package_candidate_urls(gh_raw, "official");
        assert_eq!(gh_raw_direct[0], gh_raw);

        let gh_rel = "https://github.com/org/repo/releases/download/v1.0.0/pkg.mioclipextz";
        let gh_rel_mirror = package_candidate_urls(gh_rel, "mirror");
        assert!(gh_rel_mirror[0].starts_with("https://gh-proxy.com/"));
        assert_eq!(gh_rel_mirror.last().map(String::as_str), Some(gh_rel));
    }

    #[test]
    fn cache_round_trip_url_mismatch_invalidation_and_force_stale_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let path = source_cache_path(dir.path(), OFFICIAL_SOURCE_ID);
        assert!(path.ends_with("store_cache/official.json"));
        let now = 1_700_000_000;
        let catalog = StoreCatalog {
            extensions: vec![sample_item(Some("1.0.0"), None)],
            sources: Vec::new(),
            from_cache: false,
            stale: false,
            fetched_at_unix: now,
        };
        save_cache_to(&path, OFFICIAL_STORE_INDEX_URL, &catalog);
        let loaded = load_cache_from(&path).expect("cache should load");
        assert!(loaded.from_cache);
        assert_eq!(loaded.extensions.len(), 1);
        assert!(is_fresh(&loaded, now + CACHE_TTL_SECS - 1));
        assert!(!is_fresh(&loaded, now + CACHE_TTL_SECS));

        // URL mismatch automatically invalidates cached entry
        assert!(
            load_cache_from_for(
                &path,
                None,
                Some("https://other.example/index.json"),
                "custom-x",
                "Other",
                false
            )
            .is_none()
        );

        invalidate_memory_cache();
        let fresh = fetch_catalog_with_cache(false, "mirror", &[], Some(dir.path()), now + 60)
            .expect("fresh cache hit");
        assert!(fresh.from_cache);
        assert!(!fresh.stale);

        invalidate_memory_cache();
        let stale =
            fetch_catalog_with_cache(false, "mirror", &[], Some(dir.path()), now + CACHE_TTL_SECS)
                .expect("expired cache returns stale immediately");
        assert!(stale.from_cache);
        assert!(stale.stale);

        // Forced refresh failure must preserve valid disk cache with error
        let custom_id = "custom-dead";
        let dead_url = "http://127.0.0.1:1/index.json";
        let custom_path = source_cache_path(dir.path(), custom_id);
        let mut custom_item = sample_item(Some("1.0.0"), None);
        custom_item.id = "com.custom.cached".into();
        custom_item.download_url = "http://127.0.0.1:1/a.mioclipextz".into();
        let custom_cat = StoreCatalog {
            extensions: vec![custom_item],
            sources: Vec::new(),
            from_cache: false,
            stale: false,
            fetched_at_unix: now,
        };
        save_cache_to(&custom_path, dead_url, &custom_cat);
        let (items, st) = fetch_single_source(
            custom_id,
            "Cached Dead",
            dead_url,
            false,
            true,
            &[dead_url.to_owned()],
            Some(&custom_path),
            1,
            now + 120,
        );
        assert_eq!(items.len(), 1);
        assert!(st.from_cache && st.stale && st.error.is_some());
    }

    #[test]
    fn custom_source_merges_resolves_relative_urls_dedups_official_first_and_isolates_failures() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local store server");
        let addr = listener.local_addr().unwrap();
        let body = serde_json::json!({
            "name": "团队示例源",
            "extensions": [
                {
                    "id": "com.mioclip.extension.demo",
                    "name": "Hijack Demo",
                    "featured": true,
                    "downloadUrl": "./hijack.mioclipextz"
                },
                {
                    "id": "com.team.custom.tool",
                    "nameZh": "团队工具",
                    "featured": true,
                    "downloadUrl": "./TeamTool.mioclipextz"
                }
            ]
        })
        .to_string();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let off_path = source_cache_path(dir.path(), OFFICIAL_SOURCE_ID);
        let now = 1_700_000_000;
        let off_cat = StoreCatalog {
            extensions: vec![sample_item(Some("1.0.0"), None)],
            sources: Vec::new(),
            from_cache: false,
            stale: false,
            fetched_at_unix: now,
        };
        save_cache_to(&off_path, OFFICIAL_STORE_INDEX_URL, &off_cat);

        let good_url = format!("http://{addr}/extensions/index.json");
        let probe = probe_source(&good_url, "mirror").unwrap();
        assert_eq!(probe.item_count, 2);
        assert_eq!(probe.suggested_name.as_deref(), Some("团队示例源"));

        let customs = vec![
            StoreSourceConfig {
                id: "custom-team".into(),
                name: "团队源".into(),
                url: good_url.clone(),
                enabled: true,
            },
            StoreSourceConfig {
                id: "custom-broken".into(),
                name: "离线源".into(),
                url: "http://127.0.0.1:1/index.json".into(),
                enabled: true,
            },
            StoreSourceConfig {
                id: "custom-off".into(),
                name: "已禁用源".into(),
                url: "https://disabled.example.com/index.json".into(),
                enabled: false,
            },
        ];

        invalidate_memory_cache();
        let merged =
            fetch_catalog_with_cache(false, "mirror", &customs, Some(dir.path()), now + 60)
                .expect("merged catalog succeeds despite broken custom source");
        server.join().unwrap();

        assert_eq!(merged.extensions.len(), 2, "duplicate ID must be deduped");
        assert_eq!(merged.extensions[0].source_id, OFFICIAL_SOURCE_ID);
        let team = &merged.extensions[1];
        assert_eq!(team.id, "com.team.custom.tool");
        assert_eq!(team.name, "团队工具");
        assert_eq!(team.source_id, "custom-team");
        assert!(
            !team.featured,
            "third-party source must not hijack featured"
        );
        assert_eq!(
            team.download_url,
            format!("http://{addr}/extensions/TeamTool.mioclipextz")
        );

        let broken_st = merged
            .sources
            .iter()
            .find(|s| s.id == "custom-broken")
            .expect("broken source status present");
        assert!(broken_st.error.is_some());
        let off_st = merged
            .sources
            .iter()
            .find(|s| s.id == "custom-off")
            .expect("disabled source status present");
        assert!(!off_st.enabled);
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

    #[test]
    fn count_available_updates_handles_newer_same_incompatible_and_duplicates() {
        use crate::backend::types::ExtensionItem;

        let make_ext = |id: &str, ver: Option<&str>, builtin: bool| ExtensionItem {
            id: id.into(),
            name: id.into(),
            version: ver.map(str::to_owned),
            enabled: true,
            builtin,
            online: true,
            error: None,
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            icon: None,
            custom_icon: None,
            default_icon: None,
            description: None,
            fields: Vec::new(),
            has_settings_ui: false,
            app_filter: None,
        };

        let installed = vec![
            make_ext("com.demo.update", Some("1.0.0"), false),
            make_ext("com.demo.same", Some("1.2.0"), false),
            make_ext("com.demo.incompat", Some("1.0.0"), false),
            make_ext("com.demo.unversioned", None, false),
            make_ext("builtin.copy", Some("1.0.0"), true),
        ];
        let catalog = vec![
            StoreVersionEntry {
                id: "com.demo.update".into(),
                version: Some("1.3.0".into()),
                min_app_version: Some("0.4.0".into()),
            },
            // Duplicate ID (lower version) should be ignored (first source wins).
            StoreVersionEntry {
                id: "COM.DEMO.UPDATE".into(),
                version: Some("9.9.9".into()),
                min_app_version: None,
            },
            StoreVersionEntry {
                id: "com.demo.same".into(),
                version: Some("1.2.0".into()),
                min_app_version: None,
            },
            StoreVersionEntry {
                id: "com.demo.incompat".into(),
                version: Some("2.0.0".into()),
                min_app_version: Some("0.9.0".into()),
            },
            StoreVersionEntry {
                id: "com.demo.unversioned".into(),
                version: Some("0.1.0".into()),
                min_app_version: None,
            },
            StoreVersionEntry {
                id: "builtin.copy".into(),
                version: Some("9.9.9".into()),
                min_app_version: None,
            },
        ];
        assert_eq!(count_available_updates(&catalog, &installed, "0.4.0"), 2);
    }
}
