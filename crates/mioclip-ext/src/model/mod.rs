//! The typed extension model.
//!
//! Built by walking the normalised value tree by hand rather than deriving
//! `Deserialize`. Three things make that worth the extra code: top-level action
//! fields cascade as defaults into every action, unrecognised fields must be
//! tolerated rather than rejected, and every compromise needs to surface as a
//! warning so an import can report what it could not bring across.

use serde_json::Value;

use crate::requirement::Requirements;

/// Action fields that, set at the top level, become defaults for every entry in
/// `actions`.
///
/// Deliberately an allow-list. An unknown top-level key cascading into every
/// action could silently turn a whole extension into something else.
const CASCADING: &[&str] = &[
    "title",
    "icon",
    "identifier",
    "requirements",
    "regex",
    "excluded apps",
    "required apps",
    "before",
    "after",
    "app",
    "apps",
    "stay visible",
    "submenu option",
    "auto unwrap",
    "capture html",
    "capture rtf",
    "restore pasteboard",
    "interpreter",
    "stdin",
    "clean query",
    "spaces as plus",
];

/// Steps run around an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Cut,
    Copy,
    Paste,
    PastePlain,
    CopyResult,
    PasteResult,
    PreviewResult,
    ShowResult,
    ShowStatus,
    Appear,
    CopySelection,
}

impl Step {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "cut" => Self::Cut,
            "copy" => Self::Copy,
            "paste" => Self::Paste,
            "paste-plain" => Self::PastePlain,
            "copy-result" => Self::CopyResult,
            "paste-result" => Self::PasteResult,
            "preview-result" => Self::PreviewResult,
            "show-result" => Self::ShowResult,
            "show-status" => Self::ShowStatus,
            // Accepted under both spellings so imported configs keep working.
            "popclip-appear" | "mioclipear" => Self::Appear,
            "copy-selection" => Self::CopySelection,
            _ => return None,
        })
    }

    /// Whether this step is valid in the `before` position.
    ///
    /// Only the four clipboard commands are: the rest act on a result that does
    /// not exist until the action has run.
    fn valid_before(self) -> bool {
        matches!(
            self,
            Self::Cut | Self::Copy | Self::Paste | Self::PastePlain
        )
    }
}

/// Where a script's source comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptSource {
    Inline(String),
    File(String),
}

/// One key combination to synthesise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyCombo {
    /// The named form, e.g. `command b`. Modifier names port to Windows
    /// directly; only the meaning of `command` has to be reinterpreted.
    Named(String),
    /// The legacy plist form: a raw macOS virtual key code plus a Cocoa
    /// modifier mask. Kept verbatim rather than guessed at, because the codes
    /// are Apple-specific and remapping them needs a real table.
    MacKeyCode { key_code: i64, modifiers: i64 },
}

/// What an action actually does. Determined by which key is present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionKind {
    Url {
        url: String,
        clean_query: bool,
        spaces_as_plus: bool,
    },
    KeyCombo {
        combos: Vec<KeyCombo>,
    },
    Shell {
        source: ScriptSource,
        interpreter: Option<String>,
        stdin: Option<String>,
    },
    JavaScript {
        source: ScriptSource,
    },
    /// A mioclip-native command, resolved by name.
    Builtin {
        command: String,
    },
    /// The action lives in a JavaScript module (file path or inline source).
    Module {
        source: ScriptSource,
    },
    /// Shows a label and does nothing when clicked. Legitimate: several
    /// official extensions exist only to display a computed value.
    Display,
    /// Opens a submenu of child actions inside the toolbar.
    Submenu {
        items: Vec<Action>,
    },
    /// Visual divider between buttons inside a submenu.
    Separator,
    /// Recognised but not runnable on Windows. Kept rather than dropped so the
    /// import report can say what was lost and why.
    Unsupported {
        kind: &'static str,
        reason: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub title: Option<String>,
    pub icon: Option<String>,
    pub identifier: Option<String>,
    pub requirements: Requirements,
    pub regex: Option<String>,
    pub required_apps: Vec<String>,
    pub excluded_apps: Vec<String>,
    pub before: Option<Step>,
    pub after: Option<Step>,
    pub stay_visible: bool,
    pub capture_html: bool,
    pub restore_pasteboard: bool,
    pub from_option: Option<String>,
    pub icon_field: Option<String>,
    pub title_field: Option<String>,
    /// Optional boolean option ID: `"1"` keeps items inside `submenu`, `"0"` flattens them onto the parent bar.
    pub submenu_option: Option<String>,
    /// Whether a pure extension `submenu` with only 1 matched item unwraps into a direct button (default `true`).
    pub auto_unwrap: bool,
    /// Optional submenu attached alongside a primary action (opened via right-click).
    pub submenu: Vec<Action>,
    /// Optional OS restriction for this action; empty means all platforms.
    pub platforms: Vec<Platform>,
    pub kind: ActionKind,
}

impl Action {
    /// Whether this action is supported on the current compiling / running OS.
    pub fn is_supported_on_current_os(&self) -> bool {
        if !Platform::platforms_supported_on_current_os(&self.platforms) {
            return false;
        }
        if let ActionKind::Submenu { items } = &self.kind
            && self.submenu_option.is_none()
            && !items.is_empty()
        {
            return items.iter().any(|c| {
                !matches!(c.kind, ActionKind::Separator) && c.is_supported_on_current_os()
            });
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertTokenDef {
    pub token: String,
    pub label: String,
    pub hint: Option<String>,
    pub group: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ListFieldKind {
    String {
        multiline: bool,
        tokens: Vec<InsertTokenDef>,
    },
    Number {
        integer: bool,
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
        unit: Option<String>,
    },
    Range {
        integer: bool,
        min: f64,
        max: f64,
        step: Option<f64>,
        unit: Option<String>,
    },
    Boolean,
    Multiple {
        values: Vec<String>,
        labels: Vec<String>,
    },
    Path {
        filters: Vec<String>,
    },
    Icon {
        fallback_field: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListFieldDef {
    pub identifier: String,
    pub label: Option<String>,
    pub placeholder: Option<String>,
    pub default_value: Option<String>,
    pub required: bool,
    pub kind: ListFieldKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathDetect {
    pub env: Vec<String>,
    pub app_names: Vec<String>,
    pub executable: Option<String>,
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OptionType {
    String {
        multiline: bool,
        tokens: Vec<InsertTokenDef>,
    },
    Number {
        integer: bool,
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
        unit: Option<String>,
    },
    Range {
        integer: bool,
        min: f64,
        max: f64,
        step: Option<f64>,
        unit: Option<String>,
    },
    Path {
        detect: PathDetect,
        filters: Vec<String>,
    },
    Boolean,
    Multiple {
        values: Vec<String>,
        labels: Vec<String>,
    },
    List {
        fields: Vec<ListFieldDef>,
        item_label: Option<String>,
    },
    /// Persisted in the Windows credential manager, never in the config file.
    Secret,
    /// Display only.
    Heading,
}

#[derive(Debug, Clone)]
pub struct OptionDef {
    pub identifier: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub default_value: Option<String>,
    /// Optional OS restriction for this option; empty means all platforms.
    pub platforms: Vec<Platform>,
    pub kind: OptionType,
}

impl OptionDef {
    /// Whether this option applies on the current compiling / running OS.
    pub fn is_supported_on_current_os(&self) -> bool {
        Platform::platforms_supported_on_current_os(&self.platforms)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Platform {
    Windows,
    MacOS,
    Linux,
}

impl Platform {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "windows" | "win" | "win32" => Some(Self::Windows),
            "macos" | "mac" | "darwin" | "osx" => Some(Self::MacOS),
            "linux" => Some(Self::Linux),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::MacOS => "macOS",
            Self::Linux => "Linux",
        }
    }

    /// Empty list means universal (all platforms).
    pub fn platforms_supported_on_current_os(platforms: &[Self]) -> bool {
        if platforms.is_empty() {
            return true;
        }
        #[cfg(target_os = "windows")]
        return platforms.contains(&Self::Windows);
        #[cfg(target_os = "macos")]
        return platforms.contains(&Self::MacOS);
        #[cfg(target_os = "linux")]
        return platforms.contains(&Self::Linux);
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        return true;
    }
}

#[derive(Debug, Clone)]
pub struct Extension {
    pub version: Option<String>,
    pub min_mioclip_version: Option<String>,
    pub name: String,
    pub identifier: Option<String>,
    pub icon: Option<String>,
    pub description: Option<String>,
    pub platforms: Vec<Platform>,
    pub entitlements: Vec<String>,
    pub capture_html: bool,
    pub settings_ui: bool,
    pub options: Vec<OptionDef>,
    pub actions: Vec<Action>,
}

impl Extension {
    /// Whether this extension is supported on the current compiling / running OS.
    /// If `platforms` is empty, it is universal unless every action targets other OSes.
    pub fn is_supported_on_current_os(&self) -> bool {
        if !Platform::platforms_supported_on_current_os(&self.platforms) {
            return false;
        }
        if !self.actions.is_empty() && self.actions.iter().all(|a| !a.is_supported_on_current_os())
        {
            return false;
        }
        true
    }

    /// Human-readable error message when this extension cannot run on the current OS.
    pub fn unsupported_platform_message(&self) -> Option<String> {
        if self.is_supported_on_current_os() {
            return None;
        }
        let mut target = Vec::new();
        if !self.platforms.is_empty() {
            for &p in &self.platforms {
                if !target.contains(&p) {
                    target.push(p);
                }
            }
        } else {
            let mut found = Vec::new();
            collect_action_platforms(&self.actions, &mut found);
            for p in [Platform::Windows, Platform::MacOS, Platform::Linux] {
                if found.contains(&p) {
                    target.push(p);
                }
            }
        }
        if target.is_empty() {
            Some("不支持当前系统 / Unsupported platform".to_string())
        } else {
            let list = target
                .iter()
                .map(|p| p.display_name())
                .collect::<Vec<_>>()
                .join(", ");
            Some(format!("仅支持 {list} 平台 / Supported on {list} only"))
        }
    }

    /// Returns `Some(required_version)` if `min_mioclip_version` is strictly newer
    /// than `current_app_version`. PopClip's macOS build number (`popclip version`)
    /// is intentionally ignored.
    pub fn required_app_upgrade(&self, current_app_version: &str) -> Option<String> {
        mioclip_core::manifest::app_upgrade_needed(
            self.min_mioclip_version.as_deref(),
            current_app_version,
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("extension has no name")]
    MissingName,
    #[error("extension defines no runnable action")]
    NoActions,
}

/// The outcome of building a model, including everything we had to compromise on.
#[derive(Debug)]
pub struct Built {
    pub extension: Extension,
    pub warnings: Vec<String>,
}

impl Extension {
    /// Build from a key-normalised config tree.
    pub fn from_value(root: &Value) -> Result<Built, ModelError> {
        let mut warnings = Vec::new();

        let name = localized(root.get("name")).ok_or(ModelError::MissingName)?;

        let platforms = build_platforms(root.get("platforms"));

        let action_values = collect_action_values(root);
        let mut actions = Vec::new();
        for (index, value) in action_values.iter().enumerate() {
            match build_action_at_depth(value, 0, &mut warnings) {
                Some(action) => actions.push(action),
                None => warnings.push(format!(
                    "action {} has no recognised type; skipped",
                    index + 1
                )),
            }
        }

        if actions.is_empty() {
            return Err(ModelError::NoActions);
        }

        Ok(Built {
            extension: Extension {
                name,
                version: root.get("version").and_then(as_string),
                min_mioclip_version: root.get("mioclip version").and_then(as_version_string),
                identifier: root.get("identifier").and_then(as_string),
                icon: root.get("icon").and_then(as_string),
                description: localized(root.get("description")),
                platforms,
                entitlements: string_list(root.get("entitlements")),
                capture_html: root
                    .get("capture html")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                settings_ui: root
                    .get("settingsUI")
                    .or_else(|| root.get("settings ui"))
                    .or_else(|| root.get("settings_ui"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                options: build_options(root, &mut warnings),
                actions,
            },
            warnings,
        })
    }
}

fn collect_action_platforms(actions: &[Action], out: &mut Vec<Platform>) {
    for action in actions {
        for &p in &action.platforms {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        if let ActionKind::Submenu { items } = &action.kind {
            collect_action_platforms(items, out);
        }
        if !action.submenu.is_empty() {
            collect_action_platforms(&action.submenu, out);
        }
    }
}

fn build_platforms(val: Option<&Value>) -> Vec<Platform> {
    match val {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(as_string)
            .filter_map(|s| Platform::parse(&s))
            .collect(),
        Some(Value::String(s)) => Platform::parse(s).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// Gather the action objects, applying the top-level cascade.
///
/// Three shapes are valid: an `actions` array, a single `action` object, or
/// neither — in which case the config's own top level *is* the action.
fn collect_action_values(root: &Value) -> Vec<Value> {
    let raw: Vec<Value> = match (root.get("actions"), root.get("action")) {
        (Some(Value::Array(items)), _) => items.clone(),
        (Some(one @ Value::Object(_)), _) => vec![one.clone()],
        (_, Some(Value::Array(items))) => items.clone(),
        (_, Some(one @ Value::Object(_))) => vec![one.clone()],
        _ => vec![root.clone()],
    };

    raw.into_iter()
        .map(|mut action| {
            if let (Value::Object(target), Value::Object(source)) = (&mut action, root) {
                for key in CASCADING {
                    if !target.contains_key(*key)
                        && let Some(inherited) = source.get(*key)
                    {
                        target.insert((*key).to_string(), inherited.clone());
                    }
                }
                // Top-level submenu or module extension: fall back to extension name/icon.
                if target.get("submenu").is_some_and(Value::is_array)
                    || target.get("module").is_some()
                {
                    if !target.contains_key("title")
                        && let Some(name) = source.get("name")
                    {
                        target.insert("title".to_string(), name.clone());
                    }
                    if !target.contains_key("icon")
                        && let Some(icon) = source.get("icon")
                    {
                        target.insert("icon".to_string(), icon.clone());
                    }
                }
            }
            action
        })
        .collect()
}

const MAX_SUBMENU_DEPTH: usize = 4;

fn build_action_at_depth(
    value: &Value,
    depth: usize,
    warnings: &mut Vec<String>,
) -> Option<Action> {
    if depth > 0 && value.get("separator").and_then(Value::as_bool) == Some(true) {
        return Some(Action {
            title: None,
            icon: None,
            identifier: None,
            requirements: Requirements::default(),
            regex: None,
            required_apps: Vec::new(),
            excluded_apps: Vec::new(),
            before: None,
            after: None,
            stay_visible: false,
            capture_html: false,
            restore_pasteboard: false,
            from_option: None,
            icon_field: None,
            title_field: None,
            submenu_option: None,
            auto_unwrap: true,
            submenu: Vec::new(),
            platforms: Vec::new(),
            kind: ActionKind::Separator,
        });
    }

    let parsed_submenu = parse_submenu_items(value, depth, warnings);
    let has_submenu_key = value.get("submenu").is_some();
    let kind = primary_action_kind(value, warnings)
        .or_else(|| {
            (!parsed_submenu.is_empty()).then_some(ActionKind::Submenu {
                items: parsed_submenu.clone(),
            })
        })
        .or_else(|| {
            (!has_submenu_key)
                .then(|| value.get("title").map(|_| ActionKind::Display))
                .flatten()
        })?;
    let attached_submenu = if matches!(kind, ActionKind::Submenu { .. }) {
        Vec::new()
    } else {
        parsed_submenu
    };

    let (requirements, requirement_warnings) = match value.get("requirements") {
        Some(Value::Array(items)) => {
            let strings: Vec<String> = items.iter().filter_map(as_string).collect();
            Requirements::parse(&strings)
        }
        // PopClip also allows a single condition as a bare string
        // (`"requirements": "url"`); one-element list is the same thing.
        Some(one @ Value::String(_)) => {
            let strings = vec![as_string(one).unwrap_or_default()];
            Requirements::parse(&strings)
        }
        // Omitted means `[text]`; for paste commands, omitting requirements defaults to `[paste]`.
        // Pure submenu containers omit top-level requirements so children decide visibility.
        // An explicitly empty array means no conditions.
        _ => {
            if value.get("command").and_then(as_string).as_deref() == Some("paste") {
                Requirements::parse(&["paste"])
            } else if matches!(kind, ActionKind::Submenu { .. }) {
                (Requirements::default(), Vec::new())
            } else {
                (Requirements::default_text(), Vec::new())
            }
        }
    };
    warnings.extend(requirement_warnings);

    Some(Action {
        title: localized(value.get("title")),
        icon: value.get("icon").and_then(as_string),
        identifier: value.get("identifier").and_then(as_string),
        requirements,
        regex: value.get("regex").and_then(as_string),
        required_apps: string_list(value.get("required apps")),
        excluded_apps: string_list(value.get("excluded apps")),
        before: parse_step(value.get("before"), true, warnings),
        after: parse_step(value.get("after"), false, warnings),
        stay_visible: value
            .get("stay visible")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        capture_html: value
            .get("capture html")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        restore_pasteboard: value
            .get("restore pasteboard")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        from_option: value
            .get("from option")
            .and_then(as_string)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        icon_field: value
            .get("icon field")
            .and_then(as_string)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        title_field: value
            .get("title field")
            .and_then(as_string)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        submenu_option: value
            .get("submenu option")
            .and_then(as_string)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        auto_unwrap: value
            .get("auto unwrap")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        submenu: attached_submenu,
        platforms: build_platforms(value.get("platforms")),
        kind,
    })
}

fn parse_submenu_items(value: &Value, depth: usize, warnings: &mut Vec<String>) -> Vec<Action> {
    let Some(Value::Array(sub_items)) = value.get("submenu") else {
        return Vec::new();
    };
    if depth >= MAX_SUBMENU_DEPTH {
        warnings.push(format!(
            "submenu nesting exceeds maximum depth ({MAX_SUBMENU_DEPTH}); skipped"
        ));
        return Vec::new();
    }
    let mut items = Vec::with_capacity(sub_items.len());
    let mut has_action = false;
    for (idx, item_val) in sub_items.iter().enumerate() {
        match build_action_at_depth(item_val, depth + 1, warnings) {
            Some(child) => {
                if !matches!(child.kind, ActionKind::Separator) {
                    has_action = true;
                }
                items.push(child);
            }
            None => warnings.push(format!(
                "submenu item {} has no recognised type; skipped",
                idx + 1
            )),
        }
    }
    if !has_action {
        warnings.push("submenu has no runnable child actions; skipped".into());
        return Vec::new();
    }
    items
}

/// Decide an action's primary type from which key is present (excluding `submenu` / bare `title`).
fn primary_action_kind(value: &Value, warnings: &mut Vec<String>) -> Option<ActionKind> {
    if let Some(url) = value.get("url").and_then(as_string) {
        return Some(ActionKind::Url {
            url,
            clean_query: value
                .get("clean query")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            spaces_as_plus: value
                .get("spaces as plus")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }

    if let Some(combos) = key_combos(value) {
        return Some(ActionKind::KeyCombo { combos });
    }

    if let Some(source) = script_source(value, "shell script", "shell script file") {
        return Some(ActionKind::Shell {
            source,
            interpreter: value.get("interpreter").and_then(as_string),
            stdin: value.get("stdin").and_then(as_string),
        });
    }

    if let Some(source) = script_source(value, "javascript", "javascript file") {
        return Some(ActionKind::JavaScript { source });
    }

    if let Some(command) = value.get("command").and_then(as_string) {
        return Some(ActionKind::Builtin { command });
    }

    if let Some(path) = value.get("module").and_then(as_string) {
        return Some(ActionKind::Module {
            source: ScriptSource::File(path),
        });
    }

    // Recognised macOS-only types. Named individually so the import report can
    // explain each one rather than saying "unsupported".
    for (keys, kind, reason) in [
        (
            // `applescript call` is the {file, handler, parameters} form; it
            // names no script inline, so matching only the other two spellings
            // would leave three real extensions looking empty.
            ["applescript", "applescript file", "applescript call"].as_slice(),
            "AppleScript",
            "AppleScript has no Windows equivalent",
        ),
        (
            ["service name"].as_slice(),
            "macOS Service",
            "macOS Services have no Windows equivalent",
        ),
        (
            ["shortcut name"].as_slice(),
            "Shortcuts",
            "the Shortcuts app is macOS-only",
        ),
    ] {
        if keys.iter().any(|k| value.get(*k).is_some()) {
            warnings.push(format!("{kind} action skipped: {reason}"));
            return Some(ActionKind::Unsupported { kind, reason });
        }
    }

    // No primary action type matched; caller checks submenu and display fallback.
    None
}

fn key_combos(value: &Value) -> Option<Vec<KeyCombo>> {
    let single = value.get("key combo").and_then(one_key_combo);
    if let Some(combo) = single {
        return Some(vec![combo]);
    }

    match value.get("key combos") {
        Some(Value::Array(items)) => {
            let combos: Vec<KeyCombo> = items.iter().filter_map(one_key_combo).collect();
            (!combos.is_empty()).then_some(combos)
        }
        Some(other) => one_key_combo(other).map(|c| vec![c]),
        None => None,
    }
}

fn one_key_combo(value: &Value) -> Option<KeyCombo> {
    match value {
        Value::String(s) => Some(KeyCombo::Named(s.clone())),
        // Older plists spell a combo out as {keyCode, modifiers}. Both keys
        // normalise to lowercase-with-spaces on the way in.
        Value::Object(map) => {
            let key_code = map.get("key code")?.as_i64()?;
            let modifiers = map.get("modifiers").and_then(Value::as_i64).unwrap_or(0);
            Some(KeyCombo::MacKeyCode {
                key_code,
                modifiers,
            })
        }
        _ => None,
    }
}

fn script_source(value: &Value, inline_key: &str, file_key: &str) -> Option<ScriptSource> {
    if let Some(inline) = value.get(inline_key).and_then(as_string) {
        return Some(ScriptSource::Inline(inline));
    }
    value
        .get(file_key)
        .and_then(as_string)
        .map(ScriptSource::File)
}

fn parse_step(value: Option<&Value>, is_before: bool, warnings: &mut Vec<String>) -> Option<Step> {
    let raw = value.and_then(as_string)?;
    match Step::parse(&raw) {
        Some(step) if is_before && !step.valid_before() => {
            warnings.push(format!("{raw:?} is not valid as a `before` step; ignored"));
            None
        }
        Some(step) => Some(step),
        None => {
            warnings.push(format!("unknown step {raw:?}; ignored"));
            None
        }
    }
}

fn build_options(root: &Value, warnings: &mut Vec<String>) -> Vec<OptionDef> {
    let Some(Value::Array(items)) = root.get("options") else {
        return Vec::new();
    };

    items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let Some(identifier) = item.get("identifier").and_then(as_string) else {
                warnings.push(format!("option {} has no identifier; skipped", i + 1));
                return None;
            };
            let type_name = item
                .get("type")
                .and_then(as_string)
                .unwrap_or_else(|| "string".into());

            let kind = match type_name.to_ascii_lowercase().as_str() {
                "boolean" => OptionType::Boolean,
                "number" | "float" | "integer" | "int" => OptionType::Number {
                    integer: matches!(type_name.to_ascii_lowercase().as_str(), "integer" | "int"),
                    min: item.get("min").and_then(Value::as_f64),
                    max: item.get("max").and_then(Value::as_f64),
                    step: item
                        .get("step")
                        .and_then(Value::as_f64)
                        .filter(|s| *s > 0.0),
                    unit: localized(item.get("unit")),
                },
                "range" | "slider" => {
                    let min = item
                        .get("min")
                        .and_then(Value::as_f64)
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0);
                    let raw_max = item
                        .get("max")
                        .and_then(Value::as_f64)
                        .filter(|v| v.is_finite())
                        .unwrap_or(100.0);
                    let max = if raw_max < min {
                        warnings.push(format!(
                            "option {identifier:?} has max ({raw_max}) < min ({min}); clamped to min"
                        ));
                        min
                    } else {
                        raw_max
                    };
                    let step = item
                        .get("step")
                        .and_then(Value::as_f64)
                        .filter(|s| s.is_finite() && *s > 0.0);
                    let integer = item
                        .get("integer")
                        .and_then(Value::as_bool)
                        .unwrap_or_else(|| {
                            min.fract() == 0.0
                                && max.fract() == 0.0
                                && step.is_none_or(|s| s.fract() == 0.0)
                        });
                    OptionType::Range {
                        integer,
                        min,
                        max,
                        step,
                        unit: localized(item.get("unit")),
                    }
                }
                "multiple" => OptionType::Multiple {
                    values: string_list(item.get("values")),
                    labels: string_list(item.get("value labels")),
                },
                "list" => OptionType::List {
                    fields: build_list_fields(&identifier, item.get("fields"), warnings),
                    item_label: localized(item.get("item label")),
                },
                // `password` is in PopClip's type definitions but not its config
                // reference; treated as a secret, which is the safe reading.
                "secret" | "password" => OptionType::Secret,
                "heading" => OptionType::Heading,
                "string" => OptionType::String {
                    multiline: item
                        .get("multiline")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    tokens: parse_insert_tokens(item.get("tokens")),
                },
                "path" | "file" => {
                    let detect = item
                        .get("detect")
                        .and_then(Value::as_object)
                        .map(|d| PathDetect {
                            env: string_list(d.get("env")),
                            app_names: string_list(d.get("app names")),
                            executable: d.get("executable").and_then(as_string),
                            candidates: string_list(d.get("candidates")),
                        })
                        .unwrap_or_default();
                    OptionType::Path {
                        detect,
                        filters: string_list(item.get("filters")),
                    }
                }
                other => {
                    warnings.push(format!(
                        "option {identifier:?} has unknown type {other:?}; treated as text"
                    ));
                    OptionType::String {
                        multiline: false,
                        tokens: Vec::new(),
                    }
                }
            };

            let default_value = match item.get("default value") {
                Some(Value::String(s)) => Some(s.clone()),
                // Booleans reach scripts as "1"/"0", so they are stored that way
                // from the start rather than converted at every use.
                Some(Value::Bool(b)) => Some(if *b { "1" } else { "0" }.to_string()),
                Some(Value::Number(n)) => Some(n.to_string()),
                Some(arr @ Value::Array(_)) if matches!(kind, OptionType::List { .. }) => {
                    serde_json::to_string(arr).ok()
                }
                _ => None,
            };

            if matches!(kind, OptionType::Secret) && default_value.is_some() {
                warnings.push(format!(
                    "option {identifier:?} is a secret and cannot have a default value; ignored"
                ));
            }

            Some(OptionDef {
                identifier,
                label: localized(item.get("label")),
                description: localized(item.get("description")),
                default_value: match kind {
                    OptionType::Secret => None,
                    _ => default_value,
                },
                platforms: build_platforms(item.get("platforms")),
                kind,
            })
        })
        .collect()
}

fn parse_insert_tokens(value: Option<&Value>) -> Vec<InsertTokenDef> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            Value::String(s) => {
                let tok = s.trim();
                (!tok.is_empty()).then(|| InsertTokenDef {
                    token: tok.to_owned(),
                    label: tok.to_owned(),
                    hint: None,
                    group: None,
                })
            }
            Value::Object(map) => {
                let token = map
                    .get("token")
                    .and_then(as_string)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())?;
                let label = localized(map.get("label"))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| token.clone());
                let hint = localized(map.get("hint")).filter(|s| !s.trim().is_empty());
                let group = localized(map.get("group")).filter(|s| !s.trim().is_empty());
                Some(InsertTokenDef {
                    token,
                    label,
                    hint,
                    group,
                })
            }
            _ => None,
        })
        .collect()
}

fn build_list_fields(
    option_id: &str,
    fields_val: Option<&Value>,
    warnings: &mut Vec<String>,
) -> Vec<ListFieldDef> {
    let Some(Value::Array(items)) = fields_val else {
        warnings.push(format!(
            "list option {option_id:?} has no `fields` array; treated as empty"
        ));
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let Some(identifier) = item.get("identifier").and_then(as_string) else {
                warnings.push(format!(
                    "list option {option_id:?} field {} has no identifier; skipped",
                    i + 1
                ));
                return None;
            };
            let type_name = item
                .get("type")
                .and_then(as_string)
                .unwrap_or_else(|| "string".into());
            let kind = match type_name.to_ascii_lowercase().as_str() {
                "boolean" => ListFieldKind::Boolean,
                "number" | "float" | "integer" | "int" => ListFieldKind::Number {
                    integer: matches!(type_name.to_ascii_lowercase().as_str(), "integer" | "int"),
                    min: item.get("min").and_then(Value::as_f64),
                    max: item.get("max").and_then(Value::as_f64),
                    step: item.get("step").and_then(Value::as_f64).filter(|s| *s > 0.0),
                    unit: localized(item.get("unit")),
                },
                "range" | "slider" => {
                    let min = item
                        .get("min")
                        .and_then(Value::as_f64)
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0);
                    let raw_max = item
                        .get("max")
                        .and_then(Value::as_f64)
                        .filter(|v| v.is_finite())
                        .unwrap_or(100.0);
                    let max = if raw_max < min {
                        warnings.push(format!(
                            "list option {option_id:?} field {identifier:?} has max ({raw_max}) < min ({min}); clamped to min"
                        ));
                        min
                    } else {
                        raw_max
                    };
                    let step = item
                        .get("step")
                        .and_then(Value::as_f64)
                        .filter(|s| s.is_finite() && *s > 0.0);
                    let integer = item
                        .get("integer")
                        .and_then(Value::as_bool)
                        .unwrap_or_else(|| {
                            min.fract() == 0.0
                                && max.fract() == 0.0
                                && step.is_none_or(|s| s.fract() == 0.0)
                        });
                    ListFieldKind::Range {
                        integer,
                        min,
                        max,
                        step,
                        unit: localized(item.get("unit")),
                    }
                }
                "multiple" => ListFieldKind::Multiple {
                    values: string_list(item.get("values")),
                    labels: string_list(item.get("value labels")),
                },
                "path" | "file" => ListFieldKind::Path {
                    filters: string_list(item.get("filters")),
                },
                "icon" => ListFieldKind::Icon {
                    fallback_field: item
                        .get("fallback field")
                        .and_then(as_string)
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty()),
                },
                "string" => ListFieldKind::String {
                    multiline: item
                        .get("multiline")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    tokens: parse_insert_tokens(item.get("tokens")),
                },
                other => {
                    warnings.push(format!(
                        "list option {option_id:?} field {identifier:?} has unknown type {other:?}; treated as string"
                    ));
                    ListFieldKind::String {
                        multiline: false,
                        tokens: Vec::new(),
                    }
                }
            };
            let default_value = match item.get("default value") {
                Some(Value::String(s)) => Some(s.clone()),
                Some(Value::Bool(b)) => Some(if *b { "1" } else { "0" }.to_string()),
                Some(Value::Number(n)) => Some(n.to_string()),
                _ => None,
            };
            Some(ListFieldDef {
                identifier,
                label: localized(item.get("label")),
                placeholder: localized(item.get("placeholder")),
                default_value,
                required: item
                    .get("required")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                kind,
            })
        })
        .collect()
}

/// Read a possibly-localised string.
///
/// The value is either a plain string or a language map. Preference goes to the
/// user's language (including dialect/region matches like zh-CN, zh-Hans, zh_CN),
/// then English (which the format requires), then whatever is there.
fn localized(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.clone()),
        Value::Object(map) => {
            let preferred = user_language();
            let preferred_lower = preferred.to_ascii_lowercase();
            let preferred_base = preferred_lower
                .split(['-', '_', ' '])
                .next()
                .unwrap_or(&preferred_lower);

            // 1. Exact match (case-insensitive & separator-agnostic, e.g. "zh-cn" == "zh cn" == "zh_CN")
            let preferred_clean = preferred_lower.replace(['-', '_', ' '], "");
            if let Some(val) = map.iter().find_map(|(k, v)| {
                let k_clean = k.to_ascii_lowercase().replace(['-', '_', ' '], "");
                if k_clean == preferred_clean {
                    as_string(v)
                } else {
                    None
                }
            }) {
                return Some(val);
            }

            // 2. Base language prefix match (e.g. preferred is "zh", match "zh-CN", "zh-Hans", "zh_CN", "zh cn")
            if let Some(val) = map.iter().find_map(|(k, v)| {
                let k_lower = k.to_ascii_lowercase();
                let k_base = k_lower.split(['-', '_', ' ']).next().unwrap_or(&k_lower);
                if k_base == preferred_base {
                    as_string(v)
                } else {
                    None
                }
            }) {
                return Some(val);
            }

            // 3. Fallback to English ("en", "en-US", "en-GB", "en_US", "en us")
            if let Some(val) = map.iter().find_map(|(k, v)| {
                let k_lower = k.to_ascii_lowercase();
                let k_base = k_lower.split(['-', '_', ' ']).next().unwrap_or(&k_lower);
                if k_base == "en" { as_string(v) } else { None }
            }) {
                return Some(val);
            }

            // 4. Fallback to whatever first entry exists in the map
            map.values().find_map(as_string)
        }
        _ => None,
    }
}

static PREFERRED_LANGUAGE: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

pub fn set_preferred_language(lang: impl Into<String>) {
    if let Ok(mut lock) = PREFERRED_LANGUAGE.write() {
        *lock = Some(lang.into().to_ascii_lowercase());
    }
}

pub fn user_language() -> String {
    if let Ok(lock) = PREFERRED_LANGUAGE.read()
        && let Some(lang) = lock.as_deref()
    {
        return lang.to_ascii_lowercase();
    }
    if let Ok(val) = std::env::var("MIOCLIP_LANG") {
        return val.to_ascii_lowercase();
    }
    if mioclip_core::system_is_chinese() {
        "zh".into()
    } else {
        "en".into()
    }
}

fn as_string(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string)
}

fn as_version_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| localized(Some(item)).or_else(|| as_string(item)))
            .collect(),
        Some(Value::String(one)) => vec![one.clone()],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
