//! Settings, on disk.
//!
//! `%LOCALAPPDATA%\com.unifan.mioclip\settings.json`. Three properties matter more than the
//! schema itself:
//!
//! * **A crash mid-write must not lose the file.** Written to a temporary
//!   sibling and renamed over the original, which is atomic on NTFS.
//! * **An older build must not eat a newer build's settings.** Keys we do not
//!   recognise are kept verbatim and written back untouched, so downgrading and
//!   upgrading again is lossless.
//! * **A corrupt file must not stop the program starting.** It gets moved aside
//!   and defaults take over — with a warning, never silently.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

fn default_store_source_enabled() -> bool {
    true
}

/// User-configured third-party extension store index source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreSourceConfig {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default = "default_store_source_enabled")]
    pub enabled: bool,
}

/// A user-created toolbar folder grouping multiple extensions into a hover submenu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionFolder {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub items: Vec<String>,
}

/// Normalizes a folder's persisted icon value. Default `"folder"` and empty strings
/// collapse to `None` so `settings.json` stays clean and omits redundant defaults.
fn normalize_folder_icon(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty() && *s != "folder")
        .map(str::to_owned)
}

fn dedup_preserve_order(items: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::with_capacity(items.len());
    items.retain(|id| seen.insert(id.clone()));
}

fn prune_empty_nested_maps(
    map: &std::collections::HashMap<String, std::collections::HashMap<String, String>>,
) -> std::collections::HashMap<&str, &std::collections::HashMap<String, String>> {
    map.iter()
        .filter(|(_, inner)| !inner.is_empty())
        .map(|(k, v)| (k.as_str(), v))
        .collect()
}

/// Bumped when a change needs migrating rather than merely defaulting.
pub const CURRENT_VERSION: u64 = 1;

pub const CURRENT_PLATFORM: &str = if cfg!(target_os = "windows") {
    "windows"
} else if cfg!(target_os = "macos") {
    "macos"
} else {
    "linux"
};

fn normalize_platform_key(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "windows" | "win" | "win32" => "windows".into(),
        "macos" | "mac" | "darwin" | "osx" => "macos".into(),
        "linux" => "linux".into(),
        other => other.to_owned(),
    }
}

/// Visual feedback mode shown after clicking an action button on the floating toolbar.
/// Serialized as an integer in `settings.json` for forward extensibility:
/// `0` = Off (close immediately without confirmation feedback),
/// `1` = Confirmation Capsule (default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ClickFeedback {
    Off = 0,
    #[default]
    Capsule = 1,
}

impl ClickFeedback {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Off),
            1 => Some(Self::Capsule),
            _ => None,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// Hover delay speed preset for floating action bar button tooltips.
/// Serialized as an integer in synced `settings.json`:
/// `0` = Off, `1` = Fast (300ms), `2` = Normal (600ms), `3` = Slow (1200ms, default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum TooltipSpeed {
    Off = 0,
    Fast = 1,
    Normal = 2,
    #[default]
    Slow = 3,
}

impl TooltipSpeed {
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Off),
            1 => Some(Self::Fast),
            2 => Some(Self::Normal),
            3 => Some(Self::Slow),
            _ => None,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn delay_ms(self) -> Option<f64> {
        match self {
            Self::Off => None,
            Self::Fast => Some(300.0),
            Self::Normal => Some(600.0),
            Self::Slow => Some(1200.0),
        }
    }
}

/// Floating action bar display size preset.
/// Serialized as an integer in machine-local `local/locals.json`:
/// `0` = Compact (36px), `1` = Standard (40px, default), `2` = Large (44px), `3` = Extra Large (48px).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum BarSize {
    Compact = 0,
    #[default]
    Normal = 1,
    Large = 2,
    ExtraLarge = 3,
}

impl BarSize {
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Compact),
            1 => Some(Self::Normal),
            2 => Some(Self::Large),
            3 => Some(Self::ExtraLarge),
            _ => None,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn height_px(self) -> f32 {
        match self {
            Self::Compact => 36.0,
            Self::Normal => 40.0,
            Self::Large => 44.0,
            Self::ExtraLarge => 48.0,
        }
    }
}

/// Overall UI display scale multiplier (like Windows display scaling).
/// Serialized as an integer in machine-local `local/locals.json`:
/// `0` = 100% (default), `1` = 110%, `2` = 120%, `3` = 130%, `4` = 140%, `5` = 150%.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum UiScale {
    #[default]
    Scale100 = 0,
    Scale110 = 1,
    Scale120 = 2,
    Scale130 = 3,
    Scale140 = 4,
    Scale150 = 5,
}

impl UiScale {
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Scale100),
            1 => Some(Self::Scale110),
            2 => Some(Self::Scale120),
            3 => Some(Self::Scale130),
            4 => Some(Self::Scale140),
            5 => Some(Self::Scale150),
            _ => None,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn factor(self) -> f32 {
        match self {
            Self::Scale100 => 1.0,
            Self::Scale110 => 1.1,
            Self::Scale120 => 1.2,
            Self::Scale130 => 1.3,
            Self::Scale140 => 1.4,
            Self::Scale150 => 1.5,
        }
    }

    pub const fn factor_for_u8(raw: u8) -> f32 {
        match Self::from_u8(raw) {
            Some(s) => s.factor(),
            None => 1.0,
        }
    }
}

/// Selected cloud sync provider tab persisted in `local/locals.json` as an integer:
/// `0` = WebDAV (default), `1` = S3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum CloudProvider {
    #[default]
    WebDav = 0,
    S3 = 1,
}

impl CloudProvider {
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::WebDav),
            1 => Some(Self::S3),
            _ => None,
        }
    }

    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WebDav => "webdav",
            Self::S3 => "s3",
        }
    }

    pub fn parse_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "0" | "webdav" => Some(Self::WebDav),
            "1" | "s3" => Some(Self::S3),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Whether selecting text pops the bar by itself. Off means passive mode:
    /// nothing appears until the hotkey is pressed.
    pub auto_trigger: bool,
    /// The clipboard capture tier. The only one that perturbs global state, so
    /// the user gets to refuse it.
    pub clipboard_fallback: bool,
    /// Whether holding the button still pops a paste-flavoured bar. Like
    /// PopClip's long-press trigger; part of the automatic family, so it also
    /// needs `auto_trigger` on.
    pub hold_trigger: bool,
    /// How long the button must be held still, in milliseconds.
    pub hold_trigger_ms: u32,
    pub start_with_windows: bool,
    /// Passive-mode capture hotkey, in `global-hotkey` syntax.
    pub hotkey: String,
    /// Extra vertical space between the selection and the bar, in logical pixels (DIP).
    ///
    /// Added to the built-in gap, and allowed to be negative for anyone who
    /// wants the bar tighter than the default. Bounded so a stray digit in the
    /// file cannot park the bar off the edge of the screen.
    pub bar_offset: i32,
    /// Extra horizontal offset for the action bar, in logical pixels (DIP).
    pub bar_offset_x: i32,
    /// Display-and-composition order of extensions, by identifier. Extensions
    /// missing from the list sort after it, alphabetically; unknown names are
    /// kept so the list survives installs and uninstalls.
    pub extension_order: Vec<String>,
    /// Identifiers the user has turned off. The file on disk stays untouched;
    /// this is the switch, not a deletion.
    pub disabled_extensions: Vec<String>,
    /// Option values the user has set, by extension identifier then option
    /// identifier. Anything absent uses the option's declared default.
    pub extension_options:
        std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    /// Secret extension option values (`OptionType::Secret`), persisted separately
    /// in `local/secrets.json` so `settings.json` never contains API keys.
    pub secret_extension_options:
        std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    /// Machine-local extension option values (currently `OptionType::Path`),
    /// stored under `local/locals.json` and excluded from sync/backups.
    pub local_extension_options:
        std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    /// Online update source URLs for extensions installed via online packages.
    pub extension_sources: std::collections::HashMap<String, String>,
    /// Custom icon or display overrides for extensions (ext_id -> icon_name or "text").
    pub extension_icons: std::collections::HashMap<String, String>,
    /// User-created folders grouping extensions into vertical hover submenus.
    pub extension_folders: Vec<ExtensionFolder>,
    /// List of application capture strategy rules for the current OS.
    pub app_rules: Vec<mioclip_core::AppRule>,
    /// Application rules belonging to other operating systems, preserved across
    /// load/save/sync so multi-OS backups never overwrite each other.
    pub other_platform_app_rules: std::collections::HashMap<String, Vec<mioclip_core::AppRule>>,
    /// List of website / domain rules excluded from automatic selection popup.
    pub excluded_urls: Vec<String>,
    /// UI Theme mode: 0 = System, 1 = Dark, 2 = Light.
    pub theme: u8,
    /// UI Language: 0 = System, 1 = Zh, 2 = En.
    pub language: u8,
    /// Toolbar click feedback mode: 0 = Off, 1 = Confirmation Capsule (default).
    pub click_feedback: ClickFeedback,
    /// Toolbar button tooltip delay speed: 0 = Off, 1 = Fast (300ms), 2 = Normal (600ms), 3 = Slow (1200ms, default).
    pub tooltip_speed: TooltipSpeed,
    /// Toolbar display size preset: 0 = Compact (36px), 1 = Standard (40px, default), 2 = Large (44px), 3 = Extra Large (48px).
    pub bar_size: BarSize,
    /// Maximum visible toolbar items before collapsing overflow into `...` (0 = unlimited, or 4..=30; stored in `local/locals.json`).
    pub bar_max_items: u32,
    /// Overall UI display scale multiplier: 0 = 100% (default), 1 = 110%, 2 = 120%, 3 = 130%, 4 = 140%, 5 = 150% (stored in `local/locals.json`).
    pub ui_scale: UiScale,
    /// Selected cloud sync provider tab: 0 = WebDAV (default), 1 = S3 (stored in `local/locals.json`).
    pub cloud_provider: CloudProvider,
    /// When `true`, records `INFO`/`DEBUG` diagnostic logs (console.log, script stderr, timings).
    /// Stored strictly in `local/locals.json`; default `false` (only `WARN`/`ERROR` recorded).
    pub verbose_diagnostic_log: bool,
    /// Machine-local/per-OS extension app filters (empty when unused; pruned from `settings.json`).
    pub extension_app_filters: std::collections::HashMap<String, ExtensionAppFilter>,
    /// User-configured third-party extension store sources (synced in `settings.json`).
    pub store_sources: Vec<StoreSourceConfig>,
    /// Preserved extension app filters belonging to other operating systems.
    pub other_platform_extension_app_filters:
        std::collections::HashMap<String, std::collections::HashMap<String, ExtensionAppFilter>>,
    /// Every key we did not recognise, preserved as-is.
    pub extra: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_trigger: true,
            clipboard_fallback: true,
            hold_trigger: true,
            // PopClip's default; documented in their guide as the threshold
            // after which a still hold pops the bar.
            hold_trigger_ms: 500,
            start_with_windows: false,
            // Ctrl+Alt+C, the obvious choice, is already taken by several
            // common screenshot and dictionary tools on a Chinese Windows
            // install. Any default can collide, so the UI reports it when this
            // one does rather than failing quietly.
            hotkey: "Ctrl+Alt+Q".into(),
            bar_offset: 0,
            bar_offset_x: 0,
            extension_order: vec![
                "mioclip.open-link".into(),
                "mioclip.search".into(),
                "mioclip.copy".into(),
                "mioclip.paste".into(),
                "mioclip.upper".into(),
                "mioclip.lower".into(),
            ],
            disabled_extensions: vec!["mioclip.upper".into(), "mioclip.lower".into()],
            extension_options: std::collections::HashMap::new(),
            secret_extension_options: std::collections::HashMap::new(),
            local_extension_options: std::collections::HashMap::new(),
            extension_sources: std::collections::HashMap::new(),
            extension_icons: std::collections::HashMap::new(),
            extension_folders: Vec::new(),
            app_rules: Vec::new(),
            other_platform_app_rules: std::collections::HashMap::new(),
            excluded_urls: Vec::new(),
            theme: 0,
            language: 0,
            click_feedback: ClickFeedback::default(),
            tooltip_speed: TooltipSpeed::default(),
            bar_size: BarSize::default(),
            bar_max_items: 0,
            ui_scale: UiScale::default(),
            cloud_provider: CloudProvider::default(),
            verbose_diagnostic_log: false,
            extension_app_filters: std::collections::HashMap::new(),
            store_sources: Vec::new(),
            other_platform_extension_app_filters: std::collections::HashMap::new(),
            extra: Map::new(),
        }
    }
}

/// Keys this build owns. Anything else in the file belongs to `extra`.
const KNOWN: &[&str] = &[
    "version",
    "auto trigger",
    "clipboard fallback",
    "start with windows",
    "hotkey",
    "bar offset",
    "bar offset x",
    "hold trigger",
    "hold trigger ms",
    "extension order",
    "disabled extensions",
    "extension options",
    "secret extension options",
    "local extension options",
    "extension sources",
    "extension icons",
    "extension folders",
    "app rules",
    "excluded urls",
    "theme",
    "language",
    "click feedback",
    "tooltip speed",
    "bar size",
    "bar max items",
    "ui scale",
    "cloud provider",
    "verbose diagnostic log",
    "extension app filters",
    "store sources",
];

/// How far the bar may be pushed from the selection, either way.
const MAX_BAR_OFFSET: i64 = 200;
/// Bounds for the long-press threshold: below 150 ms the bar would fire on
/// ordinary pauses, above 2 s nobody would wait for it.
const MIN_HOLD_MS: u32 = 150;
const MAX_HOLD_MS: u32 = 2_000;

/// Minimum and maximum finite limits for `bar max items` (`0` means unlimited).
pub const BAR_MAX_ITEMS_MIN: u32 = 4;
pub const BAR_MAX_ITEMS_MAX: u32 = 30;

/// Returns whether `v` is a valid `bar max items` value (`0` = unlimited, or `4..=30`).
pub fn is_valid_bar_max_items(v: u32) -> bool {
    v == 0 || (BAR_MAX_ITEMS_MIN..=BAR_MAX_ITEMS_MAX).contains(&v)
}

/// Per-extension app filter mode configured by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtensionAppFilterMode {
    #[default]
    All,
    Only,
    Exclude,
}

/// Per-extension user app filter (`only` whitelist or `exclude` blacklist).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct ExtensionAppFilter {
    #[serde(default)]
    pub mode: ExtensionAppFilterMode,
    #[serde(default)]
    pub apps: Vec<String>,
}

impl ExtensionAppFilter {
    /// Returns true when this filter actively restricts which apps show the extension.
    pub fn is_active(&self) -> bool {
        self.mode != ExtensionAppFilterMode::All && !self.apps.is_empty()
    }

    /// Trims, lowercases, and deduplicates `apps` in place while preserving order.
    pub fn normalize(&mut self) {
        let mut seen = std::collections::HashSet::new();
        let mut clean = Vec::with_capacity(self.apps.len());
        for raw in &self.apps {
            let norm = raw.trim().to_ascii_lowercase();
            if !norm.is_empty() && seen.insert(norm.clone()) {
                clean.push(norm);
            }
        }
        self.apps = clean;
    }
}

/// Special value indicating an extension should force-display its text title.
pub const CUSTOM_ICON_TEXT: &str = "text";
/// Alias for force-displaying text title (no icon).
pub const CUSTOM_ICON_NONE: &str = "none";

impl Settings {
    /// Cleanly remove all persisted configurations associated with an extension ID.
    pub fn remove_extension(&mut self, id: &str) {
        self.extension_order.retain(|x| x != id);
        self.disabled_extensions.retain(|x| x != id);
        self.extension_options.remove(id);
        self.secret_extension_options.remove(id);
        self.local_extension_options.remove(id);
        self.extension_sources.remove(id);
        self.extension_icons.remove(id);
        self.extension_app_filters.remove(id);
        for map in self.other_platform_extension_app_filters.values_mut() {
            map.remove(id);
        }
        for folder in &mut self.extension_folders {
            folder.items.retain(|x| x != id);
        }
    }

    /// Returns syncable extension options overlaid with secret and machine-local (`Path`) options.
    pub fn merged_extension_options(
        &self,
    ) -> std::collections::HashMap<String, std::collections::HashMap<String, String>> {
        let mut merged = self.extension_options.clone();
        for (ext_id, secret_opts) in &self.secret_extension_options {
            merged
                .entry(ext_id.clone())
                .or_default()
                .extend(secret_opts.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        for (ext_id, local_opts) in &self.local_extension_options {
            merged
                .entry(ext_id.clone())
                .or_default()
                .extend(local_opts.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        merged
    }

    /// Returns syncable + secret + machine-local options merged for a single extension ID.
    pub fn merged_extension_options_for(
        &self,
        id: &str,
    ) -> Option<std::collections::HashMap<String, String>> {
        let synced = self.extension_options.get(id);
        let secret = self.secret_extension_options.get(id);
        let local = self.local_extension_options.get(id);
        if synced.is_none() && secret.is_none() && local.is_none() {
            return None;
        }
        let mut out = synced.cloned().unwrap_or_default();
        if let Some(secret_opts) = secret {
            out.extend(secret_opts.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if let Some(local_opts) = local {
            out.extend(local_opts.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        Some(out)
    }
}

impl Settings {
    /// Read settings out of a parsed JSON object.
    ///
    /// A key of the wrong type falls back to the default and says so. Refusing
    /// to start over one bad value would be the wrong trade for a tray app the
    /// user expects to be running already.
    pub fn from_value(value: &Value) -> (Self, Vec<String>) {
        let (settings, warnings, _) = Self::from_value_with_migration(value);
        (settings, warnings)
    }

    fn from_value_with_migration(value: &Value) -> (Self, Vec<String>, bool) {
        let mut settings = Self::default();
        let mut warnings = Vec::new();

        let Some(map) = value.as_object() else {
            warnings.push("settings file is not a JSON object; using defaults".into());
            return (settings, warnings, false);
        };

        if let Some(version) = map.get("version").and_then(Value::as_u64)
            && version > CURRENT_VERSION
        {
            warnings.push(format!(
                "settings were written by a newer version ({version} > {CURRENT_VERSION}); \
                 unknown keys will be preserved but not honoured"
            ));
        }

        let mut boolean = |key: &str, target: &mut bool| match map.get(key) {
            None => {}
            Some(Value::Bool(b)) => *target = *b,
            Some(other) => warnings.push(format!(
                "{key:?} should be true or false, found {other}; using {target}"
            )),
        };
        boolean("auto trigger", &mut settings.auto_trigger);
        boolean("clipboard fallback", &mut settings.clipboard_fallback);
        boolean("start with windows", &mut settings.start_with_windows);
        boolean("hold trigger", &mut settings.hold_trigger);
        boolean(
            "verbose diagnostic log",
            &mut settings.verbose_diagnostic_log,
        );

        let mut string_list = |key: &str, target: &mut Vec<String>| match map.get(key) {
            None => {}
            Some(Value::Array(items)) => {
                let mut names = Vec::new();
                for item in items {
                    match item.as_str() {
                        Some(name) => names.push(name.to_string()),
                        None => {
                            warnings.push(format!(
                                "{key:?} should hold strings, found {item}; skipping that entry"
                            ));
                        }
                    }
                }
                target.clone_from(&names);
            }
            Some(other) => warnings.push(format!(
                "{key:?} should be a list of strings, found {other}; using the previous value"
            )),
        };
        string_list("extension order", &mut settings.extension_order);
        string_list("disabled extensions", &mut settings.disabled_extensions);
        dedup_preserve_order(&mut settings.extension_order);
        dedup_preserve_order(&mut settings.disabled_extensions);

        match map.get("app rules") {
            Some(Value::Object(by_os)) => {
                for (os_key, rules_val) in by_os {
                    if let Ok(rules) =
                        serde_json::from_value::<Vec<mioclip_core::AppRule>>(rules_val.clone())
                    {
                        let norm = normalize_platform_key(os_key);
                        if norm == CURRENT_PLATFORM {
                            settings.app_rules = rules;
                        } else {
                            settings.other_platform_app_rules.insert(norm, rules);
                        }
                    }
                }
            }
            Some(rules_val @ Value::Array(_)) => {
                if let Ok(rules) =
                    serde_json::from_value::<Vec<mioclip_core::AppRule>>(rules_val.clone())
                {
                    settings.app_rules = rules;
                }
            }
            _ => {}
        }
        string_list("excluded urls", &mut settings.excluded_urls);

        if let Some(Value::Object(by_os)) = map.get("extension app filters") {
            for (os_key, per_ext_val) in by_os {
                let Some(per_ext_obj) = per_ext_val.as_object() else {
                    continue;
                };
                let mut parsed_bucket = std::collections::HashMap::new();
                for (ext_id, f_val) in per_ext_obj {
                    if let Ok(mut filter) =
                        serde_json::from_value::<ExtensionAppFilter>(f_val.clone())
                    {
                        filter.normalize();
                        if filter.is_active() {
                            parsed_bucket.insert(ext_id.clone(), filter);
                        }
                    }
                }
                if parsed_bucket.is_empty() {
                    continue;
                }
                let norm = normalize_platform_key(os_key);
                if norm == CURRENT_PLATFORM {
                    settings.extension_app_filters = parsed_bucket;
                } else {
                    settings
                        .other_platform_extension_app_filters
                        .insert(norm, parsed_bucket);
                }
            }
        }

        Self::parse_extension_options_map(
            map,
            "extension options",
            &mut settings.extension_options,
            &mut warnings,
        );
        Self::parse_extension_options_map(
            map,
            "secret extension options",
            &mut settings.secret_extension_options,
            &mut warnings,
        );
        Self::parse_extension_options_map(
            map,
            "local extension options",
            &mut settings.local_extension_options,
            &mut warnings,
        );

        match map.get("extension sources") {
            None => {}
            Some(Value::Object(sources)) => {
                for (id, url_val) in sources {
                    if let Some(url_str) = url_val.as_str() {
                        settings
                            .extension_sources
                            .insert(id.clone(), url_str.to_string());
                    }
                }
            }
            Some(other) => warnings.push(format!(
                "\"extension sources\" should be an object of strings, found {other}"
            )),
        }

        match map.get("extension icons") {
            None => {}
            Some(Value::Object(icons)) => {
                for (id, icon_val) in icons {
                    if let Some(icon_str) = icon_val.as_str() {
                        settings
                            .extension_icons
                            .insert(id.clone(), icon_str.to_string());
                    }
                }
            }
            Some(other) => warnings.push(format!(
                "\"extension icons\" should be an object of strings, found {other}"
            )),
        }

        match map.get("extension folders") {
            None => {}
            Some(Value::Array(items)) => {
                for item in items {
                    match serde_json::from_value::<ExtensionFolder>(item.clone()) {
                        Ok(mut folder) if !folder.id.trim().is_empty() => {
                            let mut seen = std::collections::HashSet::new();
                            folder.items.retain(|id| seen.insert(id.clone()));
                            settings.extension_folders.push(folder);
                        }
                        _ => warnings.push(format!(
                            "\"extension folders\" contains invalid entry {item}; skipping it"
                        )),
                    }
                }
            }
            Some(other) => warnings.push(format!(
                "\"extension folders\" should be an array of objects, found {other}"
            )),
        }

        match map.get("store sources") {
            None => {}
            Some(Value::Array(items)) => {
                let mut seen_ids = std::collections::HashSet::new();
                for item in items {
                    match serde_json::from_value::<StoreSourceConfig>(item.clone()) {
                        Ok(mut src) => {
                            src.id = src.id.trim().to_owned();
                            src.name = src.name.trim().to_owned();
                            src.url = src.url.trim().to_owned();
                            if src.id.is_empty()
                                || src.id.eq_ignore_ascii_case("official")
                                || src.name.is_empty()
                                || src.url.is_empty()
                            {
                                warnings.push(format!(
                                    "\"store sources\" contains invalid or reserved entry {item}; skipping it"
                                ));
                                continue;
                            }
                            if seen_ids.insert(src.id.clone()) {
                                settings.store_sources.push(src);
                            }
                        }
                        Err(_) => warnings.push(format!(
                            "\"store sources\" contains invalid entry {item}; skipping it"
                        )),
                    }
                }
            }
            Some(other) => warnings.push(format!(
                "\"store sources\" should be an array of objects, found {other}"
            )),
        }

        match map.get("hotkey") {
            None => {}
            Some(Value::String(s)) => settings.hotkey = s.trim().to_string(),
            Some(other) => warnings.push(format!(
                "\"hotkey\" should be a string, found {other}; using {:?}",
                settings.hotkey
            )),
        }

        match map.get("hold trigger ms") {
            None => {}
            Some(Value::Number(n)) => match n.as_u64() {
                Some(v) if (MIN_HOLD_MS as u64..=MAX_HOLD_MS as u64).contains(&v) => {
                    settings.hold_trigger_ms = v as u32
                }
                Some(v) => warnings.push(format!(
                    "\"hold trigger ms\" of {v} is outside {MIN_HOLD_MS}..={MAX_HOLD_MS}; using {}",
                    settings.hold_trigger_ms
                )),
                None => warnings.push(format!(
                    "\"hold trigger ms\" should be a whole number, found {n}; using {}",
                    settings.hold_trigger_ms
                )),
            },
            Some(other) => warnings.push(format!(
                "\"hold trigger ms\" should be a number, found {other}; using {}",
                settings.hold_trigger_ms
            )),
        }

        match map.get("bar offset") {
            None => {}
            Some(Value::Number(n)) => match n.as_i64() {
                Some(v) if v.abs() <= MAX_BAR_OFFSET => settings.bar_offset = v as i32,
                Some(v) => warnings.push(format!(
                    "\"bar offset\" of {v} is beyond ±{MAX_BAR_OFFSET}; using {}",
                    settings.bar_offset
                )),
                None => warnings.push(format!(
                    "\"bar offset\" should be a whole number, found {n}; using {}",
                    settings.bar_offset
                )),
            },
            Some(other) => warnings.push(format!(
                "\"bar offset\" should be a number, found {other}; using {}",
                settings.bar_offset
            )),
        }

        match map.get("bar offset x") {
            None => {}
            Some(Value::Number(n)) => match n.as_i64() {
                Some(v) if v.abs() <= MAX_BAR_OFFSET => settings.bar_offset_x = v as i32,
                Some(v) => warnings.push(format!(
                    "\"bar offset x\" of {v} is beyond ±{MAX_BAR_OFFSET}; using {}",
                    settings.bar_offset_x
                )),
                None => warnings.push(format!(
                    "\"bar offset x\" should be a whole number, found {n}; using {}",
                    settings.bar_offset_x
                )),
            },
            Some(other) => warnings.push(format!(
                "\"bar offset x\" should be a number, found {other}; using {}",
                settings.bar_offset_x
            )),
        }

        match map.get("theme") {
            None => {}
            Some(Value::Number(n)) => match n.as_u64() {
                Some(v @ 0..=2) => settings.theme = v as u8,
                _ => warnings.push(format!(
                    "\"theme\" should be 0 (System), 1 (Dark), or 2 (Light), found {n}; using {}",
                    settings.theme
                )),
            },
            Some(other) => warnings.push(format!(
                "\"theme\" should be an integer, found {other}; using {}",
                settings.theme
            )),
        }

        match map.get("language") {
            None => {}
            Some(Value::Number(n)) => match n.as_u64() {
                Some(v @ 0..=2) => settings.language = v as u8,
                _ => warnings.push(format!(
                    "\"language\" should be 0 (System), 1 (Chinese), or 2 (English), found {n}; using {}",
                    settings.language
                )),
            },
            Some(other) => warnings.push(format!(
                "\"language\" should be an integer, found {other}; using {}",
                settings.language
            )),
        }

        match map.get("click feedback") {
            None => {}
            Some(Value::Number(n)) => match n
                .as_u64()
                .and_then(|v| u8::try_from(v).ok())
                .and_then(ClickFeedback::from_u8)
            {
                Some(mode) => settings.click_feedback = mode,
                None => warnings.push(format!(
                    "\"click feedback\" should be 0 (Off) or 1 (Capsule), found {n}; using {}",
                    settings.click_feedback.as_u8()
                )),
            },
            Some(other) => warnings.push(format!(
                "\"click feedback\" should be an integer, found {other}; using {}",
                settings.click_feedback.as_u8()
            )),
        }

        match map.get("tooltip speed") {
            None => {}
            Some(Value::Number(n)) => match n
                .as_u64()
                .and_then(|v| u8::try_from(v).ok())
                .and_then(TooltipSpeed::from_u8)
            {
                Some(speed) => settings.tooltip_speed = speed,
                None => warnings.push(format!(
                    "\"tooltip speed\" should be 0 (Off), 1 (Fast), 2 (Normal) or 3 (Slow), found {n}; using {}",
                    settings.tooltip_speed.as_u8()
                )),
            },
            Some(other) => warnings.push(format!(
                "\"tooltip speed\" should be an integer, found {other}; using {}",
                settings.tooltip_speed.as_u8()
            )),
        }

        match map.get("bar size") {
            None => {}
            Some(Value::Number(n)) => match n
                .as_u64()
                .and_then(|v| u8::try_from(v).ok())
                .and_then(BarSize::from_u8)
            {
                Some(size) => settings.bar_size = size,
                None => warnings.push(format!(
                    "\"bar size\" should be 0 (Compact), 1 (Normal), 2 (Large) or 3 (ExtraLarge), found {n}; using {}",
                    settings.bar_size.as_u8()
                )),
            },
            Some(other) => warnings.push(format!(
                "\"bar size\" should be an integer, found {other}; using {}",
                settings.bar_size.as_u8()
            )),
        }

        match map.get("bar max items") {
            None => {}
            Some(Value::Number(n)) => match n
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&v| is_valid_bar_max_items(v))
            {
                Some(limit) => settings.bar_max_items = limit,
                None => warnings.push(format!(
                    "\"bar max items\" should be 0 (unlimited) or {BAR_MAX_ITEMS_MIN}..={BAR_MAX_ITEMS_MAX}, found {n}; using 0"
                )),
            },
            Some(other) => warnings.push(format!(
                "\"bar max items\" should be an integer, found {other}; using 0"
            )),
        }

        match map.get("ui scale") {
            None => {}
            Some(Value::Number(n)) => match n
                .as_u64()
                .and_then(|v| u8::try_from(v).ok())
                .and_then(UiScale::from_u8)
            {
                Some(scale) => settings.ui_scale = scale,
                None => warnings.push(format!(
                    "\"ui scale\" should be 0 (100%) to 5 (150%), found {n}; using {}",
                    settings.ui_scale.as_u8()
                )),
            },
            Some(other) => warnings.push(format!(
                "\"ui scale\" should be an integer, found {other}; using {}",
                settings.ui_scale.as_u8()
            )),
        }

        match map.get("cloud provider") {
            None => {}
            Some(Value::Number(n)) => match n
                .as_u64()
                .and_then(|v| u8::try_from(v).ok())
                .and_then(CloudProvider::from_u8)
            {
                Some(mode) => settings.cloud_provider = mode,
                None => warnings.push(format!(
                    "\"cloud provider\" should be 0 (WebDAV) or 1 (S3), found {n}; using {}",
                    settings.cloud_provider.as_u8()
                )),
            },
            Some(other) => warnings.push(format!(
                "\"cloud provider\" should be an integer, found {other}; using {}",
                settings.cloud_provider.as_u8()
            )),
        }

        settings.extra = map
            .iter()
            .filter(|(k, _)| !KNOWN.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let migrated_folder_icons = Self::migrate_legacy_folder_icons(&mut settings);

        (settings, warnings, migrated_folder_icons)
    }

    fn parse_nested_string_map(
        per_extension: &Map<String, Value>,
        label: &str,
        target: &mut std::collections::HashMap<String, std::collections::HashMap<String, String>>,
        warnings: &mut Vec<String>,
    ) {
        for (extension, value) in per_extension {
            let Value::Object(fields) = value else {
                warnings.push(format!(
                    "{label}.{extension:?} should hold string values; skipping it"
                ));
                continue;
            };
            let entry = target.entry(extension.clone()).or_default();
            for (key, value) in fields {
                match value.as_str() {
                    Some(text) => {
                        entry.insert(key.clone(), text.to_string());
                    }
                    None => warnings.push(format!(
                        "{label}.{extension:?}.{key:?} should be a string; skipping it"
                    )),
                }
            }
        }
    }

    fn parse_extension_options_map(
        map: &Map<String, Value>,
        key_name: &str,
        target: &mut std::collections::HashMap<String, std::collections::HashMap<String, String>>,
        warnings: &mut Vec<String>,
    ) {
        match map.get(key_name) {
            None => {}
            Some(Value::Object(per_extension)) => {
                Self::parse_nested_string_map(per_extension, key_name, target, warnings);
            }
            Some(other) => warnings.push(format!(
                "{key_name:?} should be an object of objects, found {other}"
            )),
        }
    }

    pub fn to_value(&self) -> Value {
        let mut by_os = Map::new();
        for (os_key, rules) in &self.other_platform_app_rules {
            if let Ok(val) = serde_json::to_value(rules) {
                by_os.insert(os_key.clone(), val);
            }
        }
        if let Ok(val) = serde_json::to_value(&self.app_rules) {
            by_os.insert(CURRENT_PLATFORM.to_owned(), val);
        }
        let app_rules_val = Value::Object(by_os);

        let mut map = match json!({
            "version": CURRENT_VERSION,
            "auto trigger": self.auto_trigger,
            "clipboard fallback": self.clipboard_fallback,
            "start with windows": self.start_with_windows,
            "hotkey": self.hotkey,
            "bar offset": self.bar_offset,
            "bar offset x": self.bar_offset_x,
            "hold trigger": self.hold_trigger,
            "hold trigger ms": self.hold_trigger_ms,
            "extension order": self.extension_order,
            "disabled extensions": self.disabled_extensions,
            "extension options": prune_empty_nested_maps(&self.extension_options),
            "local extension options": prune_empty_nested_maps(&self.local_extension_options),
            "extension sources": self.extension_sources,
            "extension icons": self.extension_icons,
            "extension folders": self.extension_folders,
            "app rules": app_rules_val,
            "excluded urls": self.excluded_urls,
            "theme": self.theme,
            "language": self.language,
            "click feedback": self.click_feedback.as_u8(),
            "tooltip speed": self.tooltip_speed.as_u8(),
            "bar size": self.bar_size.as_u8(),
            "bar max items": self.bar_max_items,
            "ui scale": self.ui_scale.as_u8(),
            "cloud provider": self.cloud_provider.as_u8(),
            "verbose diagnostic log": self.verbose_diagnostic_log,
        }) {
            Value::Object(map) => map,
            _ => unreachable!("json! of an object literal"),
        };
        // Appended last, and never allowed to shadow a key we own: a stale
        // value from a future version must not override this build's answer.
        let mut filters_by_os = Map::new();
        for (os_key, bucket) in &self.other_platform_extension_app_filters {
            let active: Map<String, Value> = bucket
                .iter()
                .filter(|(_, f)| f.is_active())
                .filter_map(|(id, f)| serde_json::to_value(f).ok().map(|v| (id.clone(), v)))
                .collect();
            if !active.is_empty() {
                filters_by_os.insert(os_key.clone(), Value::Object(active));
            }
        }
        let current_filters: Map<String, Value> = self
            .extension_app_filters
            .iter()
            .filter(|(_, f)| f.is_active())
            .filter_map(|(id, f)| serde_json::to_value(f).ok().map(|v| (id.clone(), v)))
            .collect();
        if !current_filters.is_empty() {
            filters_by_os.insert(CURRENT_PLATFORM.to_owned(), Value::Object(current_filters));
        }
        if !filters_by_os.is_empty() {
            map.insert("extension app filters".into(), Value::Object(filters_by_os));
        }

        if !self.store_sources.is_empty() {
            map.insert(
                "store sources".into(),
                serde_json::to_value(&self.store_sources).unwrap_or_else(|_| json!([])),
            );
        }

        for (key, value) in &self.extra {
            map.entry(key.clone()).or_insert_with(|| value.clone());
        }
        Value::Object(map)
    }

    /// Only these keys may cross devices. Visual display preferences
    /// (`theme`, `accent`, `window material`, `ui scale`, `bar size`, `bar offset`, `bar offset x`)
    /// and machine-local keys (`hotkey`, `shortcut enabled`, `start with windows`,
    /// `silent start`, `update priority`, `local extension options`) stay in `local/locals.json`.
    /// `secret extension options` are persisted separately in `local/secrets.json`.
    fn shared(key: &str) -> bool {
        matches!(
            key,
            "version"
                | "auto trigger"
                | "clipboard fallback"
                | "hold trigger"
                | "hold trigger ms"
                | "extension order"
                | "disabled extensions"
                | "extension options"
                | "extension sources"
                | "extension icons"
                | "extension folders"
                | "store sources"
                | "app rules"
                | "extension app filters"
                | "excluded urls"
                | "language"
                | "click feedback"
                | "tooltip speed"
        )
    }

    fn locals_path(settings_path: &Path) -> PathBuf {
        settings_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join("local")
            .join("locals.json")
    }

    fn secrets_path(settings_path: &Path) -> PathBuf {
        settings_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join("local")
            .join("secrets.json")
    }

    /// Plaintext serialized contents of `local/secrets.json` (used by portable backup exports).
    pub fn secret_value(&self) -> Value {
        serde_json::to_value(prune_empty_nested_maps(&self.secret_extension_options))
            .unwrap_or_else(|_| json!({}))
    }

    /// Encrypted/keychain-backed representation of `local/secrets.json` for writing to disk.
    pub fn protected_secret_value(&self) -> Value {
        Self::protect_secret_json_value(&self.secret_value())
    }

    /// Protects all nested string values in a `secrets.json` object using the OS secret backend.
    pub fn protect_secret_json_value(raw: &Value) -> Value {
        let Some(outer) = raw.as_object() else {
            return json!({});
        };
        let mut out = Map::new();
        for (ext_id, entry) in outer {
            let Some(inner) = entry.as_object() else {
                continue;
            };
            let mut enc_inner = Map::new();
            for (k, v) in inner {
                if let Some(plain) = v.as_str()
                    && !plain.is_empty()
                {
                    let enc = mioclip_core::secret::protect_named_secret(
                        &format!("ext:{ext_id}:{k}"),
                        plain,
                    );
                    enc_inner.insert(k.clone(), Value::String(enc));
                }
            }
            if !enc_inner.is_empty() {
                out.insert(ext_id.clone(), Value::Object(enc_inner));
            }
        }
        Value::Object(out)
    }

    fn disk_secrets_match(&self, path: &Path) -> bool {
        let Ok(raw) = std::fs::read(path) else {
            return false;
        };
        let Ok(Value::Object(outer)) = serde_json::from_slice::<Value>(&raw) else {
            return false;
        };
        let expected = prune_empty_nested_maps(&self.secret_extension_options);
        if outer.len() != expected.len() {
            return false;
        }
        for (ext_id, entry) in outer {
            let Some(exp_inner) = expected.get(ext_id.as_str()) else {
                return false;
            };
            let Some(inner) = entry.as_object() else {
                return false;
            };
            if inner.len() != exp_inner.len() {
                return false;
            }
            for (k, v) in inner {
                let Some(stored) = v.as_str() else {
                    return false;
                };
                if !mioclip_core::secret::is_protected(stored) {
                    return false;
                }
                let Some(exp_plain) = exp_inner.get(k) else {
                    return false;
                };
                if mioclip_core::secret::unprotect_secret(stored) != *exp_plain {
                    return false;
                }
            }
        }
        true
    }

    /// The only export intended for synchronization.
    pub fn sync_value(&self) -> Value {
        let mut value = self.to_value();
        value
            .as_object_mut()
            .unwrap()
            .retain(|key, _| Self::shared(key));
        value
    }

    fn local_value(&self) -> Value {
        let mut value = self.to_value();
        value
            .as_object_mut()
            .unwrap()
            .retain(|key, _| !Self::shared(key) && key != "secret extension options");
        value
    }

    fn combine(mut shared: Value, local: Value) -> Value {
        let map = shared.as_object_mut().unwrap();
        map.retain(|key, _| Self::shared(key));
        if let Value::Object(local) = local {
            map.extend(
                local
                    .into_iter()
                    .filter(|(key, _)| !Self::shared(key) && key != "secret extension options"),
            );
        }
        shared
    }

    // =========================================================================
    // TEMPORARY LEGACY MIGRATIONS
    // Safe to delete this entire block (plus `mod legacy_migration_tests`) once
    // pre-v0.4.0 installations and backups have cycled out.
    // =========================================================================

    /// Temporary v0.2.0 -> v0.3.0 migration:
    /// Copies legacy toolbar geometry keys (`bar size`, `bar offset`, `bar offset x`)
    /// from pre-0.3.0 `settings.json` into `local/locals.json` when absent in `local`.
    const LEGACY_SHARED_BAR_KEYS: [&str; 3] = ["bar size", "bar offset", "bar offset x"];
    const LEGACY_FOLDER_ID_PREFIX: &str = "mioclip.folder.";

    fn migrate_v020_bar_keys_to_local(shared: &Value, local: &mut Value) -> bool {
        let is_legacy_schema = shared.get("version").and_then(Value::as_u64).unwrap_or(1) <= 1;
        if !is_legacy_schema {
            return false;
        }
        let Some(shared_obj) = shared.as_object() else {
            return false;
        };
        if !local.is_object() {
            *local = json!({});
        }
        let local_obj = local.as_object_mut().expect("local is object");
        let mut migrated = false;
        for key in Self::LEGACY_SHARED_BAR_KEYS {
            if !local_obj.contains_key(key)
                && let Some(val) = shared_obj.get(key)
            {
                local_obj.insert(key.to_owned(), val.clone());
                migrated = true;
            }
        }
        migrated
    }

    /// Temporary pre-v0.3.1 migration:
    /// Moves legacy folder icon overrides out of `extension_icons` into `folder.icon`,
    /// collapses redundant default `"folder"` / empty strings to `None`, and drops
    /// orphaned `mioclip.folder.*` entries from `extension_icons`.
    fn migrate_legacy_folder_icons(settings: &mut Settings) -> bool {
        let mut migrated = false;
        for folder in &mut settings.extension_folders {
            if let Some(legacy) = settings.extension_icons.remove(&folder.id) {
                migrated = true;
                if !legacy.trim().is_empty() {
                    folder.icon = normalize_folder_icon(Some(&legacy));
                } else {
                    folder.icon = normalize_folder_icon(folder.icon.as_deref());
                }
            } else {
                let normalized = normalize_folder_icon(folder.icon.as_deref());
                if normalized != folder.icon {
                    folder.icon = normalized;
                    migrated = true;
                }
            }
        }
        let before = settings.extension_icons.len();
        settings
            .extension_icons
            .retain(|id, _| !id.starts_with(Self::LEGACY_FOLDER_ID_PREFIX));
        if settings.extension_icons.len() != before {
            migrated = true;
        }
        migrated
    }

    // =========================================================================
    // END TEMPORARY LEGACY MIGRATIONS
    // =========================================================================

    pub fn load(path: &Path) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        let shared = Self::read_file(path, &mut warnings);
        let mut local = Self::read_file(&Self::locals_path(path), &mut warnings);
        let migrated_v020 = Self::migrate_v020_bar_keys_to_local(&shared, &mut local);
        let (mut settings, validation, migrated_folder_icons) =
            Self::from_value_with_migration(&Self::combine(shared, local));
        warnings.extend(validation);
        if let Value::Object(secrets_obj) =
            Self::read_file(&Self::secrets_path(path), &mut warnings)
        {
            Self::parse_nested_string_map(
                &secrets_obj,
                "secrets.json",
                &mut settings.secret_extension_options,
                &mut warnings,
            );
            for inner in settings.secret_extension_options.values_mut() {
                for val in inner.values_mut() {
                    *val = mioclip_core::secret::unprotect_secret(val);
                }
                inner.retain(|_, v| !v.is_empty());
            }
            settings
                .secret_extension_options
                .retain(|_, inner| !inner.is_empty());
        }
        if migrated_v020 {
            if let Err(e) = Self::write_file(&Self::locals_path(path), &settings.local_value()) {
                warnings.push(format!("failed to persist migrated local settings: {e}"));
            }
            if let Err(e) = Self::write_file(path, &settings.sync_value()) {
                warnings.push(format!("failed to clean migrated keys from settings: {e}"));
            }
        } else if migrated_folder_icons
            && let Err(e) = Self::write_file(path, &settings.sync_value())
        {
            warnings.push(format!(
                "failed to clean migrated folder icons from settings: {e}"
            ));
        }
        (settings, warnings)
    }

    fn read_file(path: &Path, warnings: &mut Vec<String>) -> Value {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return json!({}),
            Err(e) => {
                warnings.push(format!("could not read {}: {e}", path.display()));
                return json!({});
            }
        };

        match serde_json::from_str::<Value>(&text) {
            Ok(value @ Value::Object(_)) => value,
            Ok(_) => {
                warnings.push(format!("{} must contain a JSON object", path.display()));
                json!({})
            }
            Err(e) => {
                // Keep the bad file. It is the user's configuration, and the
                // only copy of whatever they typed that we failed to parse.
                let backup = path.with_extension("json.bad");
                let moved = std::fs::rename(path, &backup).is_ok();
                let mut warning = format!("{} is not valid JSON: {e}", path.display());
                if moved {
                    warning.push_str(&format!("; moved to {}", backup.display()));
                }
                warnings.push(warning);
                json!({})
            }
        }
    }

    /// Each file is replaced atomically. Device-only changes leave the sync file untouched.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Self::write_file(&Self::locals_path(path), &self.local_value())?;
        let secrets_path = Self::secrets_path(path);
        if self.secret_extension_options.is_empty() {
            match std::fs::remove_file(&secrets_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        } else if !self.disk_secrets_match(&secrets_path) {
            Self::write_file(&secrets_path, &self.protected_secret_value())?;
            restrict_secret_permissions(&secrets_path);
        }
        Self::write_file(path, &self.sync_value())
    }

    fn write_file(path: &Path, value: &Value) -> std::io::Result<()> {
        match std::fs::read(path) {
            Ok(old) if serde_json::from_slice::<Value>(&old).as_ref().ok() == Some(value) => {
                return Ok(());
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(value)?;

        // Same directory as the target, so the rename stays within one volume
        // and therefore stays atomic.
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, text)?;
        std::fs::rename(&temp, path)
    }
}

pub const PORTABLE_MARKER_FILE: &str = "mioclip.portable";

/// Returns true if MioClip is running in portable mode.
///
/// Portable mode is activated by any of:
/// 1. Command-line flag `--portable`
/// 2. Environment variable `MIOCLIP_PORTABLE=1`
/// 3. `mioclip.portable` marker file next to executable
/// 4. An existing `data/` folder next to executable
pub fn is_portable() -> bool {
    if std::env::args().any(|arg| arg == "--portable") {
        return true;
    }
    if let Ok(val) = std::env::var("MIOCLIP_PORTABLE")
        && (matches!(val.as_str(), "1" | "true" | "TRUE" | "True")
            || val.eq_ignore_ascii_case("true"))
    {
        return true;
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        return exe_dir.join(PORTABLE_MARKER_FILE).is_file() || exe_dir.join("data").is_dir();
    }
    false
}

pub const APP_ID: &str = "com.unifan.mioclip";

/// Restricts a secret file to owner-only read/write (`0o600`) on Unix.
pub fn restrict_secret_permissions(path: &Path) {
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

/// Keep user data outside the application directory replaced by NSH updates.
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(|local| PathBuf::from(local).join(APP_ID))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|home| {
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join(APP_ID)
            })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(xdg).join("mioclip"));
        }
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|home| PathBuf::from(home).join(".config").join("mioclip"))
    }
}

pub fn config_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("settings.json"))
}

/// Directory for machine-local files excluded from sync and backups.
pub fn local_dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("local"))
}

/// Directory for per-extension machine-local KV state cache (`mioclip.storage`).
pub fn storage_dir() -> Option<PathBuf> {
    local_dir().map(|dir| dir.join("storage"))
}

/// Directory for per-extension OS-encrypted secrets (`mioclip.storage.secret`),
/// excluded from cloud sync and cache clearing.
pub fn secret_storage_dir() -> Option<PathBuf> {
    local_dir().map(|dir| dir.join("secret_storage"))
}

/// Directory for per-extension syncable JSON state (`mioclip.storage.sync`),
/// included in backups and cloud sync.
pub fn sync_storage_dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("sync_storage"))
}

/// Directory for per-extension machine-local user files (`mioclip.context.dataDir`).
pub fn extension_data_dir() -> Option<PathBuf> {
    local_dir().map(|dir| dir.join("data"))
}

/// Directory for per-extension machine-local regenerable cache files (`mioclip.context.cacheDir`).
/// Safe to clear from the extension settings menu without touching user data in `dataDir`.
pub fn extension_cache_dir() -> Option<PathBuf> {
    local_dir().map(|dir| dir.join("cache"))
}

/// Where extensions are looked for.
pub fn extensions_dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("extensions"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_a_first_run_not_an_error() {
        let (settings, warnings) = Settings::load(Path::new("does/not/exist.json"));
        assert_eq!(settings, Settings::default());
        assert!(warnings.is_empty());
    }

    #[test]
    fn known_keys_are_read() {
        let (settings, warnings) = Settings::from_value(&json!({
            "version": 1,
            "auto trigger": false,
            "clipboard fallback": false,
            "start with windows": true,
            "hotkey": "Ctrl+Shift+Space",
        }));
        assert!(!settings.auto_trigger);
        assert!(!settings.clipboard_fallback);
        assert!(settings.start_with_windows);
        assert_eq!(settings.hotkey, "Ctrl+Shift+Space");
        assert!(warnings.is_empty());
    }

    #[test]
    fn absent_keys_keep_their_defaults() {
        let (settings, warnings) = Settings::from_value(&json!({ "version": 1 }));
        assert_eq!(settings, Settings::default());
        assert!(settings.app_rules.is_empty());
        assert!(warnings.is_empty());
    }

    /// The point of `extra`: a downgrade followed by an upgrade must not lose
    /// whatever the newer build was storing.
    #[test]
    fn unknown_keys_survive_a_round_trip() {
        let original = json!({
            "version": 1,
            "auto trigger": false,
            "future feature": { "nested": [1, 2] },
        });
        let (settings, _) = Settings::from_value(&original);
        let written = settings.to_value();
        assert_eq!(written["future feature"], original["future feature"]);
        assert_eq!(written["auto trigger"], json!(false));
    }

    /// A stale value from a future version must not win over this build's.
    #[test]
    fn extra_cannot_shadow_a_key_we_own() {
        let mut settings = Settings {
            auto_trigger: true,
            ..Settings::default()
        };
        settings
            .extra
            .insert("auto trigger".into(), json!("nonsense"));
        assert_eq!(settings.to_value()["auto trigger"], json!(true));
    }

    #[test]
    fn a_wrong_type_warns_and_falls_back() {
        let (settings, warnings) = Settings::from_value(&json!({ "auto trigger": "yes" }));
        assert!(settings.auto_trigger, "kept the default");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("auto trigger"));
    }

    #[test]
    fn the_bar_offset_is_read_and_may_be_negative() {
        let (settings, warnings) = Settings::from_value(&json!({ "bar offset": -6 }));
        assert_eq!(settings.bar_offset, -6);
        assert!(warnings.is_empty());
    }

    /// A stray digit should not park the bar off the edge of the screen.
    #[test]
    fn an_absurd_bar_offset_is_refused() {
        let (settings, warnings) = Settings::from_value(&json!({ "bar offset": 99999 }));
        assert_eq!(settings.bar_offset, 0);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn a_fractional_bar_offset_is_refused() {
        let (settings, warnings) = Settings::from_value(&json!({ "bar offset": 4.5 }));
        assert_eq!(settings.bar_offset, 0);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn an_empty_hotkey_is_accepted_for_disabling_the_hotkey() {
        let (settings, warnings) = Settings::from_value(&json!({ "hotkey": "  " }));
        assert_eq!(settings.hotkey, "");
        assert_eq!(warnings.len(), 0);
    }

    #[test]
    fn invalid_theme_and_language_are_refused_with_warnings() {
        let (settings, warnings) = Settings::from_value(&json!({
            "theme": 257,
            "language": -5
        }));
        assert_eq!(settings.theme, 0);
        assert_eq!(settings.language, 0);
        assert_eq!(warnings.len(), 2);

        let (settings_str, warnings_str) = Settings::from_value(&json!({
            "theme": "rainbow",
            "language": "klingon"
        }));
        assert_eq!(settings_str.theme, 0);
        assert_eq!(settings_str.language, 0);
        assert_eq!(warnings_str.len(), 2);

        let (settings_valid, warnings_valid) = Settings::from_value(&json!({
            "theme": 1,
            "language": 1
        }));
        assert_eq!(settings_valid.theme, 1);
        assert_eq!(settings_valid.language, 1);
        assert!(warnings_valid.is_empty());
    }

    #[test]
    fn a_newer_version_warns_but_still_loads() {
        let (settings, warnings) = Settings::from_value(&json!({
            "version": CURRENT_VERSION + 1,
            "auto trigger": false,
        }));
        assert!(!settings.auto_trigger);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn a_non_object_file_falls_back_to_defaults() {
        let (settings, warnings) = Settings::from_value(&json!([1, 2, 3]));
        assert_eq!(settings, Settings::default());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn sync_cannot_read_or_override_local_fields() {
        let (settings, _) = Settings::from_value(&json!({
            "hotkey":"Ctrl+Alt+T",
            "shortcut enabled":true,
            "start with windows":true,
            "silent start":true,
            "update priority":"official",
            "future field":true,
            "clipboard fallback":false,
            "extension options":{"demo":{"note":"hello"}},
            "secret extension options":{"demo":{"token":"private"}},
            "local extension options":{"demo":{"binPath":"C:\\tool.exe"}},
            "extension sources":{"demo":"https://example.com/demo.zip"},
            "app rules":[],
            "excluded urls":["figma.com"],
            "theme":1,
            "accent":"purple",
            "window material":"acrylic",
            "language":2
        }));
        let shared = settings.sync_value();
        for key in [
            "theme",
            "accent",
            "window material",
            "ui scale",
            "bar size",
            "bar max items",
            "bar offset",
            "bar offset x",
            "hotkey",
            "shortcut enabled",
            "start with windows",
            "silent start",
            "update priority",
            "local extension options",
            "secret extension options",
            "future field",
        ] {
            assert!(shared.get(key).is_none(), "unexpected shared key: {key}");
        }
        for key in [
            "clipboard fallback",
            "extension options",
            "extension sources",
            "app rules",
            "excluded urls",
            "language",
        ] {
            assert!(shared.get(key).is_some(), "missing shared key: {key}");
        }
        let mut local = settings.local_value();
        assert!(local.get("language").is_none());
        assert!(local.get("extension options").is_none());
        assert!(local.get("secret extension options").is_none());
        assert_eq!(local["theme"], 1);
        assert_eq!(local["accent"], "purple");
        assert_eq!(local["window material"], "acrylic");
        assert_eq!(
            local["local extension options"]["demo"]["binPath"],
            "C:\\tool.exe"
        );
        assert_eq!(local["future field"], true);
        local["language"] = json!(1);
        let merged = Settings::combine(
            json!({
                "language":2,
                "theme":0,
                "hotkey":"bad",
                "extension options":{"demo":{"note":"synced"}},
                "local extension options":{"demo":{"binPath":"bad"}},
                "injected":1
            }),
            local,
        );
        assert_eq!(merged["language"], 2);
        assert_eq!(merged["theme"], 1);
        assert_eq!(merged["hotkey"], "Ctrl+Alt+T");
        assert_eq!(merged["extension options"]["demo"]["note"], "synced");
        assert_eq!(
            merged["local extension options"]["demo"]["binPath"],
            "C:\\tool.exe"
        );
        assert!(merged.get("injected").is_none());
    }

    #[test]
    fn save_then_load_is_the_identity() {
        let dir = std::env::temp_dir().join("mioclip-settings-test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");

        let mut original = Settings {
            auto_trigger: false,
            clipboard_fallback: false,
            hold_trigger: false,
            hold_trigger_ms: 750,
            start_with_windows: true,
            hotkey: "Ctrl+Alt+X".into(),
            bar_offset: -4,
            bar_offset_x: 16,
            extension_order: vec!["mioclip.paste".into(), "a.popclipext".into()],
            disabled_extensions: vec!["b.popclipext".into()],
            extension_folders: Vec::new(),
            extension_options: [(
                "com.mioclip.search".into(),
                [("engine".into(), "google".into())].into(),
            )]
            .into(),
            secret_extension_options: [(
                "com.mioclip.ai".into(),
                [("api_key".into(), "sk-top-secret".into())].into(),
            )]
            .into(),
            local_extension_options: [(
                "com.mioclip.tool".into(),
                [("exe".into(), r"C:\Tools\tool.exe".into())].into(),
            )]
            .into(),
            extension_sources: std::collections::HashMap::new(),
            extension_icons: [("com.example.translate".into(), "translate".into())].into(),
            app_rules: vec![
                mioclip_core::AppRule::disabled("photoshop.exe"),
                mioclip_core::AppRule::pure_uia("excel.exe"),
            ],
            other_platform_app_rules: [(
                (if cfg!(target_os = "macos") {
                    "windows"
                } else {
                    "macos"
                })
                .into(),
                vec![mioclip_core::AppRule::disabled("com.apple.Preview")],
            )]
            .into(),
            extension_app_filters: std::collections::HashMap::new(),
            store_sources: Vec::new(),
            other_platform_extension_app_filters: std::collections::HashMap::new(),
            excluded_urls: vec!["figma.com".into(), "*.notion.site".into()],
            theme: 1,
            language: 1,
            click_feedback: ClickFeedback::Off,
            tooltip_speed: TooltipSpeed::Fast,
            bar_size: BarSize::Large,
            bar_max_items: 10,
            ui_scale: UiScale::Scale120,
            cloud_provider: CloudProvider::S3,
            verbose_diagnostic_log: true,
            extra: Map::new(),
        };
        original.extra.insert("scratch".into(), json!(7));

        original.save(&path).expect("save");
        assert!(dir.join("local").join("locals.json").is_file());
        assert!(dir.join("local").join("secrets.json").is_file());
        assert!(!dir.join("locals.json").exists());
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("sk-top-secret")
        );
        assert!(
            !std::fs::read_to_string(dir.join("local").join("locals.json"))
                .unwrap()
                .contains("sk-top-secret")
        );
        let (loaded, warnings) = Settings::load(&path);
        assert_eq!(loaded, original);
        assert!(warnings.is_empty());

        let secrets_file = dir.join("local").join("secrets.json");
        let raw_secrets = std::fs::read_to_string(&secrets_file).unwrap();
        #[cfg(target_os = "windows")]
        {
            assert!(!raw_secrets.contains("sk-top-secret"));
            assert!(raw_secrets.contains("dpapi:"));
        }
        // Re-saving unchanged settings preserves the existing encrypted file verbatim.
        original.save(&path).expect("re-save");
        assert_eq!(std::fs::read_to_string(&secrets_file).unwrap(), raw_secrets);

        // Legacy plaintext secrets.json still loads and gets protected on save.
        std::fs::write(
            &secrets_file,
            serde_json::json!({ "com.example.ai": { "api_key": "sk-legacy-plain" } }).to_string(),
        )
        .unwrap();
        let (legacy_loaded, legacy_warnings) = Settings::load(&path);
        assert!(legacy_warnings.is_empty());
        assert_eq!(
            legacy_loaded.secret_extension_options["com.example.ai"]["api_key"],
            "sk-legacy-plain"
        );
        legacy_loaded.save(&path).expect("upgrade-save");
        #[cfg(target_os = "windows")]
        assert!(
            std::fs::read_to_string(&secrets_file)
                .unwrap()
                .contains("dpapi:")
        );

        // Verify platform-bucketed JSON preserves other OS buckets and legacy arrays still load.
        let saved_json: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved_json["app rules"].is_object());
        assert_eq!(
            saved_json["app rules"][if cfg!(target_os = "macos") {
                "windows"
            } else {
                "macos"
            }][0]["pattern"],
            "com.apple.Preview"
        );
        let (legacy, legacy_warnings) = Settings::from_value(&json!({
            "app rules": [{ "pattern": "notepad.exe", "mode": "disabled" }]
        }));
        assert!(legacy_warnings.is_empty());
        assert_eq!(legacy.app_rules.len(), 1);
        assert_eq!(legacy.app_rules[0].pattern, "notepad.exe");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_file_is_moved_aside_rather_than_deleted() {
        let dir = std::env::temp_dir().join("mioclip-settings-corrupt");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("settings.json");
        std::fs::write(&path, "{ not json").expect("write");

        let (settings, warnings) = Settings::load(&path);
        assert_eq!(settings, Settings::default());
        assert_eq!(warnings.len(), 1);
        assert!(dir.join("settings.json.bad").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_remove_extension() {
        let mut settings = Settings::default();
        let id = "com.test.ext";
        settings.extension_order.push(id.into());
        settings.disabled_extensions.push(id.into());
        settings
            .extension_options
            .insert(id.into(), [("key".into(), "val".into())].into());
        settings
            .secret_extension_options
            .insert(id.into(), [("token".into(), "sk-1".into())].into());
        settings
            .local_extension_options
            .insert(id.into(), [("path".into(), r"C:\app.exe".into())].into());
        settings
            .extension_sources
            .insert(id.into(), "https://example.com".into());
        settings
            .extension_icons
            .insert(id.into(), "translate".into());

        settings.remove_extension(id);

        assert!(!settings.extension_order.contains(&id.to_string()));
        assert!(!settings.disabled_extensions.contains(&id.to_string()));
        assert!(!settings.extension_options.contains_key(id));
        assert!(!settings.secret_extension_options.contains_key(id));
        assert!(!settings.local_extension_options.contains_key(id));
        assert!(!settings.extension_sources.contains_key(id));
        assert!(!settings.extension_icons.contains_key(id));
    }

    #[test]
    fn extension_folders_round_trip_and_cleanup_on_remove() {
        let mut settings = Settings::default();
        settings.extension_folders.push(ExtensionFolder {
            id: "mioclip.folder.1".into(),
            name: "Tools".into(),
            icon: Some("wrench".into()),
            items: vec!["com.test.a".into(), "com.test.b".into()],
        });

        let synced = settings.sync_value();
        assert_eq!(synced["extension folders"].as_array().unwrap().len(), 1);
        let (reloaded, warnings) = Settings::from_value(&synced);
        assert!(warnings.is_empty());
        assert_eq!(reloaded.extension_folders, settings.extension_folders);

        // Missing key stays backward compatible (empty vec).
        let (legacy, leg_warnings) = Settings::from_value(&json!({ "version": 1 }));
        assert!(leg_warnings.is_empty());
        assert!(legacy.extension_folders.is_empty());

        let mut cleaned = reloaded;
        cleaned.remove_extension("com.test.a");
        assert_eq!(cleaned.extension_folders[0].items, vec!["com.test.b"]);
    }

    #[test]
    fn click_feedback_serializes_as_integer_enum_and_validates() {
        let def = Settings::default();
        assert_eq!(def.click_feedback, ClickFeedback::Capsule);
        assert_eq!(def.click_feedback.as_u8(), 1);
        assert_eq!(def.to_value()["click feedback"], json!(1));
        assert_eq!(def.sync_value()["click feedback"], json!(1));

        let (off, off_warnings) = Settings::from_value(&json!({ "click feedback": 0 }));
        assert_eq!(off.click_feedback, ClickFeedback::Off);
        assert!(off_warnings.is_empty());
        assert_eq!(off.to_value()["click feedback"], json!(0));

        let (capsule, cap_warnings) = Settings::from_value(&json!({ "click feedback": 1 }));
        assert_eq!(capsule.click_feedback, ClickFeedback::Capsule);
        assert!(cap_warnings.is_empty());

        let (bad_num, bad_num_warnings) = Settings::from_value(&json!({ "click feedback": 99 }));
        assert_eq!(bad_num.click_feedback, ClickFeedback::Capsule);
        assert_eq!(bad_num_warnings.len(), 1);

        let (bad_type, bad_type_warnings) =
            Settings::from_value(&json!({ "click feedback": "capsule" }));
        assert_eq!(bad_type.click_feedback, ClickFeedback::Capsule);
        assert_eq!(bad_type_warnings.len(), 1);
    }

    #[test]
    fn cloud_provider_serializes_as_integer_enum_in_locals() {
        let def = Settings::default();
        assert_eq!(def.cloud_provider, CloudProvider::WebDav);
        assert_eq!(def.local_value()["cloud provider"], json!(0));
        assert!(def.sync_value().get("cloud provider").is_none());

        let (s3, w1) = Settings::from_value(&json!({ "cloud provider": 1 }));
        assert_eq!(s3.cloud_provider, CloudProvider::S3);
        assert!(w1.is_empty());
        assert_eq!(s3.local_value()["cloud provider"], json!(1));

        let (bad_num, w2) = Settings::from_value(&json!({ "cloud provider": 9 }));
        assert_eq!(bad_num.cloud_provider, CloudProvider::WebDav);
        assert_eq!(w2.len(), 1);

        let (bad_str, w3) = Settings::from_value(&json!({ "cloud provider": "s3" }));
        assert_eq!(bad_str.cloud_provider, CloudProvider::WebDav);
        assert_eq!(w3.len(), 1);
    }

    #[test]
    fn tooltip_speed_serializes_as_integer_enum_and_syncs() {
        let def = Settings::default();
        assert_eq!(def.tooltip_speed, TooltipSpeed::Slow);
        assert_eq!(def.tooltip_speed.as_u8(), 3);
        assert_eq!(def.tooltip_speed.delay_ms(), Some(1200.0));
        assert_eq!(def.to_value()["tooltip speed"], json!(3));
        assert_eq!(def.sync_value()["tooltip speed"], json!(3));

        assert_eq!(TooltipSpeed::Off.delay_ms(), None);
        assert_eq!(TooltipSpeed::Fast.delay_ms(), Some(300.0));
        assert_eq!(TooltipSpeed::Normal.delay_ms(), Some(600.0));
        assert_eq!(TooltipSpeed::Slow.delay_ms(), Some(1200.0));

        for (raw, expected) in [
            (0, TooltipSpeed::Off),
            (1, TooltipSpeed::Fast),
            (2, TooltipSpeed::Normal),
            (3, TooltipSpeed::Slow),
        ] {
            let (s, w) = Settings::from_value(&json!({ "tooltip speed": raw }));
            assert_eq!(s.tooltip_speed, expected);
            assert!(w.is_empty());
            assert_eq!(s.to_value()["tooltip speed"], json!(raw));
        }

        let (bad_num, w1) = Settings::from_value(&json!({ "tooltip speed": 9 }));
        assert_eq!(bad_num.tooltip_speed, TooltipSpeed::Slow);
        assert_eq!(w1.len(), 1);

        let (bad_str, w2) = Settings::from_value(&json!({ "tooltip speed": "slow" }));
        assert_eq!(bad_str.tooltip_speed, TooltipSpeed::Slow);
        assert_eq!(w2.len(), 1);
    }

    #[test]
    fn ui_scale_serializes_as_integer_enum_in_locals() {
        let def = Settings::default();
        assert_eq!(def.ui_scale, UiScale::Scale100);
        assert_eq!(def.ui_scale.as_u8(), 0);
        assert_eq!(def.ui_scale.factor(), 1.0);
        assert_eq!(def.to_value()["ui scale"], json!(0));
        assert!(def.sync_value().get("ui scale").is_none());
        assert_eq!(def.local_value()["ui scale"], json!(0));

        for (raw, expected, factor) in [
            (0, UiScale::Scale100, 1.0),
            (1, UiScale::Scale110, 1.1),
            (2, UiScale::Scale120, 1.2),
            (3, UiScale::Scale130, 1.3),
            (4, UiScale::Scale140, 1.4),
            (5, UiScale::Scale150, 1.5),
        ] {
            assert_eq!(expected.factor(), factor);
            assert_eq!(UiScale::factor_for_u8(raw), factor);
            let (s, w) = Settings::from_value(&json!({ "ui scale": raw }));
            assert_eq!(s.ui_scale, expected);
            assert!(w.is_empty());
            assert!(s.sync_value().get("ui scale").is_none());
            assert_eq!(s.local_value()["ui scale"], json!(raw));
        }

        let dir = std::env::temp_dir().join("mioclip-settings-ui-scale-local");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let saved = Settings {
            ui_scale: UiScale::Scale150,
            ..Settings::default()
        };
        saved.save(&path).unwrap();
        let local_raw: Value =
            serde_json::from_slice(&std::fs::read(Settings::locals_path(&path)).unwrap()).unwrap();
        assert_eq!(local_raw["ui scale"], json!(5));
        let (reloaded, w) = Settings::load(&path);
        assert_eq!(reloaded.ui_scale, UiScale::Scale150);
        assert!(w.is_empty());
        let _ = std::fs::remove_dir_all(&dir);

        let (bad_num, w1) = Settings::from_value(&json!({ "ui scale": 9 }));
        assert_eq!(bad_num.ui_scale, UiScale::Scale100);
        assert_eq!(w1.len(), 1);
        assert_eq!(UiScale::factor_for_u8(9), 1.0);

        let (bad_str, w2) = Settings::from_value(&json!({ "ui scale": "150%" }));
        assert_eq!(bad_str.ui_scale, UiScale::Scale100);
        assert_eq!(w2.len(), 1);
    }

    #[test]
    fn bar_size_serializes_as_integer_enum_in_locals() {
        let def = Settings::default();
        assert_eq!(def.bar_size, BarSize::Normal);
        assert_eq!(def.bar_size.as_u8(), 1);
        assert_eq!(def.bar_size.height_px(), 40.0);
        assert_eq!(def.to_value()["bar size"], json!(1));
        assert!(def.sync_value().get("bar size").is_none());
        assert_eq!(def.local_value()["bar size"], json!(1));

        for (raw, expected, h) in [
            (0, BarSize::Compact, 36.0),
            (1, BarSize::Normal, 40.0),
            (2, BarSize::Large, 44.0),
            (3, BarSize::ExtraLarge, 48.0),
        ] {
            assert_eq!(expected.height_px(), h);
            let (s, w) = Settings::from_value(&json!({ "bar size": raw }));
            assert_eq!(s.bar_size, expected);
            assert!(w.is_empty());
            assert_eq!(s.to_value()["bar size"], json!(raw));
            assert!(s.sync_value().get("bar size").is_none());
            assert_eq!(s.local_value()["bar size"], json!(raw));
        }

        let dir = std::env::temp_dir().join("mioclip-settings-bar-size-local");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let saved = Settings {
            bar_size: BarSize::ExtraLarge,
            ..Settings::default()
        };
        saved.save(&path).unwrap();
        let local_raw: Value =
            serde_json::from_slice(&std::fs::read(Settings::locals_path(&path)).unwrap()).unwrap();
        assert_eq!(local_raw["bar size"], json!(3));
        let (reloaded, w) = Settings::load(&path);
        assert_eq!(reloaded.bar_size, BarSize::ExtraLarge);
        assert!(w.is_empty());
        let _ = std::fs::remove_dir_all(&dir);

        let (bad_num, w1) = Settings::from_value(&json!({ "bar size": 9 }));
        assert_eq!(bad_num.bar_size, BarSize::Normal);
        assert_eq!(w1.len(), 1);

        let (bad_str, w2) = Settings::from_value(&json!({ "bar size": "large" }));
        assert_eq!(bad_str.bar_size, BarSize::Normal);
        assert_eq!(w2.len(), 1);
    }

    #[test]
    fn bar_offset_and_offset_x_serialize_in_locals() {
        let def = Settings::default();
        assert_eq!(def.bar_offset, 0);
        assert_eq!(def.bar_offset_x, 0);
        assert!(def.sync_value().get("bar offset").is_none());
        assert!(def.sync_value().get("bar offset x").is_none());
        assert_eq!(def.local_value()["bar offset"], json!(0));
        assert_eq!(def.local_value()["bar offset x"], json!(0));

        let (ox, wox) = Settings::from_value(&json!({ "bar offset x": -24 }));
        assert_eq!(ox.bar_offset_x, -24);
        assert!(wox.is_empty());

        let (bad_ox, wbox) = Settings::from_value(&json!({ "bar offset x": 999 }));
        assert_eq!(bad_ox.bar_offset_x, 0);
        assert_eq!(wbox.len(), 1);
    }

    #[test]
    fn migrates_v020_bar_display_keys_from_settings_to_locals_once() {
        let dir = std::env::temp_dir().join("mioclip-settings-migrate-v020");
        let _ = std::fs::remove_dir_all(&dir);
        let local_dir = dir.join("local");
        std::fs::create_dir_all(&local_dir).unwrap();
        let path = dir.join("settings.json");
        let locals_path = Settings::locals_path(&path);
        let secrets_path = Settings::secrets_path(&path);

        std::fs::write(
            &path,
            serde_json::to_string_pretty(&json!({
                "version": 1,
                "bar size": 2,
                "bar offset": 16,
                "bar offset x": -12,
                "language": 1
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            &locals_path,
            serde_json::to_string_pretty(&json!({ "theme": 1 })).unwrap(),
        )
        .unwrap();
        std::fs::write(
            &secrets_path,
            serde_json::to_string_pretty(&json!({ "demo": { "token": "keep-me" } })).unwrap(),
        )
        .unwrap();

        let (loaded, warnings) = Settings::load(&path);
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
        assert_eq!(loaded.bar_size, BarSize::Large);
        assert_eq!(loaded.bar_offset, 16);
        assert_eq!(loaded.bar_offset_x, -12);
        assert_eq!(loaded.theme, 1);
        assert_eq!(loaded.secret_extension_options["demo"]["token"], "keep-me");

        let saved_local: Value =
            serde_json::from_slice(&std::fs::read(&locals_path).unwrap()).unwrap();
        assert_eq!(saved_local["bar size"], json!(2));
        assert_eq!(saved_local["bar offset"], json!(16));
        assert_eq!(saved_local["bar offset x"], json!(-12));

        let saved_shared: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(saved_shared.get("bar size").is_none());
        assert!(saved_shared.get("bar offset").is_none());
        assert!(saved_shared.get("bar offset x").is_none());

        let saved_secrets: Value =
            serde_json::from_slice(&std::fs::read(&secrets_path).unwrap()).unwrap();
        assert_eq!(saved_secrets["demo"]["token"], "keep-me");

        // A stale v0.2.0 settings.json must NOT overwrite already-migrated local values.
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&json!({
                "version": 1,
                "bar size": 0,
                "bar offset": 5,
                "bar offset x": 9
            }))
            .unwrap(),
        )
        .unwrap();
        let (reloaded, w2) = Settings::load(&path);
        assert!(w2.is_empty());
        assert_eq!(reloaded.bar_size, BarSize::Large);
        assert_eq!(reloaded.bar_offset, 16);
        assert_eq!(reloaded.bar_offset_x, -12);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clean_serialization_omits_empty_option_maps_and_default_folder_icon() {
        let mut prefs = Settings::default();
        prefs
            .extension_options
            .insert("ext.empty".into(), Default::default());
        prefs
            .extension_options
            .insert("ext.keep".into(), [("k".into(), "v".into())].into());
        prefs
            .local_extension_options
            .insert("ext.local_empty".into(), Default::default());
        prefs
            .secret_extension_options
            .insert("ext.secret_empty".into(), Default::default());
        prefs.secret_extension_options.insert(
            "ext.secret_keep".into(),
            [("token".into(), "abc".into())].into(),
        );
        prefs.extension_folders = vec![
            ExtensionFolder {
                id: "mioclip.folder.default".into(),
                name: "Default".into(),
                icon: None,
                items: vec![],
            },
            ExtensionFolder {
                id: "mioclip.folder.custom".into(),
                name: "Custom".into(),
                icon: Some("iconify:solar:translate-bold".into()),
                items: vec![],
            },
        ];

        let sync = prefs.to_value();
        assert!(sync["extension options"].get("ext.empty").is_none());
        assert_eq!(sync["extension options"]["ext.keep"]["k"], "v");
        assert!(
            sync["local extension options"]
                .as_object()
                .unwrap()
                .is_empty()
        );
        assert!(sync["extension folders"][0].get("icon").is_none());
        assert_eq!(
            sync["extension folders"][1]["icon"],
            "iconify:solar:translate-bold"
        );

        let secrets = prefs.secret_value();
        assert!(secrets.get("ext.secret_empty").is_none());
        assert_eq!(secrets["ext.secret_keep"]["token"], "abc");
    }

    #[test]
    fn from_value_deduplicates_order_and_disabled_lists() {
        let (parsed, warnings) = Settings::from_value(&json!({
            "extension order": ["a", "b", "a", "c", "b"],
            "disabled extensions": ["x", "x", "y"]
        }));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(parsed.extension_order, vec!["a", "b", "c"]);
        assert_eq!(parsed.disabled_extensions, vec!["x", "y"]);
    }
}

#[cfg(test)]
mod legacy_migration_tests {
    use super::*;

    #[test]
    fn migrates_legacy_folder_icons_and_removes_orphans_without_touching_local_or_secrets() {
        let dir = std::env::temp_dir().join("mioclip-settings-migrate-folder-icons");
        let _ = std::fs::remove_dir_all(&dir);
        let local_dir = dir.join("local");
        std::fs::create_dir_all(&local_dir).unwrap();
        let path = dir.join("settings.json");
        let locals_path = Settings::locals_path(&path);
        let secrets_path = Settings::secrets_path(&path);

        let locals_raw = "{\n  \"theme\": 2\n}\n";
        let secrets_raw = "{\n  \"demo\": {\n    \"token\": \"keep-me\"\n  }\n}\n";
        std::fs::write(&locals_path, locals_raw).unwrap();
        std::fs::write(&secrets_path, secrets_raw).unwrap();
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&json!({
                "version": 1,
                "extension folders": [
                    {
                        "id": "mioclip.folder.1",
                        "name": "Translate",
                        "icon": "folder",
                        "items": ["ext.a"]
                    },
                    {
                        "id": "mioclip.folder.2",
                        "name": "Plain",
                        "icon": "folder",
                        "items": []
                    }
                ],
                "extension icons": {
                    "mioclip.folder.1": "iconify:solar:translate-bold",
                    "mioclip.folder.deleted": "star",
                    "com.example.ext": "sparkles"
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let (loaded, warnings) = Settings::load(&path);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            loaded.extension_folders[0].icon.as_deref(),
            Some("iconify:solar:translate-bold")
        );
        assert_eq!(loaded.extension_folders[1].icon, None);
        assert!(!loaded.extension_icons.contains_key("mioclip.folder.1"));
        assert!(
            !loaded
                .extension_icons
                .contains_key("mioclip.folder.deleted")
        );
        assert_eq!(
            loaded
                .extension_icons
                .get("com.example.ext")
                .map(String::as_str),
            Some("sparkles")
        );

        let saved_shared: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            saved_shared["extension folders"][0]["icon"],
            "iconify:solar:translate-bold"
        );
        assert!(saved_shared["extension folders"][1].get("icon").is_none());
        assert!(
            saved_shared["extension icons"]
                .get("mioclip.folder.1")
                .is_none()
        );
        assert!(
            saved_shared["extension icons"]
                .get("mioclip.folder.deleted")
                .is_none()
        );
        assert_eq!(
            saved_shared["extension icons"]["com.example.ext"],
            "sparkles"
        );

        // Must never touch locals.json or secrets.json when only folder icons migrate.
        assert_eq!(std::fs::read_to_string(&locals_path).unwrap(), locals_raw);
        assert_eq!(std::fs::read_to_string(&secrets_path).unwrap(), secrets_raw);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bar_max_items_serializes_in_locals_and_validates() {
        let def = Settings::default();
        assert_eq!(def.bar_max_items, 0);
        assert_eq!(def.to_value()["bar max items"], json!(0));
        assert!(def.sync_value().get("bar max items").is_none());
        assert_eq!(def.local_value()["bar max items"], json!(0));

        for valid in [0u32, 6, 8, 10, 12, 15, 20, 30] {
            let (s, w) = Settings::from_value(&json!({ "bar max items": valid }));
            assert!(w.is_empty(), "unexpected warning for {valid}: {w:?}");
            assert_eq!(s.bar_max_items, valid);
            assert_eq!(s.local_value()["bar max items"], json!(valid));
            assert!(s.sync_value().get("bar max items").is_none());
        }

        for invalid in [json!(1), json!(3), json!(31), json!(99), json!("10")] {
            let (s, w) = Settings::from_value(&json!({ "bar max items": invalid }));
            assert_eq!(s.bar_max_items, 0);
            assert!(
                !w.is_empty(),
                "expected warning for invalid bar max items: {invalid}"
            );
        }
    }

    #[test]
    fn extension_app_filters_round_trip_per_os_and_prune_when_empty() {
        let def = Settings::default();
        assert!(def.to_value().get("extension app filters").is_none());
        assert!(def.sync_value().get("extension app filters").is_none());

        let other_os = if cfg!(target_os = "macos") {
            "windows"
        } else {
            "macos"
        };
        let raw = json!({
            "extension app filters": {
                CURRENT_PLATFORM: {
                    "com.demo.only": { "mode": "only", "apps": [" Code.exe ", "code.exe", ""] },
                    "com.demo.empty": { "mode": "only", "apps": [] },
                    "com.demo.all": { "mode": "all", "apps": ["notepad.exe"] }
                },
                other_os: {
                    "com.demo.other": { "mode": "exclude", "apps": ["Safari"] }
                }
            }
        });
        let (mut parsed, warnings) = Settings::from_value(&raw);
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
        assert_eq!(parsed.extension_app_filters.len(), 1);
        assert_eq!(
            parsed.extension_app_filters["com.demo.only"].apps,
            vec!["code.exe"]
        );
        assert!(
            parsed
                .other_platform_extension_app_filters
                .contains_key(other_os)
        );

        let synced = parsed.sync_value();
        assert_eq!(
            synced["extension app filters"][CURRENT_PLATFORM]["com.demo.only"]["mode"],
            json!("only")
        );
        assert_eq!(
            synced["extension app filters"][other_os]["com.demo.other"]["mode"],
            json!("exclude")
        );
        assert!(
            parsed.local_value().get("extension app filters").is_none(),
            "extension app filters should live in shared settings.json per OS, not locals.json"
        );

        parsed.remove_extension("com.demo.only");
        assert!(
            parsed.to_value()["extension app filters"]
                .get(CURRENT_PLATFORM)
                .is_none()
        );
        assert!(
            parsed.to_value()["extension app filters"]
                .get(other_os)
                .is_some()
        );
    }

    #[test]
    fn verbose_diagnostic_log_serializes_in_locals_only() {
        let def = Settings::default();
        assert!(!def.verbose_diagnostic_log);
        assert_eq!(def.local_value()["verbose diagnostic log"], json!(false));
        assert!(def.sync_value().get("verbose diagnostic log").is_none());

        let (parsed, warnings) = Settings::from_value(&json!({ "verbose diagnostic log": true }));
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
        assert!(parsed.verbose_diagnostic_log);
        assert_eq!(parsed.local_value()["verbose diagnostic log"], json!(true));
        assert!(parsed.sync_value().get("verbose diagnostic log").is_none());
    }

    #[test]
    fn store_sources_round_trip_in_shared_settings_and_omit_when_empty() {
        let def = Settings::default();
        assert!(def.to_value().get("store sources").is_none());
        assert!(def.sync_value().get("store sources").is_none());
        assert!(def.local_value().get("store sources").is_none());

        let raw = json!({
            "store sources": [
                { "id": "official", "name": "Fake Official", "url": "https://evil.example/index.json" },
                { "id": "team-1", "name": "Team Source", "url": "https://team.example/index.json", "enabled": true },
                { "id": "team-1", "name": "Dup ID", "url": "https://dup.example/index.json" },
                { "id": "local-v4", "name": "Loopback v4", "url": "http://127.0.0.1:8080/index.json", "enabled": false }
            ]
        });
        let (parsed, warnings) = Settings::from_value(&raw);
        assert_eq!(warnings.len(), 1, "reserved official id should warn");
        assert_eq!(parsed.store_sources.len(), 2);
        assert_eq!(parsed.store_sources[0].id, "team-1");
        assert!(parsed.store_sources[0].enabled);
        assert_eq!(parsed.store_sources[1].id, "local-v4");
        assert!(!parsed.store_sources[1].enabled);

        let synced = parsed.sync_value();
        let local = parsed.local_value();
        assert_eq!(synced["store sources"].as_array().unwrap().len(), 2);
        assert!(local.get("store sources").is_none());
        assert!(local.get("local store sources").is_none());

        let combined = Settings::combine(synced, local);
        let (roundtrip, rt_warnings) = Settings::from_value(&combined);
        assert!(rt_warnings.is_empty(), "warnings: {rt_warnings:?}");
        assert_eq!(roundtrip.store_sources, parsed.store_sources);
    }
}
