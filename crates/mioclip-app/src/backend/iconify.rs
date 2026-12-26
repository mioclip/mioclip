//! Online icon search and batch SVG fetching via the public Iconify API.

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use nsh_core::prelude::{global, spawn, timer};
use serde::Deserialize;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};
use url::Url;

use crate::ui::icons::valid_inline_svg;

/// Curated Iconify icon set filters `(prefix, zh_label, en_label)`.
pub const ICONIFY_COLLECTIONS: &[(&str, &str, &str)] = &[
    ("", "全部", "All"),
    ("lucide", "Lucide", "Lucide"),
    ("tabler", "Tabler", "Tabler"),
    ("mdi", "MDI", "MDI"),
    ("simple-icons", "品牌", "Brands"),
    ("heroicons", "Heroicons", "Heroicons"),
    ("solar", "Solar", "Solar"),
];

const ICONIFY_HOSTS: &[&str] = &["https://api.iconify.design", "https://api.simplesvg.com"];

const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
const FAILED_RETRY_COOLDOWN: Duration = Duration::from_secs(60);
const MAX_CACHE_ENTRIES: usize = 32;
const MAX_BATCH_ICONS: usize = 40;
const ICONIFY_SEGMENT_MAX_LEN: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineIconItem {
    /// Iconify identifier, e.g. `"lucide:sparkles"`.
    pub id: String,
    /// Validated, self-contained inline `<svg ...>...</svg>` markup.
    pub svg: String,
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    icons: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct IconifySetResponse {
    #[serde(default)]
    width: Option<f32>,
    #[serde(default)]
    height: Option<f32>,
    #[serde(default)]
    icons: HashMap<String, IconifyIconData>,
    #[serde(default)]
    aliases: HashMap<String, IconifyAliasData>,
}

#[derive(Debug, Deserialize)]
struct IconifyIconData {
    body: String,
    #[serde(default)]
    left: Option<f32>,
    #[serde(default)]
    top: Option<f32>,
    #[serde(default)]
    width: Option<f32>,
    #[serde(default)]
    height: Option<f32>,
    #[serde(default, rename = "hFlip")]
    h_flip: Option<bool>,
    #[serde(default, rename = "vFlip")]
    v_flip: Option<bool>,
    #[serde(default)]
    rotate: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct IconifyAliasData {
    parent: String,
    #[serde(default)]
    left: Option<f32>,
    #[serde(default)]
    top: Option<f32>,
    #[serde(default)]
    width: Option<f32>,
    #[serde(default)]
    height: Option<f32>,
    #[serde(default, rename = "hFlip")]
    h_flip: Option<bool>,
    #[serde(default, rename = "vFlip")]
    v_flip: Option<bool>,
    #[serde(default)]
    rotate: Option<i32>,
}

type IconCacheMap = HashMap<(String, String), Vec<OnlineIconItem>>;

fn cache() -> &'static Mutex<IconCacheMap> {
    static CACHE: OnceLock<Mutex<IconCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

const PREFETCH_WORKERS: usize = 4;
const ICON_READY_COALESCE: Duration = Duration::from_millis(40);

fn resolved_svgs() -> &'static Mutex<HashMap<String, Option<String>>> {
    static RESOLVED: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    RESOLVED.get_or_init(|| Mutex::new(HashMap::new()))
}

struct PrefetchQueue {
    queue: Mutex<VecDeque<(String, String)>>,
    cv: Condvar,
}

fn prefetch_queue() -> &'static PrefetchQueue {
    static POOL: OnceLock<PrefetchQueue> = OnceLock::new();
    POOL.get_or_init(|| PrefetchQueue {
        queue: Mutex::new(VecDeque::new()),
        cv: Condvar::new(),
    })
}

fn in_flight_fetches() -> &'static Mutex<HashSet<String>> {
    static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(|| Mutex::new(HashSet::new()))
}

fn failed_until() -> &'static Mutex<HashMap<String, Instant>> {
    static FAILED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    FAILED.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct IconCacheRevision(u64);

fn icon_notify_channel() -> &'static (async_channel::Sender<()>, async_channel::Receiver<()>) {
    static CH: OnceLock<(async_channel::Sender<()>, async_channel::Receiver<()>)> = OnceLock::new();
    CH.get_or_init(|| async_channel::bounded(1))
}

fn notify_icon_ready() {
    let _ = icon_notify_channel().0.try_send(());
}

/// Reactive revision bumped whenever an Iconify icon finishes downloading into the cache.
pub fn icon_cache_revision() -> u64 {
    global::<IconCacheRevision>().get().0
}

/// Starts a single per-engine-thread pump that wakes reactive icon views when disk cache updates.
pub fn ensure_icon_cache_pump() {
    thread_local! {
        static PUMP_STARTED: Cell<bool> = const { Cell::new(false) };
    }
    let should_start = PUMP_STARTED.with(|flag| {
        if flag.get() {
            false
        } else {
            flag.set(true);
            true
        }
    });
    if !should_start {
        return;
    }
    let rx = icon_notify_channel().1.clone();
    spawn(async move {
        while rx.recv().await.is_ok() {
            // Coalesce icon completion bursts into a single reactive redraw.
            timer(ICON_READY_COALESCE).await;
            while rx.try_recv().is_ok() {}
            let cur = global::<IconCacheRevision>().get().0;
            global::<IconCacheRevision>().set(IconCacheRevision(cur.wrapping_add(1)));
        }
    });
}

fn is_valid_iconify_segment(seg: &str) -> bool {
    (1..=ICONIFY_SEGMENT_MAX_LEN).contains(&seg.len())
        && seg
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

/// Parses `"iconify:prefix:name"` (or bare `"prefix:name"`) into normalized `(prefix, name)`.
pub fn parse_iconify_id(raw: Option<&str>) -> Option<(String, String)> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let body = if trimmed
        .as_bytes()
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"iconify:"))
    {
        &trimmed[8..]
    } else {
        return None;
    };
    parse_bare_iconify_pair(body)
}

fn parse_bare_iconify_pair(raw: &str) -> Option<(String, String)> {
    let (p_raw, n_raw) = raw.trim().split_once(':')?;
    let prefix = p_raw.trim().to_ascii_lowercase();
    let name = n_raw.trim().to_ascii_lowercase();
    if is_valid_iconify_segment(&prefix) && is_valid_iconify_segment(&name) {
        Some((prefix, name))
    } else {
        None
    }
}

/// Normalizes `"lucide:sparkles"` or `"iconify:lucide:sparkles"` into `"iconify:lucide:sparkles"`.
pub fn format_iconify_value(id: &str) -> Option<String> {
    let trimmed = id.trim();
    let (prefix, name) = if trimmed
        .as_bytes()
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"iconify:"))
    {
        parse_bare_iconify_pair(&trimmed[8..])?
    } else {
        parse_bare_iconify_pair(trimmed)?
    };
    Some(format!("iconify:{prefix}:{name}"))
}

fn icon_cache_dir() -> Option<PathBuf> {
    mioclip_runtime::settings::local_dir().map(|d| d.join("icon-cache"))
}

fn cache_file_path_in(base: &Path, prefix: &str, name: &str) -> PathBuf {
    base.join(prefix).join(format!("{name}.svg"))
}

fn cache_key_pair(prefix: &str, name: &str) -> String {
    format!("{prefix}:{name}")
}

fn store_cached_svg_in(base: Option<&Path>, prefix: &str, name: &str, svg: &str) -> Option<String> {
    let validated = valid_inline_svg(Some(svg))?;
    if !is_valid_iconify_segment(prefix) || !is_valid_iconify_segment(name) {
        return None;
    }
    if let Some(dir) = base {
        let path = cache_file_path_in(dir, prefix, name);
        if let Some(parent) = path.parent() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                tracing::warn!("failed to create icon cache dir: {e}");
            } else if let Err(e) = std::fs::write(&path, &validated) {
                tracing::warn!("failed to write cached icon {}: {e}", path.display());
            }
        }
    }
    Some(validated)
}

fn load_cached_svg_in(base: &Path, prefix: &str, name: &str) -> Option<String> {
    if !is_valid_iconify_segment(prefix) || !is_valid_iconify_segment(name) {
        return None;
    }
    let path = cache_file_path_in(base, prefix, name);
    let raw = std::fs::read_to_string(path).ok()?;
    valid_inline_svg(Some(&raw))
}

/// Validates and stores an Iconify SVG in memory and on disk, then notifies reactive views.
pub fn store_cached_svg(prefix: &str, name: &str, svg: &str) {
    let p = prefix.trim().to_ascii_lowercase();
    let n = name.trim().to_ascii_lowercase();
    let dir = icon_cache_dir();
    let Some(validated) = store_cached_svg_in(dir.as_deref(), &p, &n, svg) else {
        return;
    };
    let key = cache_key_pair(&p, &n);
    if let Ok(mut guard) = resolved_svgs().lock() {
        guard.insert(key.clone(), Some(validated));
    }
    if let Ok(mut guard) = failed_until().lock() {
        guard.remove(&key);
    }
    notify_icon_ready();
}

/// Returns the validated SVG for `(prefix, name)` from memory or local disk cache.
/// Negative misses are cached in memory so the UI thread does not re-stat missing files.
pub fn get_cached_svg(prefix: &str, name: &str) -> Option<String> {
    let p = prefix.trim().to_ascii_lowercase();
    let n = name.trim().to_ascii_lowercase();
    if !is_valid_iconify_segment(&p) || !is_valid_iconify_segment(&n) {
        return None;
    }
    let key = cache_key_pair(&p, &n);
    if let Ok(guard) = resolved_svgs().lock()
        && let Some(hit) = guard.get(&key)
    {
        return hit.clone();
    }
    let loaded = icon_cache_dir().and_then(|dir| load_cached_svg_in(&dir, &p, &n));
    if let Ok(mut guard) = resolved_svgs().lock() {
        guard.insert(key, loaded.clone());
    }
    loaded
}

fn fetch_single_icon_with_agent(agent: &Agent, prefix: &str, name: &str) -> Result<String, String> {
    let p = prefix.trim().to_ascii_lowercase();
    let n = name.trim().to_ascii_lowercase();
    if !is_valid_iconify_segment(&p) || !is_valid_iconify_segment(&n) {
        return Err("invalid iconify identifier".into());
    }
    let (_used_host, set): (String, IconifySetResponse) =
        fetch_json_with_mirrors(agent, None, |host| {
            let mut url =
                Url::parse(&format!("{host}/{p}.json")).map_err(|e| format!("bad url: {e}"))?;
            url.query_pairs_mut().append_pair("icons", &n);
            Ok(url.into())
        })?;
    let svg = build_icon_svg(&set, &n).ok_or_else(|| format!("icon {p}:{n} not found"))?;
    store_cached_svg(&p, &n, &svg);
    Ok(svg)
}

/// Fetches a single Iconify icon directly from reachable mirrors and persists it to disk cache.
pub fn fetch_single_icon(prefix: &str, name: &str) -> Result<String, String> {
    let agent = http_agent();
    fetch_single_icon_with_agent(&agent, prefix, name)
}

fn ensure_prefetch_workers() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        for idx in 0..PREFETCH_WORKERS {
            let _ = std::thread::Builder::new()
                .name(format!("iconify-prefetch-{idx}"))
                .spawn(|| {
                    let pool = prefetch_queue();
                    let mut agent: Option<Agent> = None;
                    loop {
                        let next = {
                            let mut q = match pool.queue.lock() {
                                Ok(g) => g,
                                Err(e) => e.into_inner(),
                            };
                            while q.is_empty() {
                                q = match pool.cv.wait(q) {
                                    Ok(g) => g,
                                    Err(e) => e.into_inner(),
                                };
                            }
                            q.pop_front()
                        };
                        let Some((p, n)) = next else {
                            continue;
                        };
                        let key = cache_key_pair(&p, &n);
                        let client = agent.get_or_insert_with(http_agent);
                        if let Err(err) = fetch_single_icon_with_agent(client, &p, &n) {
                            tracing::debug!("iconify prefetch {key} failed: {err}");
                            if let Ok(mut guard) = failed_until().lock() {
                                guard.insert(key.clone(), Instant::now() + FAILED_RETRY_COOLDOWN);
                            }
                        }
                        if let Ok(mut guard) = in_flight_fetches().lock() {
                            guard.remove(&key);
                        }
                    }
                });
        }
    });
}

/// Lazily downloads an uncached Iconify icon on a bounded worker pool (deduplicated + cooldown).
pub fn prefetch_iconify_icon(prefix: &str, name: &str) {
    if cfg!(test) {
        return;
    }
    let p = prefix.trim().to_ascii_lowercase();
    let n = name.trim().to_ascii_lowercase();
    if !is_valid_iconify_segment(&p) || !is_valid_iconify_segment(&n) {
        return;
    }
    if get_cached_svg(&p, &n).is_some() {
        return;
    }
    let key = cache_key_pair(&p, &n);
    if let Ok(mut guard) = failed_until().lock()
        && let Some(&until) = guard.get(&key)
    {
        if Instant::now() < until {
            return;
        }
        guard.remove(&key);
    }
    if let Ok(mut guard) = in_flight_fetches().lock()
        && !guard.insert(key)
    {
        return;
    }
    ensure_prefetch_workers();
    let pool = prefetch_queue();
    if let Ok(mut q) = pool.queue.lock() {
        q.push_back((p, n));
        pool.cv.notify_one();
    }
}

/// Resolves either an inline SVG or a cached `iconify:prefix:name` icon (triggering prefetch on miss).
pub fn resolve_cached_svg(raw: Option<&str>) -> Option<String> {
    if let Some(inline) = valid_inline_svg(raw) {
        return Some(inline);
    }
    let (prefix, name) = parse_iconify_id(raw)?;
    if let Some(cached) = get_cached_svg(&prefix, &name) {
        return Some(cached);
    }
    prefetch_iconify_icon(&prefix, &name);
    None
}

fn http_agent() -> Agent {
    Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(false)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn ordered_hosts(preferred: Option<&str>) -> Vec<&'static str> {
    let mut out = Vec::with_capacity(ICONIFY_HOSTS.len());
    if let Some(pref) = preferred
        && let Some(&matched) = ICONIFY_HOSTS.iter().find(|&&h| h == pref)
    {
        out.push(matched);
    }
    for &host in ICONIFY_HOSTS {
        if !out.contains(&host) {
            out.push(host);
        }
    }
    out
}

fn fetch_json_with_mirrors<T: for<'de> Deserialize<'de>>(
    agent: &Agent,
    preferred_host: Option<&str>,
    build_url: impl Fn(&str) -> Result<String, String>,
) -> Result<(String, T), String> {
    let mut last_err = String::from("Iconify request failed");
    for host in ordered_hosts(preferred_host) {
        let url = build_url(host)?;
        let resp = match agent.get(&url).call() {
            Ok(r) => r,
            Err(e) => {
                last_err = format!("{e}");
                continue;
            }
        };
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            last_err = format!("HTTP {status}");
            continue;
        }
        let body = match resp.into_body().read_to_string() {
            Ok(b) => b,
            Err(e) => {
                last_err = format!("read error: {e}");
                continue;
            }
        };
        let parsed: T = match serde_json::from_str(&body) {
            Ok(p) => p,
            Err(e) => {
                last_err = format!("invalid JSON: {e}");
                continue;
            }
        };
        return Ok((host.to_owned(), parsed));
    }
    Err(last_err)
}

/// Groups `"prefix:name"` icon identifiers by prefix while preserving deduplicated names.
fn group_by_prefix(ids: &[String]) -> Vec<(String, Vec<String>)> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for id in ids {
        let Some((prefix, name)) = id.split_once(':') else {
            continue;
        };
        if prefix.is_empty() || name.is_empty() {
            continue;
        }
        let entry = map.entry(prefix.to_owned()).or_insert_with(|| {
            order.push(prefix.to_owned());
            Vec::new()
        });
        if !entry.iter().any(|existing| existing == name) {
            entry.push(name.to_owned());
        }
    }
    order
        .into_iter()
        .filter_map(|prefix| map.remove(&prefix).map(|names| (prefix, names)))
        .collect()
}

fn fmt_svg_num(v: f32) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// Resolves an Iconify icon (including up to 4 alias hops) and assembles validated inline SVG.
fn build_icon_svg(set: &IconifySetResponse, name: &str) -> Option<String> {
    let mut current = name;
    let mut h_flip = false;
    let mut v_flip = false;
    let mut rotate: i32 = 0;
    let mut left_override: Option<f32> = None;
    let mut top_override: Option<f32> = None;
    let mut width_override: Option<f32> = None;
    let mut height_override: Option<f32> = None;

    let mut data: Option<&IconifyIconData> = None;
    for _ in 0..=4 {
        if let Some(found) = set.icons.get(current) {
            data = Some(found);
            break;
        }
        let alias = set.aliases.get(current)?;
        h_flip ^= alias.h_flip.unwrap_or(false);
        v_flip ^= alias.v_flip.unwrap_or(false);
        rotate = (rotate + alias.rotate.unwrap_or(0)).rem_euclid(4);
        if left_override.is_none() {
            left_override = alias.left;
        }
        if top_override.is_none() {
            top_override = alias.top;
        }
        if width_override.is_none() {
            width_override = alias.width;
        }
        if height_override.is_none() {
            height_override = alias.height;
        }
        current = alias.parent.as_str();
    }

    let icon = data?;
    h_flip ^= icon.h_flip.unwrap_or(false);
    v_flip ^= icon.v_flip.unwrap_or(false);
    rotate = (rotate + icon.rotate.unwrap_or(0)).rem_euclid(4);

    let left = left_override.or(icon.left).unwrap_or(0.0);
    let top = top_override.or(icon.top).unwrap_or(0.0);
    let w = width_override.or(icon.width).or(set.width).unwrap_or(24.0);
    let h = height_override
        .or(icon.height)
        .or(set.height)
        .unwrap_or(24.0);
    if !left.is_finite()
        || !top.is_finite()
        || !w.is_finite()
        || !h.is_finite()
        || w <= 0.0
        || h <= 0.0
    {
        return None;
    }

    let mut transforms: Vec<String> = Vec::new();
    if rotate != 0 {
        let deg = rotate * 90;
        let cx = left + w / 2.0;
        let cy = top + h / 2.0;
        transforms.push(format!(
            "rotate({deg} {} {})",
            fmt_svg_num(cx),
            fmt_svg_num(cy)
        ));
    }
    if h_flip || v_flip {
        let tx = if h_flip { left * 2.0 + w } else { 0.0 };
        let ty = if v_flip { top * 2.0 + h } else { 0.0 };
        let sx = if h_flip { -1 } else { 1 };
        let sy = if v_flip { -1 } else { 1 };
        transforms.push(format!(
            "translate({} {}) scale({sx} {sy})",
            fmt_svg_num(tx),
            fmt_svg_num(ty)
        ));
    }

    let inner = if transforms.is_empty() {
        icon.body.trim().to_owned()
    } else {
        format!(
            "<g transform=\"{}\">{}</g>",
            transforms.join(" "),
            icon.body.trim()
        )
    };

    let body_low = inner.to_ascii_lowercase();
    let has_paint = body_low.contains("fill=") || body_low.contains("stroke=");
    let fill_attr = if has_paint {
        ""
    } else {
        " fill=\"currentColor\""
    };
    let raw = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\"{fill_attr}>{inner}</svg>",
        fmt_svg_num(left),
        fmt_svg_num(top),
        fmt_svg_num(w),
        fmt_svg_num(h)
    );
    valid_inline_svg(Some(&raw))
}

/// Searches the public Iconify API and batch-fetches validated inline SVGs.
pub fn search_icons(
    query: &str,
    prefix: &str,
    limit: usize,
) -> Result<Vec<OnlineIconItem>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let pref = prefix.trim();
    let clamped_limit = limit.clamp(1, 48);
    let cache_key = (q.to_ascii_lowercase(), pref.to_ascii_lowercase());
    if let Ok(guard) = cache().lock()
        && let Some(hit) = guard.get(&cache_key)
    {
        return Ok(hit.clone());
    }

    let agent = http_agent();
    let (used_host, search_res): (String, SearchResponse) =
        fetch_json_with_mirrors(&agent, None, |host| {
            let mut url =
                Url::parse(&format!("{host}/search")).map_err(|e| format!("bad url: {e}"))?;
            {
                let mut pairs = url.query_pairs_mut();
                pairs.append_pair("query", q);
                pairs.append_pair("limit", &clamped_limit.to_string());
                if !pref.is_empty() {
                    pairs.append_pair("prefix", pref);
                }
            }
            Ok(url.into())
        })?;

    let ordered_ids: Vec<String> = search_res.icons.into_iter().take(clamped_limit).collect();
    if ordered_ids.is_empty() {
        return Ok(Vec::new());
    }

    let groups = group_by_prefix(&ordered_ids);
    let preferred_mirror = used_host.as_str();
    let mut fetched_map: HashMap<String, String> = HashMap::new();
    let mut first_err: Option<String> = None;

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for (set_prefix, names) in &groups {
            for chunk in names.chunks(MAX_BATCH_ICONS) {
                let agent_ref = &agent;
                handles.push(scope.spawn(move || {
                    let icons_param = chunk.join(",");
                    let res: Result<(String, IconifySetResponse), String> =
                        fetch_json_with_mirrors(agent_ref, Some(preferred_mirror), |host| {
                            let mut url = Url::parse(&format!("{host}/{set_prefix}.json"))
                                .map_err(|e| format!("bad url: {e}"))?;
                            url.query_pairs_mut().append_pair("icons", &icons_param);
                            Ok(url.into())
                        });
                    (set_prefix.as_str(), chunk, res)
                }));
            }
        }
        for handle in handles {
            let Ok((set_prefix, chunk, res)) = handle.join() else {
                continue;
            };
            match res {
                Ok((_h, set)) => {
                    for name in chunk {
                        if let Some(svg) = build_icon_svg(&set, name) {
                            fetched_map.insert(format!("{set_prefix}:{name}"), svg);
                        }
                    }
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
    });

    let items: Vec<OnlineIconItem> = ordered_ids
        .into_iter()
        .filter_map(|id| {
            fetched_map
                .remove(&id)
                .map(|svg| OnlineIconItem { id, svg })
        })
        .collect();

    if items.is_empty()
        && let Some(err) = first_err
    {
        return Err(err);
    }

    if let Ok(mut guard) = cache().lock() {
        if guard.len() >= MAX_CACHE_ENTRIES {
            guard.clear();
        }
        guard.insert(cache_key, items.clone());
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_prefixes_preserving_order_and_deduplicating() {
        let ids = vec![
            "mdi:home".to_owned(),
            "lucide:sparkles".to_owned(),
            "mdi:translate".to_owned(),
            "mdi:home".to_owned(),
            "invalid".to_owned(),
        ];
        let grouped = group_by_prefix(&ids);
        assert_eq!(
            grouped,
            vec![
                (
                    "mdi".to_owned(),
                    vec!["home".to_owned(), "translate".to_owned()]
                ),
                ("lucide".to_owned(), vec!["sparkles".to_owned()]),
            ]
        );
    }

    #[test]
    fn builds_svg_with_inherited_dimensions_alias_and_transforms() {
        let json = r#"{
            "width": 24,
            "height": 24,
            "icons": {
                "arrow": { "body": "<path d=\"M5 12h14\"/>" },
                "custom": {
                    "body": "<path fill=\"currentColor\" d=\"M0 0h10\"/>",
                    "left": 2,
                    "top": 4,
                    "width": 16,
                    "height": 12
                }
            },
            "aliases": {
                "arrow-left": { "parent": "arrow", "hFlip": true },
                "arrow-down": { "parent": "arrow", "rotate": 1 }
            }
        }"#;
        let set: IconifySetResponse = serde_json::from_str(json).unwrap();

        let base = build_icon_svg(&set, "arrow").expect("base arrow");
        assert!(base.contains("viewBox=\"0 0 24 24\""));
        assert!(base.contains("fill=\"currentColor\""));

        let custom = build_icon_svg(&set, "custom").expect("custom dims");
        assert!(custom.contains("viewBox=\"2 4 16 12\""));
        assert!(!custom.contains(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"2 4 16 12\" fill=\"currentColor\">"
        ));

        let flipped = build_icon_svg(&set, "arrow-left").expect("flipped alias");
        assert!(flipped.contains("translate(24 0) scale(-1 1)"));

        let rotated = build_icon_svg(&set, "arrow-down").expect("rotated alias");
        assert!(rotated.contains("rotate(90 12 12)"));
    }

    #[test]
    fn rejects_unsafe_or_oversized_iconify_bodies() {
        let unsafe_set: IconifySetResponse = serde_json::from_str(
            r#"{"icons":{"bad":{"body":"<script>alert(1)</script><path d=\"M0 0h1\"/>"}}}"#,
        )
        .unwrap();
        assert!(build_icon_svg(&unsafe_set, "bad").is_none());

        let big_d = "M0 0 ".repeat(1000);
        let big_set: IconifySetResponse = serde_json::from_str(&format!(
            r#"{{"icons":{{"big":{{"body":"<path d=\"{big_d}\"/>"}}}}}}"#
        ))
        .unwrap();
        assert!(build_icon_svg(&big_set, "big").is_none());
    }

    #[test]
    fn builds_svg_with_fractional_viewbox_and_signed_rotate() {
        let json = r#"{
            "icons": {
                "frac": {
                    "body": "<path d=\"M0 0h1\"/>",
                    "left": -0.5,
                    "top": 0.25,
                    "width": 25.5,
                    "height": 24,
                    "rotate": -1
                }
            }
        }"#;
        let set: IconifySetResponse = serde_json::from_str(json).unwrap();
        let svg = build_icon_svg(&set, "frac").expect("fractional svg");
        assert!(svg.contains("viewBox=\"-0.5 0.25 25.5 24\""));
        assert!(svg.contains("rotate(270 12.25 12.25)"));
    }

    #[test]
    fn parses_and_formats_iconify_ids_safely() {
        assert_eq!(
            parse_iconify_id(Some("iconify:Lucide:Sparkles")),
            Some(("lucide".to_owned(), "sparkles".to_owned()))
        );
        assert_eq!(
            parse_iconify_id(Some("  ICONIFY:simple-icons:deep_l  ")),
            Some(("simple-icons".to_owned(), "deep_l".to_owned()))
        );
        assert_eq!(parse_iconify_id(Some("lucide:sparkles")), None);
        assert_eq!(parse_iconify_id(Some("iconify:../etc:passwd")), None);
        assert_eq!(parse_iconify_id(Some("iconify:onlyone")), None);
        assert_eq!(parse_iconify_id(Some("iconify:a:b:c")), None);
        assert_eq!(parse_iconify_id(Some("sparkles")), None);

        assert_eq!(
            format_iconify_value("Lucide:Sparkles"),
            Some("iconify:lucide:sparkles".to_owned())
        );
        assert_eq!(
            format_iconify_value("iconify:mdi:home"),
            Some("iconify:mdi:home".to_owned())
        );
        assert_eq!(format_iconify_value("bad/../id"), None);
    }

    #[test]
    fn disk_cache_round_trips_valid_svg() {
        let dir = tempfile::tempdir().unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M5 12h14"/></svg>"#;
        let stored = store_cached_svg_in(Some(dir.path()), "lucide", "sparkles", svg)
            .expect("store cached svg");
        assert_eq!(stored, svg);
        let loaded = load_cached_svg_in(dir.path(), "lucide", "sparkles").expect("load cached svg");
        assert_eq!(loaded, svg);
        assert!(load_cached_svg_in(dir.path(), "..", "sparkles").is_none());
        assert!(load_cached_svg_in(dir.path(), "lucide", "missing").is_none());
    }

    #[test]
    fn ordered_hosts_puts_preferred_first_without_duplicates() {
        assert_eq!(
            ordered_hosts(Some("https://api.simplesvg.com")),
            vec!["https://api.simplesvg.com", "https://api.iconify.design"]
        );
        assert_eq!(
            ordered_hosts(Some("https://unknown.example")),
            vec!["https://api.iconify.design", "https://api.simplesvg.com"]
        );
        assert_eq!(
            ordered_hosts(None),
            vec!["https://api.iconify.design", "https://api.simplesvg.com"]
        );
    }

    #[test]
    fn negative_cache_records_miss_then_upgrades_on_store() {
        let prefix = "lucide";
        let name = format!("missing-unit-test-{}", std::process::id());
        let key = cache_key_pair(prefix, &name);
        if let Some(dir) = icon_cache_dir() {
            let _ = std::fs::remove_file(cache_file_path_in(&dir, prefix, &name));
        }
        resolved_svgs().lock().unwrap().remove(&key);

        assert!(get_cached_svg(prefix, &name).is_none());
        assert_eq!(
            resolved_svgs().lock().unwrap().get(&key),
            Some(&None),
            "missing icon should be negative-cached as None"
        );
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M0 0h24v24H0z"/></svg>"#;
        store_cached_svg(prefix, &name, svg);
        assert!(
            get_cached_svg(prefix, &name).is_some(),
            "storing an icon should overwrite prior negative cache entry"
        );

        resolved_svgs().lock().unwrap().remove(&key);
        if let Some(dir) = icon_cache_dir() {
            let _ = std::fs::remove_file(cache_file_path_in(&dir, prefix, &name));
        }
    }

    #[test]
    fn iconify_parsing_handles_multibyte_utf8_without_panicking() {
        assert_eq!(parse_iconify_id(Some("text:AI翻译")), None);
        assert_eq!(parse_iconify_id(Some("中文翻译")), None);
        assert_eq!(format_iconify_value("text:AI翻译"), None);
        assert_eq!(
            parse_iconify_id(Some("iconify:lucide:sparkles")),
            Some(("lucide".to_owned(), "sparkles".to_owned()))
        );
        assert_eq!(
            format_iconify_value("lucide:sparkles"),
            Some("iconify:lucide:sparkles".to_owned())
        );
    }

    #[test]
    #[ignore = "requires live network access to api.iconify.design"]
    fn live_iconify_search_fetches_valid_svgs() {
        let items = search_icons("translate", "", 12).expect("iconify search");
        assert!(
            !items.is_empty(),
            "expected non-empty Iconify search results"
        );
        for item in &items {
            assert!(item.id.contains(':'));
            assert!(item.svg.starts_with("<svg"));
        }
        println!(
            "Fetched {} Iconify icons, sample: {:?}",
            items.len(),
            items.iter().take(4).map(|i| &i.id).collect::<Vec<_>>()
        );
    }
}
