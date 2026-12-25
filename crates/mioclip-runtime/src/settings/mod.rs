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
mod legacy_migration_tests;
#[cfg(test)]
mod tests;
