//! Persistence for movable/resizable floating result panel bounds.

use std::collections::HashMap;

/// Persisted position and optional size for movable/resizable panel windows.
/// Backward-compatible with legacy `[x, y]` JSON arrays in `window_positions.json`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct RememberedWindowBounds {
    pub x: f32,
    pub y: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f32>,
}

impl<'de> serde::Deserialize<'de> for RememberedWindowBounds {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Pair(f32, f32),
            Obj {
                x: f32,
                y: f32,
                #[serde(default)]
                w: Option<f32>,
                #[serde(default)]
                h: Option<f32>,
            },
        }
        match Repr::deserialize(deserializer)? {
            Repr::Pair(x, y) => Ok(Self {
                x,
                y,
                w: None,
                h: None,
            }),
            Repr::Obj { x, y, w, h } => Ok(Self { x, y, w, h }),
        }
    }
}

pub(super) const MAX_WINDOW_POSITIONS: usize = 128;

pub(super) fn load_window_positions(
    path: &std::path::Path,
) -> HashMap<String, RememberedWindowBounds> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<HashMap<String, RememberedWindowBounds>>(&raw) else {
        return HashMap::new();
    };
    parsed
        .into_iter()
        .filter(|(k, b)| {
            !k.trim().is_empty()
                && b.x.is_finite()
                && b.y.is_finite()
                && b.w.is_none_or(f32::is_finite)
                && b.h.is_none_or(f32::is_finite)
        })
        .take(MAX_WINDOW_POSITIONS)
        .collect()
}

pub(super) fn save_window_positions(
    path: &std::path::Path,
    map: &HashMap<String, RememberedWindowBounds>,
) {
    let Ok(bytes) = serde_json::to_vec(map) else {
        return;
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_file_name(format!(".window_positions.tmp-{}", std::process::id()));
    if std::fs::write(&tmp, &bytes).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::write(path, &bytes);
    }
}
