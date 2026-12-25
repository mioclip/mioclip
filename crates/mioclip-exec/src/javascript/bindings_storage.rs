//! UTF-8 `mioclip.fs` and isolated KV `mioclip.storage` (`local`/`sync`/`secret`) bindings.

use std::cell::RefCell;
use std::rc::Rc;

use rquickjs::{Ctx, Function, Object};

use crate::ExecError;

pub(super) fn register_fs_and_storage_bindings<'js>(
    ctx: &Ctx<'js>,
    globals: &Object<'js>,
) -> Result<(), ExecError> {
    // 7b. Native fs (minimal cross-platform UTF-8 text I/O)
    let fs_exists_fn = Function::new(ctx.clone(), |path: String| -> String {
        match crate::fs_ops::exists(&path) {
            Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
            Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let fs_read_fn = Function::new(ctx.clone(), |path: String| -> String {
        match crate::fs_ops::read_text(&path) {
            Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
            Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let fs_write_fn = Function::new(ctx.clone(), |path: String, content: String| -> String {
        match crate::fs_ops::write_text(&path, &content) {
            Ok(()) => serde_json::json!({ "ok": true }).to_string(),
            Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let fs_append_fn = Function::new(ctx.clone(), |path: String, content: String| -> String {
        match crate::fs_ops::append_text(&path, &content) {
            Ok(()) => serde_json::json!({ "ok": true }).to_string(),
            Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_fs_exists", fs_exists_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_fs_read_text", fs_read_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_fs_write_text", fs_write_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_fs_append_text", fs_append_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 7c. Native storage (per-extension local KV cache with TTL + syncable JSON store + OS-encrypted secret store)
    type MemStorageMap = std::collections::BTreeMap<String, (serde_json::Value, Option<u64>)>;
    let mem_local: Rc<RefCell<MemStorageMap>> =
        Rc::new(RefCell::new(std::collections::BTreeMap::new()));
    let mem_sync: Rc<RefCell<MemStorageMap>> =
        Rc::new(RefCell::new(std::collections::BTreeMap::new()));
    let mem_secret: Rc<RefCell<MemStorageMap>> =
        Rc::new(RefCell::new(std::collections::BTreeMap::new()));
    let now_secs = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    };
    let storage_target = |scope: &str| match scope {
        "sync" => crate::current_sync_storage_target(),
        "secret" => crate::current_secret_storage_target(),
        _ => crate::current_storage_target(),
    };
    let mem_for = |scope: &str,
                   local: &Rc<RefCell<MemStorageMap>>,
                   sync: &Rc<RefCell<MemStorageMap>>,
                   secret: &Rc<RefCell<MemStorageMap>>| match scope {
        "sync" => Rc::clone(sync),
        "secret" => Rc::clone(secret),
        _ => Rc::clone(local),
    };
    let (ml_get, ms_get, msec_get) = (
        Rc::clone(&mem_local),
        Rc::clone(&mem_sync),
        Rc::clone(&mem_secret),
    );
    let st_get_fn = Function::new(ctx.clone(), move |scope: String, key: String| -> String {
        let res = if let Some((dir, ext_id)) = storage_target(&scope) {
            if scope == "secret" {
                crate::storage::secret_get(&dir, &ext_id, &key)
            } else {
                crate::storage::get(&dir, &ext_id, &key)
            }
        } else {
            let target_mem = mem_for(&scope, &ml_get, &ms_get, &msec_get);
            let mut map = target_mem.borrow_mut();
            let now = now_secs();
            map.retain(|_, (_, exp)| exp.is_none_or(|e| e > now));
            Ok(map
                .get(&key)
                .map(|(v, _)| v.clone())
                .unwrap_or(serde_json::Value::Null))
        };
        match res {
            Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
            Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let (ml_all, ms_all, msec_all) = (
        Rc::clone(&mem_local),
        Rc::clone(&mem_sync),
        Rc::clone(&mem_secret),
    );
    let st_get_all_fn = Function::new(ctx.clone(), move |scope: String| -> String {
        let res = if let Some((dir, ext_id)) = storage_target(&scope) {
            if scope == "secret" {
                crate::storage::secret_get_all(&dir, &ext_id).map(serde_json::Value::Object)
            } else {
                crate::storage::get_all(&dir, &ext_id).map(serde_json::Value::Object)
            }
        } else {
            let target_mem = mem_for(&scope, &ml_all, &ms_all, &msec_all);
            let mut map = target_mem.borrow_mut();
            let now = now_secs();
            map.retain(|_, (_, exp)| exp.is_none_or(|e| e > now));
            let mut obj = serde_json::Map::with_capacity(map.len());
            for (k, (v, _)) in map.iter() {
                obj.insert(k.clone(), v.clone());
            }
            Ok(serde_json::Value::Object(obj))
        };
        match res {
            Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
            Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let (ml_set, ms_set, msec_set) = (
        Rc::clone(&mem_local),
        Rc::clone(&mem_sync),
        Rc::clone(&mem_secret),
    );
    let st_set_fn = Function::new(
        ctx.clone(),
        move |scope: String, key: String, value_json: String, ttl_secs: f64| -> String {
            let val: serde_json::Value = match serde_json::from_str(&value_json) {
                Ok(v) => v,
                Err(e) => {
                    return serde_json::json!({ "ok": false, "error": e.to_string() }).to_string();
                }
            };
            let ttl = if scope == "local" && ttl_secs.is_finite() && ttl_secs >= 0.0 {
                Some(ttl_secs.floor() as u64)
            } else {
                None
            };
            let res = if let Some((dir, ext_id)) = storage_target(&scope) {
                if scope == "secret" {
                    crate::storage::secret_set(&dir, &ext_id, &key, val)
                } else {
                    crate::storage::set(&dir, &ext_id, &key, val, ttl)
                }
            } else {
                let target_mem = mem_for(&scope, &ml_set, &ms_set, &msec_set);
                let mut map = target_mem.borrow_mut();
                if ttl == Some(0) {
                    map.remove(&key);
                } else {
                    map.insert(key, (val, ttl.map(|s| now_secs().saturating_add(s))));
                }
                Ok(())
            };
            match res {
                Ok(()) => serde_json::json!({ "ok": true }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
            }
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let (ml_sm, ms_sm, msec_sm) = (
        Rc::clone(&mem_local),
        Rc::clone(&mem_sync),
        Rc::clone(&mem_secret),
    );
    let st_set_many_fn = Function::new(
        ctx.clone(),
        move |scope: String, entries_json: String, ttl_secs: f64| -> String {
            let entries: serde_json::Map<String, serde_json::Value> =
                match serde_json::from_str(&entries_json) {
                    Ok(serde_json::Value::Object(m)) => m,
                    Ok(_) => {
                        return serde_json::json!({
                            "ok": false,
                            "error": "storage.set object argument must be a plain JSON object"
                        })
                        .to_string();
                    }
                    Err(e) => {
                        return serde_json::json!({ "ok": false, "error": e.to_string() })
                            .to_string();
                    }
                };
            let ttl = if scope == "local" && ttl_secs.is_finite() && ttl_secs >= 0.0 {
                Some(ttl_secs.floor() as u64)
            } else {
                None
            };
            let res = if let Some((dir, ext_id)) = storage_target(&scope) {
                if scope == "secret" {
                    crate::storage::secret_set_many(&dir, &ext_id, &entries)
                } else {
                    crate::storage::set_many(&dir, &ext_id, &entries, ttl)
                }
            } else {
                let target_mem = mem_for(&scope, &ml_sm, &ms_sm, &msec_sm);
                let mut map = target_mem.borrow_mut();
                let exp = ttl.map(|s| now_secs().saturating_add(s));
                for (k, v) in entries {
                    if ttl == Some(0) {
                        map.remove(&k);
                    } else {
                        map.insert(k, (v, exp));
                    }
                }
                Ok(())
            };
            match res {
                Ok(()) => serde_json::json!({ "ok": true }).to_string(),
                Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
            }
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let (ml_rm, ms_rm, msec_rm) = (
        Rc::clone(&mem_local),
        Rc::clone(&mem_sync),
        Rc::clone(&mem_secret),
    );
    let st_rm_fn = Function::new(ctx.clone(), move |scope: String, key: String| -> String {
        let res = if let Some((dir, ext_id)) = storage_target(&scope) {
            if scope == "secret" {
                crate::storage::secret_remove(&dir, &ext_id, &key)
            } else {
                crate::storage::remove(&dir, &ext_id, &key)
            }
        } else {
            let target_mem = mem_for(&scope, &ml_rm, &ms_rm, &msec_rm);
            Ok(target_mem.borrow_mut().remove(&key).is_some())
        };
        match res {
            Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
            Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let (ml_clr, ms_clr, msec_clr) = (
        Rc::clone(&mem_local),
        Rc::clone(&mem_sync),
        Rc::clone(&mem_secret),
    );
    let st_clr_fn = Function::new(ctx.clone(), move |scope: String| -> String {
        let res = if let Some((dir, ext_id)) = storage_target(&scope) {
            if scope == "secret" {
                crate::storage::secret_clear(&dir, &ext_id)
            } else {
                crate::storage::clear(&dir, &ext_id)
            }
        } else {
            let target_mem = mem_for(&scope, &ml_clr, &ms_clr, &msec_clr);
            target_mem.borrow_mut().clear();
            Ok(())
        };
        match res {
            Ok(()) => serde_json::json!({ "ok": true }).to_string(),
            Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    let (ml_keys, ms_keys, msec_keys) = (
        Rc::clone(&mem_local),
        Rc::clone(&mem_sync),
        Rc::clone(&mem_secret),
    );
    let st_keys_fn = Function::new(ctx.clone(), move |scope: String| -> String {
        let res = if let Some((dir, ext_id)) = storage_target(&scope) {
            if scope == "secret" {
                crate::storage::secret_keys(&dir, &ext_id)
            } else {
                crate::storage::keys(&dir, &ext_id)
            }
        } else {
            let target_mem = mem_for(&scope, &ml_keys, &ms_keys, &msec_keys);
            let mut map = target_mem.borrow_mut();
            let now = now_secs();
            map.retain(|_, (_, exp)| exp.is_none_or(|e| e > now));
            Ok(map.keys().cloned().collect())
        };
        match res {
            Ok(v) => serde_json::json!({ "ok": true, "value": v }).to_string(),
            Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_storage_get", st_get_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_storage_get_all", st_get_all_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_storage_set", st_set_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_storage_set_many", st_set_many_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_storage_remove", st_rm_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_storage_clear", st_clr_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_storage_keys", st_keys_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    Ok(())
}
