//! JS-to-protocol normalization layer.
//!
//! Enforces raw JSON size limits *before* parsing, expands V1 mixed property+structural
//! patches into atomic `UiOp` sequences, and strictly rejects conflicting structural
//! combinations, unknown `op` tags, and oversized batches.

use serde_json::{Map, Value};

use crate::ui::ops::{BatchMode, NodePropsPatch, UiOp, UiUpdate};
use crate::ui::sanitize::{MAX_BATCH_OPS, MAX_UPDATE_JSON_BYTES};
use crate::ui::schema::{CardNode, ResultCardDoc};

const STRUCTURAL_KEYS: &[&str] = &[
    "children",
    "appendChildren",
    "prependChildren",
    "insertAt",
    "remove",
    "replace",
];

const MAX_RAW_JSON_DEPTH: usize = 40;

fn check_raw_json_depth(raw: &str) -> Result<(), String> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for &b in raw.as_bytes() {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_RAW_JSON_DEPTH {
                    return Err(format!(
                        "UI update JSON nesting depth exceeds limit of {MAX_RAW_JSON_DEPTH}"
                    ));
                }
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    Ok(())
}

fn check_raw_json_budget(raw: &str) -> Result<(), String> {
    if raw.len() > MAX_UPDATE_JSON_BYTES {
        return Err(format!(
            "UI update JSON ({} bytes) exceeds limit of {MAX_UPDATE_JSON_BYTES} bytes",
            raw.len()
        ));
    }
    check_raw_json_depth(raw)
}

/// Parses and sanitizes a `ResultCardDoc` JSON payload with pre-parse byte budget enforcement.
pub fn parse_card_doc_json(raw_json: &str) -> Result<ResultCardDoc, String> {
    check_raw_json_budget(raw_json)?;
    let doc: ResultCardDoc = serde_json::from_str(raw_json).map_err(|e| e.to_string())?;
    doc.sanitize()
}

/// Normalizes a single-node JS `mioclip.patchUI(id, patch)` call into an atomic sequence
/// of internal `UiOp`s.
///
/// Rules (RFC §7.3):
/// - `remove: true` + any other key -> reject.
/// - Multiple structural keys (`children`/`appendChildren`/`prependChildren`/`insertAt`/`remove`/`replace`) -> reject.
/// - V1 compatibility: `replace` + ordinary props -> keep `replace`-wins priority (`[ReplaceNode]`).
/// - Ordinary props + ONE of `children` / `appendChildren` / `prependChildren` / `insertAt`
///   -> atomically expand to `[PatchNode, ReplaceChildren | AppendChildren | PrependChildren | InsertChildren]`.
pub fn normalize_single_patch_json(id: &str, raw_json: &str) -> Result<Vec<UiOp>, String> {
    check_raw_json_budget(raw_json)?;
    let trimmed_id = id.trim();
    if trimmed_id.is_empty() {
        return Err("patchUI target id must not be empty".to_owned());
    }
    let val: Value = serde_json::from_str(raw_json).map_err(|e| e.to_string())?;
    let Some(obj) = val.as_object() else {
        return Err("patchUI patch must be a JSON object".to_owned());
    };

    let present_struct: Vec<&str> = STRUCTURAL_KEYS
        .iter()
        .copied()
        .filter(|k| obj.contains_key(*k))
        .collect();

    if present_struct.contains(&"remove") {
        let remove_val = obj.get("remove").and_then(Value::as_bool);
        if obj.len() > 1 {
            return Err("patchUI cannot combine `remove` with other fields".to_owned());
        }
        return if remove_val == Some(true) {
            Ok(vec![UiOp::RemoveNode {
                id: trimmed_id.to_owned(),
            }])
        } else {
            Ok(Vec::new())
        };
    }

    if present_struct.len() > 1 {
        return Err(format!(
            "patchUI contains conflicting structural operations: {}",
            present_struct.join(", ")
        ));
    }

    if let Some(rep_val) = obj.get("replace") {
        let node: CardNode = serde_json::from_value(rep_val.clone())
            .map_err(|e| format!("invalid replace node: {e}"))?;
        return Ok(vec![UiOp::ReplaceNode {
            id: trimmed_id.to_owned(),
            node: Box::new(node),
        }]);
    }

    let mut props_map = Map::new();
    for (k, v) in obj {
        if !STRUCTURAL_KEYS.contains(&k.as_str()) {
            props_map.insert(k.clone(), v.clone());
        }
    }

    let mut ops = Vec::new();
    if !props_map.is_empty() {
        let patch: NodePropsPatch = serde_json::from_value(Value::Object(props_map))
            .map_err(|e| format!("invalid patch properties: {e}"))?;
        if !patch.is_empty() {
            ops.push(UiOp::PatchNode {
                id: trimmed_id.to_owned(),
                patch: Box::new(patch),
            });
        }
    }

    if let Some(children_val) = obj.get("children") {
        let children: Vec<CardNode> = serde_json::from_value(children_val.clone())
            .map_err(|e| format!("invalid children array: {e}"))?;
        ops.push(UiOp::ReplaceChildren {
            id: trimmed_id.to_owned(),
            children,
        });
    } else if let Some(children_val) = obj.get("appendChildren") {
        let children: Vec<CardNode> = serde_json::from_value(children_val.clone())
            .map_err(|e| format!("invalid appendChildren array: {e}"))?;
        ops.push(UiOp::AppendChildren {
            id: trimmed_id.to_owned(),
            children,
        });
    } else if let Some(children_val) = obj.get("prependChildren") {
        let children: Vec<CardNode> = serde_json::from_value(children_val.clone())
            .map_err(|e| format!("invalid prependChildren array: {e}"))?;
        ops.push(UiOp::PrependChildren {
            id: trimmed_id.to_owned(),
            children,
        });
    } else if let Some(insert_val) = obj.get("insertAt") {
        let Some(insert_obj) = insert_val.as_object() else {
            return Err("insertAt must be an object with { index, children }".to_owned());
        };
        let index = insert_obj
            .get("index")
            .and_then(Value::as_u64)
            .ok_or_else(|| "insertAt.index must be a non-negative integer".to_owned())?
            as usize;
        let children_val = insert_obj
            .get("children")
            .ok_or_else(|| "insertAt.children is required".to_owned())?;
        let children: Vec<CardNode> = serde_json::from_value(children_val.clone())
            .map_err(|e| format!("invalid insertAt.children array: {e}"))?;
        ops.push(UiOp::InsertChildren {
            id: trimmed_id.to_owned(),
            index,
            children,
        });
    }

    Ok(ops)
}

/// Parses a batch JS `mioclip.patchUI(ops[], opts?)` call into `UiUpdate::Batch`.
///
/// Rejects oversized raw JSON, >`MAX_BATCH_OPS` (without truncation), unknown `mode`,
/// and any unknown `op` tag.
pub fn normalize_batch_json(ops_json: &str, opts_json: Option<&str>) -> Result<UiUpdate, String> {
    check_raw_json_budget(ops_json)?;
    let mode = match opts_json.map(str::trim).filter(|s| !s.is_empty()) {
        None => BatchMode::Atomic,
        Some(raw_opts) => {
            check_raw_json_budget(raw_opts)?;
            let v: Value = serde_json::from_str(raw_opts).map_err(|e| e.to_string())?;
            match v.get("mode").and_then(Value::as_str) {
                None | Some("atomic") => BatchMode::Atomic,
                Some("bestEffort") => BatchMode::BestEffort,
                Some(other) => return Err(format!("unknown batch mode `{other}`")),
            }
        }
    };

    let raw_ops: Vec<Value> = serde_json::from_str(ops_json).map_err(|e| e.to_string())?;
    if raw_ops.len() > MAX_BATCH_OPS {
        return Err(format!(
            "batch has {} ops, exceeding MAX_BATCH_OPS ({MAX_BATCH_OPS})",
            raw_ops.len()
        ));
    }

    let mut ops = Vec::with_capacity(raw_ops.len());
    for (idx, item) in raw_ops.into_iter().enumerate() {
        let op: UiOp = serde_json::from_value(item)
            .map_err(|e| format!("invalid batch op at index {idx}: {e}"))?;
        ops.push(op);
    }

    Ok(UiUpdate::Batch { ops, mode })
}
