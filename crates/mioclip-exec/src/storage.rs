//! Per-extension machine-local KV state cache (`mioclip.storage`), isolated under
//! `<config_dir>/local/storage/` so temporary tokens/caches never pollute cloud sync.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum serialized JSON size per extension storage file (256 KiB).
pub const MAX_STORAGE_BYTES: usize = 256 * 1024;
/// Maximum number of keys per extension storage file.
pub const MAX_STORAGE_KEYS: usize = 256;
/// Maximum total disk usage allowed inside a single extension's `dataDir` (200 MiB).
pub const MAX_DATA_DIR_BYTES: u64 = 200 * 1024 * 1024;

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
    if modified {
        let mut hash: u64 = 0xcbf29ce484222325;
        for b in trimmed.as_bytes() {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        if out.is_empty() {
            out.push_str("default");
        }
        out.push('-');
        out.push_str(&format!("{hash:016x}"));
    }
    out
}

/// Returns the unique machine-local data directory path for `ext_id`.
pub fn extension_data_dir(base_dir: &Path, ext_id: &str) -> PathBuf {
    base_dir.join(sanitize_id(ext_id))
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
    let before = extension_local_bytes(data_base, storage_base, ext_id);
    let data_dir = extension_data_dir(data_base, ext_id);
    match std::fs::remove_dir_all(&data_dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("failed to remove extension data directory: {e}")),
    }
    clear(storage_base, ext_id)?;
    Ok(before)
}

fn normalize_path_for_compare(path: &Path) -> PathBuf {
    use std::path::Component;

    let mut stack: Vec<PathBuf> = Vec::new();
    let mut cur = path.to_path_buf();
    let base = loop {
        if let Ok(canon) = std::fs::canonicalize(&cur) {
            break Some(canon);
        }
        let Some(name) = cur.file_name() else {
            break None;
        };
        stack.push(PathBuf::from(name));
        if !cur.pop() {
            break None;
        }
    };

    let mut combined = base.unwrap_or_else(|| path.to_path_buf());
    for part in stack.into_iter().rev() {
        combined.push(part);
    }

    let mut out = PathBuf::new();
    for comp in combined.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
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

fn load_map(path: &Path, now: u64) -> (BTreeMap<String, StoredEntry>, bool) {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return (BTreeMap::new(), false);
    };
    let Ok(mut map) = serde_json::from_str::<BTreeMap<String, StoredEntry>>(&raw) else {
        return (BTreeMap::new(), false);
    };
    let before = map.len();
    map.retain(|_, entry| entry.exp.is_none_or(|e| e > now));
    let pruned = map.len() != before;
    (map, pruned)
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
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("storage");
    let tmp = path.with_file_name(format!(".{file_name}.tmp-{}", std::process::id()));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("failed to write storage temp file: {e}"))?;
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(path, &bytes).map_err(|e| format!("failed to write storage file: {e}"))?;
    }
    Ok(())
}

/// Returns the stored JSON value for `key`, or `Value::Null` when absent or expired.
pub fn get(dir: &Path, ext_id: &str, key: &str) -> Result<Value, String> {
    if key.is_empty() {
        return Err("storage key must not be empty".into());
    }
    let path = storage_file(dir, ext_id);
    let now = now_unix_secs();
    let (map, pruned) = load_map(&path, now);
    if pruned {
        let _ = save_map(&path, &map);
    }
    Ok(map.get(key).map(|e| e.v.clone()).unwrap_or(Value::Null))
}

/// Returns all live stored entries for `ext_id` as a JSON object map.
pub fn get_all(dir: &Path, ext_id: &str) -> Result<serde_json::Map<String, Value>, String> {
    let path = storage_file(dir, ext_id);
    let now = now_unix_secs();
    let (map, pruned) = load_map(&path, now);
    if pruned {
        let _ = save_map(&path, &map);
    }
    let mut out = serde_json::Map::with_capacity(map.len());
    for (k, entry) in map {
        out.insert(k, entry.v);
    }
    Ok(out)
}

/// Returns all live stored keys for `ext_id` in sorted order.
pub fn keys(dir: &Path, ext_id: &str) -> Result<Vec<String>, String> {
    let path = storage_file(dir, ext_id);
    let now = now_unix_secs();
    let (map, pruned) = load_map(&path, now);
    if pruned {
        let _ = save_map(&path, &map);
    }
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
    let now = now_unix_secs();
    let (mut map, _) = load_map(&path, now);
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
    let now = now_unix_secs();
    let (mut map, pruned) = load_map(&path, now);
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
    let now = now_unix_secs();
    let (mut map, pruned) = load_map(&path, now);
    let removed = map.remove(key).is_some();
    if removed || pruned {
        save_map(&path, &map)?;
    }
    Ok(removed)
}

/// Clears all entries for `ext_id`.
pub fn clear(dir: &Path, ext_id: &str) -> Result<(), String> {
    let path = storage_file(dir, ext_id);
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("failed to clear storage: {e}")),
    }
}

fn load_secret_map(path: &Path) -> BTreeMap<String, StoredSecretEntry> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, StoredSecretEntry>>(&raw).unwrap_or_default()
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
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("secret_storage");
    let tmp = path.with_file_name(format!(".{file_name}.tmp-{}", std::process::id()));
    std::fs::write(&tmp, &bytes)
        .map_err(|e| format!("failed to write secret storage temp file: {e}"))?;
    restrict_file_permissions(&tmp);
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(path, &bytes)
            .map_err(|e| format!("failed to write secret storage file: {e}"))?;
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
    let map = load_secret_map(&path);
    let scope = secret_scope_tag(ext_id);
    Ok(map
        .get(key)
        .and_then(|e| decrypt_secret_entry(&scope, e))
        .unwrap_or(Value::Null))
}

/// Returns all decryptable secret entries for `ext_id` as a JSON object map.
pub fn secret_get_all(dir: &Path, ext_id: &str) -> Result<serde_json::Map<String, Value>, String> {
    let path = storage_file(dir, ext_id);
    let map = load_secret_map(&path);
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
    let map = load_secret_map(&path);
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
    let mut map = load_secret_map(&path);
    let scope = secret_scope_tag(ext_id);
    let account = secret_account_tag(ext_id, key);
    let plain =
        serde_json::to_string(&value).map_err(|e| format!("failed to encode secret value: {e}"))?;
    let protected = mioclip_core::secret::protect_scoped_secret(&scope, &account, &plain);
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
    let mut map = load_secret_map(&path);
    let scope = secret_scope_tag(ext_id);
    for (k, v) in entries {
        let account = secret_account_tag(ext_id, k);
        let plain =
            serde_json::to_string(v).map_err(|e| format!("failed to encode secret value: {e}"))?;
        let protected = mioclip_core::secret::protect_scoped_secret(&scope, &account, &plain);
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
    let mut map = load_secret_map(&path);
    let removed = map.remove(key).is_some();
    if removed {
        save_secret_map(&path, &map)?;
    }
    Ok(removed)
}

/// Clears all secret entries for `ext_id`.
pub fn secret_clear(dir: &Path, ext_id: &str) -> Result<(), String> {
    clear(dir, ext_id)
}

/// Removes all persisted per-extension storage directories and files
/// (`dataDir`, local KV `storage`, OS-encrypted `secret_storage`, and `sync_storage`)
/// when an extension is permanently uninstalled.
pub fn purge_extension_storage(
    data_base: Option<&Path>,
    storage_base: Option<&Path>,
    secret_base: Option<&Path>,
    sync_base: Option<&Path>,
    ext_id: &str,
) {
    if let Some(base) = data_base {
        let dir = extension_data_dir(base, ext_id);
        if let Err(e) = std::fs::remove_dir_all(&dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(ext_id, error = %e, "failed to remove extension dataDir on uninstall");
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

        // Containment checks: nested nonexistent paths, traversal escapes, sibling prefixes
        assert!(path_is_inside_dir(
            &ext_dir.join("new_sub").join("file.png"),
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

        let path_a = storage_file(&secret_base, "ext.a");
        let raw_a = std::fs::read_to_string(&path_a).unwrap();
        #[cfg(target_os = "windows")]
        {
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
        assert!(!path_a.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn purge_extension_storage_removes_all_four_buckets_for_target_only() {
        let root = std::env::temp_dir().join(format!("mioclip_purge_ext_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data_base = root.join("data");
        let kv_base = root.join("storage");
        let secret_base = root.join("secret_storage");
        let sync_base = root.join("sync_storage");

        for id in ["ext.a", "ext.b"] {
            let d = extension_data_dir(&data_base, id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("cache.bin"), b"123").unwrap();
            set(&kv_base, id, "k", serde_json::json!(1), None).unwrap();
            secret_set(&secret_base, id, "sk", serde_json::json!("sec")).unwrap();
            set(&sync_base, id, "prefs", serde_json::json!(true), None).unwrap();
        }

        purge_extension_storage(
            Some(&data_base),
            Some(&kv_base),
            Some(&secret_base),
            Some(&sync_base),
            "ext.a",
        );

        assert!(!extension_data_dir(&data_base, "ext.a").exists());
        assert_eq!(get(&kv_base, "ext.a", "k").unwrap(), Value::Null);
        assert_eq!(
            secret_get(&secret_base, "ext.a", "sk").unwrap(),
            Value::Null
        );
        assert_eq!(get(&sync_base, "ext.a", "prefs").unwrap(), Value::Null);

        assert!(extension_data_dir(&data_base, "ext.b").exists());
        assert_eq!(get(&kv_base, "ext.b", "k").unwrap(), serde_json::json!(1));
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
}
