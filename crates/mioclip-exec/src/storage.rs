//! Per-extension machine-local KV state cache (`mioclip.storage`), isolated under
//! `<config_dir>/local/storage/` so temporary tokens/caches never pollute cloud sync.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum serialized JSON size per extension storage file (256 KiB).
pub const MAX_STORAGE_BYTES: usize = 256 * 1024;
/// Maximum number of keys per extension storage file.
pub const MAX_STORAGE_KEYS: usize = 256;
/// Maximum total disk usage allowed inside a single extension's `dataDir` (4 GiB).
pub const MAX_DATA_DIR_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredEntry {
    v: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exp: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSecretEntry {
    v: String,
}

fn secret_scope_tag(ext_id: &str) -> String {
    format!("mioclip.ext.secret:{}", sanitize_id(ext_id))
}

fn secret_account_tag(ext_id: &str, key: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in key.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{}:{hash:016x}", sanitize_id(ext_id))
}

fn restrict_file_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

fn lock_for_path(path: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let table = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = table.lock().unwrap_or_else(|e| e.into_inner());
    let base = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
            normalize_path_for_compare(parent).join(name)
        }
        _ => normalize_path_for_compare(path),
    };
    #[cfg(windows)]
    let key = PathBuf::from(base.to_string_lossy().to_ascii_lowercase());
    #[cfg(not(windows))]
    let key = base;
    Arc::clone(guard.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))))
}

fn rename_replacing(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        for delay_ms in [2_u64, 5, 10, 20, 40] {
            match std::fs::rename(tmp, dst) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
                Err(e) => return Err(e),
            }
        }
    }
    std::fs::rename(tmp, dst)
}

fn unique_tmp_path(path: &Path, fallback_name: &str) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(fallback_name);
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{file_name}.tmp-{}-{seq}", std::process::id()))
}

pub(crate) fn sanitize_id(id: &str) -> String {
    let trimmed = id.trim();
    let mut modified = trimmed.is_empty();
    let mut out = String::with_capacity(trimmed.len() + 18);
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
        } else {
            out.push('_');
            modified = true;
        }
    }
    if out.contains("..") {
        out = out.replace("..", "_");
        modified = true;
    }
    if out.is_empty() || out == "." || out == ".." {
        out = "default".to_owned();
        modified = true;
    }
    if modified {
        let mut hash: u64 = 0xcbf29ce484222325;
        for b in trimmed.as_bytes() {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        out.push('-');
        out.push_str(&format!("{hash:016x}"));
    }
    out
}

/// Validates that `ext_id` maps strictly to a single normal child directory under `base`
/// before performing any destructive recursive removal.
pub(crate) fn safe_child_dir(base: &Path, ext_id: &str) -> Result<PathBuf, String> {
    use std::path::Component;
    let seg = sanitize_id(ext_id);
    if seg.is_empty() || seg == "." || seg == ".." {
        return Err("invalid extension directory segment".into());
    }
    let mut comps = Path::new(&seg).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => return Err("extension directory segment must be a single path component".into()),
    }
    let target = base.join(&seg);
    if target.parent() != Some(base) || target == base {
        return Err("extension directory escapes storage root".into());
    }
    Ok(target)
}

/// Returns the unique machine-local data directory path for `ext_id`.
pub fn extension_data_dir(base_dir: &Path, ext_id: &str) -> PathBuf {
    base_dir.join(sanitize_id(ext_id))
}

/// Returns the unique machine-local regenerable cache directory path for `ext_id`.
pub fn extension_cache_dir(base_dir: &Path, ext_id: &str) -> PathBuf {
    base_dir.join(sanitize_id(ext_id))
}

/// Returns total machine-local bytes used by `ext_id` inside `cacheDir`.
pub fn extension_cache_bytes(cache_base: &Path, ext_id: &str) -> u64 {
    dir_size_bytes(&extension_cache_dir(cache_base, ext_id))
}

/// Removes an extension's machine-local regenerable `cacheDir`, preserving user files
/// in `dataDir` and KV entries in `storage`. Returns total bytes reclaimed.
pub fn clear_extension_cache(cache_base: &Path, ext_id: &str) -> Result<u64, String> {
    let cache_dir = safe_child_dir(cache_base, ext_id)?;
    let before = dir_size_bytes(&cache_dir);
    match std::fs::remove_dir_all(&cache_dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("failed to remove extension cache directory: {e}")),
    }
    Ok(before)
}

/// Computes the total size in bytes of all regular files under `dir`,
/// skipping symlinks and ignoring missing or unreadable entries.
pub fn dir_size_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file()
                && let Ok(meta) = entry.metadata()
            {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

/// Returns total machine-local bytes used by `ext_id` (`dataDir` + local KV storage file).
pub fn extension_local_bytes(data_base: &Path, storage_base: &Path, ext_id: &str) -> u64 {
    let data_bytes = dir_size_bytes(&extension_data_dir(data_base, ext_id));
    let kv_bytes = std::fs::metadata(storage_file(storage_base, ext_id))
        .ok()
        .filter(|m| m.is_file())
        .map_or(0, |m| m.len());
    data_bytes.saturating_add(kv_bytes)
}

/// Removes an extension's machine-local `dataDir` and local KV storage file,
/// returning the total bytes reclaimed.
pub fn clear_extension_local_data(
    data_base: &Path,
    storage_base: &Path,
    ext_id: &str,
) -> Result<u64, String> {
    let data_dir = safe_child_dir(data_base, ext_id)?;
    let before = extension_local_bytes(data_base, storage_base, ext_id);
    match std::fs::remove_dir_all(&data_dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("failed to remove extension data directory: {e}")),
    }
    clear(storage_base, ext_id)?;
    Ok(before)
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.as_os_str().to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

pub(crate) fn normalize_path_for_compare(path: &Path) -> PathBuf {
    use std::path::Component;

    // Fast path for existing targets: always defer to OS resolution first.
    if let Ok(canon) = std::fs::canonicalize(path) {
        return strip_verbatim_prefix(&canon);
    }

    // Build an absolute path WITHOUT lexically collapsing `..` so symlinks
    // are canonicalized before any subsequent `..` pops them.
    let abs = {
        #[cfg(windows)]
        {
            let mut it = path.components();
            let first = it.next();
            let second = it.next();
            if let Some(Component::Prefix(prefix)) = first
                && !matches!(second, Some(Component::RootDir))
            {
                let drive_dot = format!("{}.", prefix.as_os_str().to_string_lossy());
                let mut base = std::path::absolute(Path::new(&drive_dot))
                    .unwrap_or_else(|_| PathBuf::from(prefix.as_os_str()));
                if let Some(sec) = second {
                    base.push(sec.as_os_str());
                }
                for rest in it {
                    base.push(rest.as_os_str());
                }
                strip_verbatim_prefix(&base)
            } else if path.is_absolute() {
                strip_verbatim_prefix(path)
            } else if let Ok(cwd) = std::env::current_dir() {
                strip_verbatim_prefix(&cwd.join(path))
            } else {
                strip_verbatim_prefix(path)
            }
        }
        #[cfg(not(windows))]
        {
            if path.is_absolute() {
                strip_verbatim_prefix(path)
            } else if let Ok(cwd) = std::env::current_dir() {
                strip_verbatim_prefix(&cwd.join(path))
            } else {
                strip_verbatim_prefix(path)
            }
        }
    };

    // Walk components left-to-right, canonicalizing every existing prefix
    // before evaluating any subsequent `..`.
    let mut cur = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => {
                cur.push(comp.as_os_str());
            }
            Component::CurDir => {}
            Component::Normal(seg) => {
                #[cfg(windows)]
                {
                    let candidate = cur.join(seg);
                    if std::fs::symlink_metadata(&candidate).is_err() {
                        let lossy = seg.to_string_lossy();
                        let trimmed = lossy.trim_end_matches(['.', ' ']);
                        if !trimmed.is_empty() && trimmed.len() != lossy.len() {
                            cur.push(trimmed);
                        } else {
                            cur.push(seg);
                        }
                    } else {
                        cur = candidate;
                    }
                }
                #[cfg(not(windows))]
                {
                    cur.push(seg);
                }
                if let Ok(canon) = std::fs::canonicalize(&cur) {
                    cur = strip_verbatim_prefix(&canon);
                }
            }
            Component::ParentDir => {
                cur.pop();
            }
        }
    }
    strip_verbatim_prefix(&cur)
}

/// Returns `true` when `path` resolves inside `dir` (component-wise, preventing
/// `..` escapes and sibling prefix matches like `ext_a2` vs `ext_a`).
pub(crate) fn path_is_inside_dir(path: &Path, dir: &Path) -> bool {
    let norm_path = normalize_path_for_compare(path);
    let norm_dir = normalize_path_for_compare(dir);

    let mut p_it = norm_path.components();
    for d_comp in norm_dir.components() {
        let Some(p_comp) = p_it.next() else {
            return false;
        };
        #[cfg(windows)]
        let same = p_comp
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&d_comp.as_os_str().to_string_lossy());
        #[cfg(not(windows))]
        let same = p_comp == d_comp;
        if !same {
            return false;
        }
    }
    true
}

fn storage_file(dir: &Path, ext_id: &str) -> PathBuf {
    dir.join(format!("{}.json", sanitize_id(ext_id)))
}

fn quarantine_corrupt_file(path: &Path, kind: &str) {
    let ts = now_unix_secs();
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("storage.json");
    let aside = path.with_file_name(format!("{file_name}.corrupt-{ts}-{seq}"));
    match std::fs::rename(path, &aside) {
        Ok(()) => tracing::warn!(
            kind,
            path = %path.display(),
            aside = %aside.display(),
            "quarantined corrupt storage file"
        ),
        Err(e) => tracing::warn!(
            kind,
            path = %path.display(),
            error = %e,
            "failed to quarantine corrupt storage file"
        ),
    }
}

fn load_map(path: &Path, now: u64) -> Result<(BTreeMap<String, StoredEntry>, bool), String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((BTreeMap::new(), false)),
        Err(e) => return Err(format!("failed to read storage file: {e}")),
    };
    let mut map = match serde_json::from_str::<BTreeMap<String, StoredEntry>>(&raw) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "corrupt storage JSON; recovering with empty map");
            quarantine_corrupt_file(path, "storage");
            return Ok((BTreeMap::new(), false));
        }
    };
    let before = map.len();
    map.retain(|_, entry| entry.exp.is_none_or(|e| e > now));
    let pruned = map.len() != before;
    Ok((map, pruned))
}

fn save_map(path: &Path, map: &BTreeMap<String, StoredEntry>) -> Result<(), String> {
    if map.is_empty() {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("failed to delete empty storage file: {e}")),
        };
    }
    if map.len() > MAX_STORAGE_KEYS {
        return Err(format!(
            "storage exceeds maximum of {MAX_STORAGE_KEYS} keys"
        ));
    }
    let bytes = serde_json::to_vec(map).map_err(|e| format!("failed to encode storage: {e}"))?;
    if bytes.len() > MAX_STORAGE_BYTES {
        return Err(format!(
            "storage exceeds {MAX_STORAGE_BYTES} bytes limit ({} bytes)",
            bytes.len()
        ));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create storage directory: {e}"))?;
    }
    let tmp = unique_tmp_path(path, "storage");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("failed to write storage temp file: {e}"))?;
    if let Err(e) = rename_replacing(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("failed to commit storage file: {e}"));
    }
    Ok(())
}

/// Returns the stored JSON value for `key`, or `Value::Null` when absent or expired.
pub fn get(dir: &Path, ext_id: &str, key: &str) -> Result<Value, String> {
    if key.is_empty() {
        return Err("storage key must not be empty".into());
    }
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_unix_secs();
    let (map, _) = load_map(&path, now)?;
    Ok(map.get(key).map(|e| e.v.clone()).unwrap_or(Value::Null))
}

/// Returns all live stored entries for `ext_id` as a JSON object map.
pub fn get_all(dir: &Path, ext_id: &str) -> Result<serde_json::Map<String, Value>, String> {
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_unix_secs();
    let (map, _) = load_map(&path, now)?;
    let mut out = serde_json::Map::with_capacity(map.len());
    for (k, entry) in map {
        out.insert(k, entry.v);
    }
    Ok(out)
}

/// Returns all live stored keys for `ext_id` in sorted order.
pub fn keys(dir: &Path, ext_id: &str) -> Result<Vec<String>, String> {
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_unix_secs();
    let (map, _) = load_map(&path, now)?;
    Ok(map.into_keys().collect())
}

/// Stores `value` under `key` with an optional relative TTL in seconds.
pub fn set(
    dir: &Path,
    ext_id: &str,
    key: &str,
    value: Value,
    ttl_secs: Option<u64>,
) -> Result<(), String> {
    if key.is_empty() {
        return Err("storage key must not be empty".into());
    }
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_unix_secs();
    let (mut map, _) = load_map(&path, now)?;
    let exp = ttl_secs.map(|s| now.saturating_add(s));
    if ttl_secs == Some(0) {
        map.remove(key);
    } else {
        map.insert(key.to_string(), StoredEntry { v: value, exp });
    }
    save_map(&path, &map)
}

/// Atomically stores multiple key-value entries in a single write.
pub fn set_many(
    dir: &Path,
    ext_id: &str,
    entries: &serde_json::Map<String, Value>,
    ttl_secs: Option<u64>,
) -> Result<(), String> {
    for k in entries.keys() {
        if k.is_empty() {
            return Err("storage key must not be empty".into());
        }
    }
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_unix_secs();
    let (mut map, pruned) = load_map(&path, now)?;
    let exp = ttl_secs.map(|s| now.saturating_add(s));
    for (k, v) in entries {
        if ttl_secs == Some(0) {
            map.remove(k);
        } else {
            map.insert(k.clone(), StoredEntry { v: v.clone(), exp });
        }
    }
    if !entries.is_empty() || pruned {
        save_map(&path, &map)?;
    }
    Ok(())
}

/// Removes `key`, returning `true` if a live entry was removed.
pub fn remove(dir: &Path, ext_id: &str, key: &str) -> Result<bool, String> {
    if key.is_empty() {
        return Err("storage key must not be empty".into());
    }
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let now = now_unix_secs();
    let (mut map, pruned) = load_map(&path, now)?;
    let removed = map.remove(key).is_some();
    if removed || pruned {
        save_map(&path, &map)?;
    }
    Ok(removed)
}

/// Clears all entries for `ext_id`.
pub fn clear(dir: &Path, ext_id: &str) -> Result<(), String> {
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("failed to clear storage: {e}")),
    }
}

fn load_secret_map(path: &Path) -> Result<BTreeMap<String, StoredSecretEntry>, String> {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("failed to read secret storage file: {e}")),
    };
    match serde_json::from_str::<BTreeMap<String, StoredSecretEntry>>(&raw) {
        Ok(m) => Ok(m),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "corrupt secret storage JSON; recovering with empty map");
            quarantine_corrupt_file(path, "secret_storage");
            Ok(BTreeMap::new())
        }
    }
}

fn save_secret_map(path: &Path, map: &BTreeMap<String, StoredSecretEntry>) -> Result<(), String> {
    if map.is_empty() {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("failed to delete empty secret storage file: {e}")),
        };
    }
    if map.len() > MAX_STORAGE_KEYS {
        return Err(format!(
            "secret storage exceeds maximum of {MAX_STORAGE_KEYS} keys"
        ));
    }
    let bytes =
        serde_json::to_vec(map).map_err(|e| format!("failed to encode secret storage: {e}"))?;
    if bytes.len() > MAX_STORAGE_BYTES {
        return Err(format!(
            "secret storage exceeds {MAX_STORAGE_BYTES} bytes limit ({} bytes)",
            bytes.len()
        ));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create secret storage directory: {e}"))?;
    }
    let tmp = unique_tmp_path(path, "secret_storage");
    std::fs::write(&tmp, &bytes)
        .map_err(|e| format!("failed to write secret storage temp file: {e}"))?;
    restrict_file_permissions(&tmp);
    if let Err(e) = rename_replacing(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("failed to commit secret storage file: {e}"));
    }
    restrict_file_permissions(path);
    Ok(())
}

fn decrypt_secret_entry(scope: &str, entry: &StoredSecretEntry) -> Option<Value> {
    let plain = mioclip_core::secret::unprotect_scoped_secret(scope, &entry.v)?;
    serde_json::from_str::<Value>(&plain).ok()
}

/// Returns the decrypted JSON value for `key` under `ext_id`, or `Value::Null`
/// when absent or when decryption/scope verification fails.
pub fn secret_get(dir: &Path, ext_id: &str, key: &str) -> Result<Value, String> {
    if key.is_empty() {
        return Err("storage key must not be empty".into());
    }
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let map = load_secret_map(&path)?;
    let scope = secret_scope_tag(ext_id);
    Ok(map
        .get(key)
        .and_then(|e| decrypt_secret_entry(&scope, e))
        .unwrap_or(Value::Null))
}

/// Returns all decryptable secret entries for `ext_id` as a JSON object map.
pub fn secret_get_all(dir: &Path, ext_id: &str) -> Result<serde_json::Map<String, Value>, String> {
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let map = load_secret_map(&path)?;
    let scope = secret_scope_tag(ext_id);
    let mut out = serde_json::Map::with_capacity(map.len());
    for (k, entry) in map {
        if let Some(val) = decrypt_secret_entry(&scope, &entry) {
            out.insert(k, val);
        }
    }
    Ok(out)
}

/// Returns all decryptable secret keys for `ext_id` in sorted order.
pub fn secret_keys(dir: &Path, ext_id: &str) -> Result<Vec<String>, String> {
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let map = load_secret_map(&path)?;
    let scope = secret_scope_tag(ext_id);
    Ok(map
        .into_iter()
        .filter(|(_, e)| decrypt_secret_entry(&scope, e).is_some())
        .map(|(k, _)| k)
        .collect())
}

/// Encrypts and stores `value` under `key`, cryptographically bound to `ext_id`.
pub fn secret_set(dir: &Path, ext_id: &str, key: &str, value: Value) -> Result<(), String> {
    if key.is_empty() {
        return Err("storage key must not be empty".into());
    }
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut map = load_secret_map(&path)?;
    let scope = secret_scope_tag(ext_id);
    let account = secret_account_tag(ext_id, key);
    let plain =
        serde_json::to_string(&value).map_err(|e| format!("failed to encode secret value: {e}"))?;
    let protected = mioclip_core::secret::protect_scoped_secret(&scope, &account, &plain)?;
    map.insert(key.to_string(), StoredSecretEntry { v: protected });
    save_secret_map(&path, &map)
}

/// Atomically encrypts and stores multiple secret entries bound to `ext_id`.
pub fn secret_set_many(
    dir: &Path,
    ext_id: &str,
    entries: &serde_json::Map<String, Value>,
) -> Result<(), String> {
    for k in entries.keys() {
        if k.is_empty() {
            return Err("storage key must not be empty".into());
        }
    }
    if entries.is_empty() {
        return Ok(());
    }
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut map = load_secret_map(&path)?;
    let scope = secret_scope_tag(ext_id);
    for (k, v) in entries {
        let account = secret_account_tag(ext_id, k);
        let plain =
            serde_json::to_string(v).map_err(|e| format!("failed to encode secret value: {e}"))?;
        let protected = mioclip_core::secret::protect_scoped_secret(&scope, &account, &plain)?;
        map.insert(k.clone(), StoredSecretEntry { v: protected });
    }
    save_secret_map(&path, &map)
}

/// Removes secret `key` for `ext_id`, returning `true` if an entry was removed.
pub fn secret_remove(dir: &Path, ext_id: &str, key: &str) -> Result<bool, String> {
    if key.is_empty() {
        return Err("storage key must not be empty".into());
    }
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut map = load_secret_map(&path)?;
    let scope = secret_scope_tag(ext_id);
    let removed = if let Some(entry) = map.remove(key) {
        let _ = mioclip_core::secret::delete_scoped_secret(&scope, &entry.v);
        true
    } else {
        false
    };
    if removed {
        save_secret_map(&path, &map)?;
    }
    Ok(removed)
}

/// Clears all secret entries for `ext_id`.
pub fn secret_clear(dir: &Path, ext_id: &str) -> Result<(), String> {
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let scope = secret_scope_tag(ext_id);
    if let Ok(map) = load_secret_map(&path) {
        for entry in map.values() {
            let _ = mioclip_core::secret::delete_scoped_secret(&scope, &entry.v);
        }
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("failed to clear secret storage: {e}")),
    }
}

fn validate_secret_ext_id(ext_id: &str) -> Result<(), String> {
    if ext_id.trim().is_empty()
        || ext_id.len() > 256
        || ext_id.contains('/')
        || ext_id.contains('\\')
        || ext_id.contains("..")
    {
        return Err(format!("invalid secret storage extension id: {ext_id}"));
    }
    Ok(())
}

fn collect_secret_storage_stems(dir: &Path) -> Result<Vec<String>, String> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("failed to read secret storage directory: {e}"))?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.file_name());
    let mut stems = Vec::new();
    for entry in entries {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Some(stem) = name.strip_suffix(".json") else {
            continue;
        };
        if sanitize_id(stem) != stem {
            continue;
        }
        stems.push(stem.to_owned());
    }
    Ok(stems)
}

/// Atomically replaces all secret entries for `ext_id`, encrypting each entry bound
/// to `ext_id` and removing obsolete keyring entries only after the file commit succeeds.
pub fn secret_replace_all(
    dir: &Path,
    ext_id: &str,
    entries: &serde_json::Map<String, Value>,
) -> Result<(), String> {
    validate_secret_ext_id(ext_id)?;
    if entries.len() > MAX_STORAGE_KEYS {
        return Err(format!(
            "secret storage exceeds maximum of {MAX_STORAGE_KEYS} keys"
        ));
    }
    for k in entries.keys() {
        if k.is_empty() {
            return Err("storage key must not be empty".into());
        }
    }
    if entries.is_empty() {
        return secret_clear(dir, ext_id);
    }
    let path = storage_file(dir, ext_id);
    let lock = lock_for_path(&path);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let old_map = load_secret_map(&path).unwrap_or_default();
    let scope = secret_scope_tag(ext_id);
    let mut new_map = BTreeMap::new();
    for (k, v) in entries {
        let account = secret_account_tag(ext_id, k);
        let plain =
            serde_json::to_string(v).map_err(|e| format!("failed to encode secret value: {e}"))?;
        let protected = mioclip_core::secret::protect_scoped_secret(&scope, &account, &plain)?;
        new_map.insert(k.clone(), StoredSecretEntry { v: protected });
    }
    save_secret_map(&path, &new_map)?;
    for (old_k, old_entry) in old_map {
        if !new_map.contains_key(&old_k) {
            let _ = mioclip_core::secret::delete_scoped_secret(&scope, &old_entry.v);
        }
    }
    Ok(())
}

/// Exports all decryptable per-extension secret storage entries keyed by sanitized extension stem.
pub fn export_all_secret_storage(
    dir: &Path,
) -> Result<BTreeMap<String, serde_json::Map<String, Value>>, String> {
    let stems = collect_secret_storage_stems(dir)?;
    let mut out = BTreeMap::new();
    for stem in stems {
        let map = secret_get_all(dir, &stem)?;
        if !map.is_empty() {
            out.insert(stem, map);
        }
    }
    Ok(out)
}

/// Replaces all per-extension secret storage files in `dir` with `incoming`,
/// encrypting values on disk and clearing any previously stored extensions omitted from `incoming`.
pub fn replace_all_secret_storage(
    dir: &Path,
    incoming: &BTreeMap<String, serde_json::Map<String, Value>>,
) -> Result<(), String> {
    for (ext_id, entries) in incoming {
        validate_secret_ext_id(ext_id)?;
        if entries.len() > MAX_STORAGE_KEYS {
            return Err(format!(
                "secret storage exceeds maximum of {MAX_STORAGE_KEYS} keys"
            ));
        }
        for k in entries.keys() {
            if k.is_empty() {
                return Err("storage key must not be empty".into());
            }
        }
    }
    let existing_stems = collect_secret_storage_stems(dir)?;
    let mut written_stems = std::collections::HashSet::new();
    for (ext_id, entries) in incoming {
        if entries.is_empty() {
            continue;
        }
        secret_replace_all(dir, ext_id, entries)?;
        written_stems.insert(sanitize_id(ext_id));
    }
    for old_stem in existing_stems {
        if !written_stems.contains(&old_stem) {
            secret_clear(dir, &old_stem)?;
        }
    }
    if written_stems.is_empty() && dir.is_dir() {
        let _ = std::fs::remove_dir(dir);
    }
    Ok(())
}

/// Removes all persisted per-extension storage directories and files
/// (`dataDir`, local KV `storage`, OS-encrypted `secret_storage`, and `sync_storage`)
/// when an extension is permanently uninstalled.
pub fn purge_extension_storage(
    data_base: Option<&Path>,
    cache_base: Option<&Path>,
    storage_base: Option<&Path>,
    secret_base: Option<&Path>,
    sync_base: Option<&Path>,
    ext_id: &str,
) {
    if let Some(base) = data_base {
        match safe_child_dir(base, ext_id) {
            Ok(dir) => {
                if let Err(e) = std::fs::remove_dir_all(&dir)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::warn!(ext_id, error = %e, "failed to remove extension dataDir on uninstall");
                }
            }
            Err(e) => tracing::warn!(ext_id, error = %e, "refusing to remove unsafe dataDir"),
        }
    }
    if let Some(base) = cache_base {
        match safe_child_dir(base, ext_id) {
            Ok(dir) => {
                if let Err(e) = std::fs::remove_dir_all(&dir)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::warn!(ext_id, error = %e, "failed to remove extension cacheDir on uninstall");
                }
            }
            Err(e) => tracing::warn!(ext_id, error = %e, "refusing to remove unsafe cacheDir"),
        }
    }
    if let Some(base) = storage_base
        && let Err(e) = clear(base, ext_id)
    {
        tracing::warn!(ext_id, error = %e, "failed to clear local storage on uninstall");
    }
    if let Some(base) = secret_base
        && let Err(e) = secret_clear(base, ext_id)
    {
        tracing::warn!(ext_id, error = %e, "failed to clear secret storage on uninstall");
    }
    if let Some(base) = sync_base
        && let Err(e) = clear(base, ext_id)
    {
        tracing::warn!(ext_id, error = %e, "failed to clear sync storage on uninstall");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_isolation_ttl_and_limits() {
        let dir = std::env::temp_dir().join(format!("mioclip_storage_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(get(&dir, "ext.a", "tok").unwrap(), Value::Null);
        set(
            &dir,
            "ext.a",
            "tok",
            serde_json::json!({ "v": "abc" }),
            Some(60),
        )
        .unwrap();
        assert_eq!(
            get(&dir, "ext.a", "tok").unwrap(),
            serde_json::json!({ "v": "abc" })
        );
        // Isolated from other extension IDs
        assert_eq!(get(&dir, "ext.b", "tok").unwrap(), Value::Null);

        // Expired entry written directly is pruned on read
        let exp_path = storage_file(&dir, "ext.a");
        std::fs::write(
            &exp_path,
            serde_json::json!({ "old": { "v": 1, "exp": 1 }, "keep": { "v": 2 } }).to_string(),
        )
        .unwrap();
        assert_eq!(get(&dir, "ext.a", "old").unwrap(), Value::Null);
        assert_eq!(get(&dir, "ext.a", "keep").unwrap(), serde_json::json!(2));

        assert!(remove(&dir, "ext.a", "keep").unwrap());
        assert!(!exp_path.exists());

        set(&dir, "ext.a", "k1", serde_json::json!("v1"), None).unwrap();
        clear(&dir, "ext.a").unwrap();
        assert_eq!(get(&dir, "ext.a", "k1").unwrap(), Value::Null);

        // Key / size limits enforced
        let huge = serde_json::json!("x".repeat(MAX_STORAGE_BYTES + 1));
        assert!(set(&dir, "ext.a", "huge", huge, None).is_err());

        for i in 0..MAX_STORAGE_KEYS {
            set(
                &dir,
                "ext.cap",
                &format!("k{i}"),
                serde_json::json!(i),
                None,
            )
            .unwrap();
        }
        assert!(set(&dir, "ext.cap", "overflow", serde_json::json!(1), None).is_err());

        // Batch set_many, get_all, and keys with nested JSON structures
        let mut batch = serde_json::Map::new();
        batch.insert(
            "prefs".into(),
            serde_json::json!({ "lang": "zh-CN", "engines": ["google", "youdao"] }),
        );
        batch.insert(
            "vocab".into(),
            serde_json::json!([{ "word": "ephemeral", "tags": ["GRE"] }]),
        );
        set_many(&dir, "ext.batch", &batch, None).unwrap();
        assert_eq!(
            keys(&dir, "ext.batch").unwrap(),
            vec!["prefs".to_string(), "vocab".to_string()]
        );
        let all = get_all(&dir, "ext.batch").unwrap();
        assert_eq!(all.get("prefs"), batch.get("prefs"));
        assert_eq!(all.get("vocab"), batch.get("vocab"));

        let mut bad_batch = serde_json::Map::new();
        bad_batch.insert("".into(), serde_json::json!(1));
        assert!(set_many(&dir, "ext.batch", &bad_batch, None).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dir_size_clear_and_containment_helpers() {
        let root = std::env::temp_dir().join(format!("mioclip_storage_dir_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_base = root.join("data");
        let kv_base = root.join("storage");
        let ext_dir = extension_data_dir(&data_base, "ext.a");
        let nested = ext_dir.join("cache").join("img");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(ext_dir.join("a.bin"), vec![1u8; 10]).unwrap();
        std::fs::write(nested.join("b.bin"), vec![2u8; 25]).unwrap();
        set(&kv_base, "ext.a", "k", serde_json::json!("hello"), None).unwrap();

        assert_eq!(dir_size_bytes(&ext_dir), 35);
        assert_eq!(dir_size_bytes(&root.join("missing")), 0);
        let total = extension_local_bytes(&data_base, &kv_base, "ext.a");
        assert!(total > 35);

        // Containment checks: nested nonexistent paths (including `..`), traversal escapes, sibling prefixes
        assert!(path_is_inside_dir(
            &ext_dir.join("new_sub").join("file.png"),
            &ext_dir
        ));
        assert!(path_is_inside_dir(
            &ext_dir.join("sub").join("x").join("..").join("big.bin"),
            &ext_dir
        ));
        assert!(!path_is_inside_dir(
            &ext_dir.join("..").join("ext.b").join("file.png"),
            &ext_dir
        ));
        assert!(!path_is_inside_dir(
            &extension_data_dir(&data_base, "ext.a2").join("file.png"),
            &ext_dir
        ));
        #[cfg(windows)]
        {
            let secret_dir = root.join("secret_storage");
            let secrets_json = root.join("secrets.json");
            assert!(path_is_inside_dir(
                &secret_dir
                    .with_file_name("secret_storage.")
                    .join("ext.a.json"),
                &secret_dir
            ));
            assert!(path_is_inside_dir(
                &secrets_json.with_file_name("secrets.json."),
                &secrets_json
            ));
            assert!(crate::fs_ops::resolve_path(r"C:\tmp\secrets.json::$DATA").is_err());
            assert!(crate::fs_ops::resolve_path(r"C:\tmp\secrets.json:alt").is_err());
        }

        // Corrupt storage JSON is quarantined instead of permanently bricking extension storage.
        let corrupt_path = storage_file(&kv_base, "ext.corrupt");
        std::fs::write(&corrupt_path, "{broken json").unwrap();
        assert_eq!(get(&kv_base, "ext.corrupt", "k").unwrap(), Value::Null);
        assert!(!corrupt_path.exists());
        set(
            &kv_base,
            "ext.corrupt",
            "k",
            serde_json::json!("recovered"),
            None,
        )
        .unwrap();
        assert_eq!(
            get(&kv_base, "ext.corrupt", "k").unwrap(),
            serde_json::json!("recovered")
        );

        let freed = clear_extension_local_data(&data_base, &kv_base, "ext.a").unwrap();
        assert_eq!(freed, total);
        assert_eq!(extension_local_bytes(&data_base, &kv_base, "ext.a"), 0);
        assert!(!ext_dir.exists());
        assert_eq!(
            clear_extension_local_data(&data_base, &kv_base, "ext.a").unwrap(),
            0
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn secret_storage_encryption_and_cross_extension_isolation() {
        let root = std::env::temp_dir().join(format!("mioclip_secret_st_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_base = root.join("data");
        let kv_base = root.join("storage");
        let secret_base = root.join("secret_storage");

        secret_set(
            &secret_base,
            "ext.a",
            "api",
            serde_json::json!({ "key": "sk-super-secret-123" }),
        )
        .unwrap();
        assert_eq!(
            secret_get(&secret_base, "ext.a", "api").unwrap(),
            serde_json::json!({ "key": "sk-super-secret-123" })
        );
        assert_eq!(
            secret_keys(&secret_base, "ext.a").unwrap(),
            vec!["api".to_string()]
        );
        assert_eq!(
            secret_get(&secret_base, "ext.b", "api").unwrap(),
            Value::Null
        );

        #[cfg(target_os = "windows")]
        {
            let path_a = storage_file(&secret_base, "ext.a");
            let raw_a = std::fs::read_to_string(&path_a).unwrap();
            assert!(!raw_a.contains("sk-super-secret-123"));
            assert!(raw_a.contains(mioclip_core::secret::DPAPI_SCOPED_PREFIX));
            // Cross-copy attack: copying ext.a.json to ext.b.json MUST fail decryption for ext.b.
            let path_b = storage_file(&secret_base, "ext.b");
            std::fs::copy(&path_a, &path_b).unwrap();
            assert_eq!(
                secret_get(&secret_base, "ext.b", "api").unwrap(),
                Value::Null
            );
            assert!(secret_get_all(&secret_base, "ext.b").unwrap().is_empty());
            assert!(secret_keys(&secret_base, "ext.b").unwrap().is_empty());
        }

        // Clearing local cache data MUST NOT remove secret_storage.
        set(&kv_base, "ext.a", "cache", serde_json::json!(1), None).unwrap();
        std::fs::create_dir_all(extension_data_dir(&data_base, "ext.a")).unwrap();
        clear_extension_local_data(&data_base, &kv_base, "ext.a").unwrap();
        assert_eq!(
            secret_get(&secret_base, "ext.a", "api").unwrap(),
            serde_json::json!({ "key": "sk-super-secret-123" })
        );

        assert!(secret_remove(&secret_base, "ext.a", "api").unwrap());
        assert!(!storage_file(&secret_base, "ext.a").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn purge_extension_storage_removes_all_four_buckets_for_target_only() {
        let root = std::env::temp_dir().join(format!("mioclip_purge_ext_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_base = root.join("data");
        let cache_base = root.join("cache");
        let kv_base = root.join("storage");
        let secret_base = root.join("secret_storage");
        let sync_base = root.join("sync_storage");

        for id in ["ext.a", "ext.b"] {
            let d = extension_data_dir(&data_base, id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("notebook.jsonl"), b"user").unwrap();
            let c = extension_cache_dir(&cache_base, id);
            std::fs::create_dir_all(&c).unwrap();
            std::fs::write(c.join("cache.bin"), b"123").unwrap();
            set(&kv_base, id, "k", serde_json::json!(1), None).unwrap();
            #[cfg(target_os = "windows")]
            secret_set(&secret_base, id, "sk", serde_json::json!("sec")).unwrap();
            #[cfg(not(target_os = "windows"))]
            {
                std::fs::create_dir_all(&secret_base).unwrap();
                std::fs::write(
                    storage_file(&secret_base, id),
                    serde_json::json!({ "sk": { "v": "dummy" } }).to_string(),
                )
                .unwrap();
            }
            set(&sync_base, id, "prefs", serde_json::json!(true), None).unwrap();
        }

        purge_extension_storage(
            Some(&data_base),
            Some(&cache_base),
            Some(&kv_base),
            Some(&secret_base),
            Some(&sync_base),
            "ext.a",
        );

        assert!(!extension_data_dir(&data_base, "ext.a").exists());
        assert!(!extension_cache_dir(&cache_base, "ext.a").exists());
        assert_eq!(get(&kv_base, "ext.a", "k").unwrap(), Value::Null);
        assert!(!storage_file(&secret_base, "ext.a").exists());
        assert_eq!(get(&sync_base, "ext.a", "prefs").unwrap(), Value::Null);

        assert!(extension_data_dir(&data_base, "ext.b").exists());
        assert!(extension_cache_dir(&cache_base, "ext.b").exists());
        assert_eq!(get(&kv_base, "ext.b", "k").unwrap(), serde_json::json!(1));
        assert!(storage_file(&secret_base, "ext.b").exists());
        #[cfg(target_os = "windows")]
        assert_eq!(
            secret_get(&secret_base, "ext.b", "sk").unwrap(),
            serde_json::json!("sec")
        );
        assert_eq!(
            get(&sync_base, "ext.b", "prefs").unwrap(),
            serde_json::json!(true)
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sanitize_id_blocks_dot_segments_and_cache_clear_preserves_user_data() {
        let root = std::env::temp_dir().join(format!("mioclip_safe_dir_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_base = root.join("data");
        let cache_base = root.join("cache");
        let kv_base = root.join("storage");
        std::fs::create_dir_all(&data_base).unwrap();
        std::fs::create_dir_all(&cache_base).unwrap();

        for bad in ["", "   ", ".", "..", "../escape"] {
            let child = safe_child_dir(&data_base, bad).unwrap();
            assert_eq!(child.parent(), Some(data_base.as_path()));
            assert_ne!(child, data_base);
        }

        // Clearing cache removes ONLY cacheDir, preserving dataDir user files and KV storage.
        let user_dir = extension_data_dir(&data_base, "ext.study");
        let cache_dir = extension_cache_dir(&cache_base, "ext.study");
        std::fs::create_dir_all(&user_dir).unwrap();
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::write(user_dir.join("notebook.jsonl"), b"{\"word\":\"keep\"}\n").unwrap();
        std::fs::write(cache_dir.join("thumb.png"), vec![1u8; 64]).unwrap();
        set(&kv_base, "ext.study", "pref", serde_json::json!("v"), None).unwrap();

        let reclaimed = clear_extension_cache(&cache_base, "ext.study").unwrap();
        assert_eq!(reclaimed, 64);
        assert!(!cache_dir.exists());
        assert!(user_dir.join("notebook.jsonl").exists());
        assert_eq!(
            get(&kv_base, "ext.study", "pref").unwrap(),
            serde_json::json!("v")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn concurrent_storage_writes_preserve_all_keys() {
        let root = std::env::temp_dir().join(format!("mioclip_conc_kv_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut handles = Vec::new();
        for t in 0..8 {
            let dir = root.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..10 {
                    set(
                        &dir,
                        "ext.conc",
                        &format!("k_{t}_{i}"),
                        serde_json::json!(t * 100 + i),
                        None,
                    )
                    .unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let all = get_all(&root, "ext.conc").unwrap();
        assert_eq!(all.len(), 80);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ttl_reads_do_not_clobber_concurrent_writes() {
        let root = std::env::temp_dir().join(format!("mioclip_ttl_race_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = storage_file(&root, "ext.ttl_race");
        let seed = serde_json::json!({ "expired": { "v": 1, "exp": 1 } }).to_string();
        std::fs::write(&path, &seed).unwrap();

        // Reads filter expired entries in memory without rewriting the file.
        assert_eq!(get(&root, "ext.ttl_race", "expired").unwrap(), Value::Null);
        assert!(keys(&root, "ext.ttl_race").unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), seed);

        let mut handles = Vec::new();
        for _ in 0..4 {
            let dir = root.clone();
            handles.push(std::thread::spawn(move || {
                for _ in 0..25 {
                    let _ = get(&dir, "ext.ttl_race", "expired");
                    let _ = get_all(&dir, "ext.ttl_race");
                    let _ = keys(&dir, "ext.ttl_race");
                }
            }));
        }
        for t in 0..4 {
            let dir = root.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..10 {
                    set(
                        &dir,
                        "ext.ttl_race",
                        &format!("w_{t}_{i}"),
                        serde_json::json!(t * 10 + i),
                        None,
                    )
                    .unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let all = get_all(&root, "ext.ttl_race").unwrap();
        assert_eq!(all.len(), 40);
        assert!(!all.contains_key("expired"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn secret_storage_export_and_replace_round_trip() {
        let root =
            std::env::temp_dir().join(format!("mioclip_secret_export_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let src = root.join("src").join("secret_storage");
        let dst = root.join("dst").join("secret_storage");

        secret_set(
            &src,
            "com.mioclip.extension.multi-translate",
            "mt_secrets",
            serde_json::json!({ "deeplKey": "dl-test-123", "aiKeys": { "openai": "sk-test" } }),
        )
        .unwrap();
        secret_set(
            &src,
            "com.test/special ext",
            "token",
            serde_json::json!("tok-special-456"),
        )
        .unwrap();

        let exported = export_all_secret_storage(&src).unwrap();
        assert_eq!(exported.len(), 2);

        replace_all_secret_storage(&dst, &exported).unwrap();
        assert_eq!(
            secret_get(&dst, "com.mioclip.extension.multi-translate", "mt_secrets").unwrap(),
            serde_json::json!({ "deeplKey": "dl-test-123", "aiKeys": { "openai": "sk-test" } })
        );
        assert_eq!(
            secret_get(&dst, "com.test/special ext", "token").unwrap(),
            serde_json::json!("tok-special-456")
        );

        // Path-traversal extension id must be rejected without mutating disk.
        let mut bad = BTreeMap::new();
        let mut bad_entries = serde_json::Map::new();
        bad_entries.insert("k".into(), serde_json::json!("v"));
        bad.insert("../evil".into(), bad_entries);
        assert!(replace_all_secret_storage(&dst, &bad).is_err());
        assert_eq!(
            secret_get(&dst, "com.test/special ext", "token").unwrap(),
            serde_json::json!("tok-special-456")
        );

        // Replacing with a subset removes stale extensions and stale keys.
        let mut subset = BTreeMap::new();
        let mut mt_entries = serde_json::Map::new();
        mt_entries.insert(
            "mt_secrets".into(),
            serde_json::json!({ "deeplKey": "dl-new" }),
        );
        subset.insert("com.mioclip.extension.multi-translate".into(), mt_entries);
        replace_all_secret_storage(&dst, &subset).unwrap();
        assert_eq!(
            secret_get(&dst, "com.mioclip.extension.multi-translate", "mt_secrets").unwrap(),
            serde_json::json!({ "deeplKey": "dl-new" })
        );
        assert_eq!(
            secret_get(&dst, "com.test/special ext", "token").unwrap(),
            Value::Null
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
