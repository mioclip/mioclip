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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredEntry {
    v: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exp: Option<u64>,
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
}
