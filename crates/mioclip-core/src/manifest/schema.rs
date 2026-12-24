use serde::{Deserialize, Serialize};

use crate::rules::{AppCaptureMode, glob_match, matches_excluded_app};

fn default_one() -> u32 {
    1
}

fn default_true() -> bool {
    true
}

/// Localized display string supporting plain text or `{ zh, en }` translations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LocalizedText {
    Plain(String),
    Map {
        #[serde(default)]
        zh: Option<String>,
        #[serde(default)]
        en: Option<String>,
    },
}

impl LocalizedText {
    /// Returns true if no non-empty localized text is present.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Plain(s) => s.trim().is_empty(),
            Self::Map { zh, en } => {
                zh.as_deref().is_none_or(|s| s.trim().is_empty())
                    && en.as_deref().is_none_or(|s| s.trim().is_empty())
            }
        }
    }

    /// Resolves the best string for Chinese (`english = false`) or English (`english = true`).
    pub fn resolve(&self, english: bool) -> String {
        match self {
            Self::Plain(s) => s.trim().to_string(),
            Self::Map { zh, en } => {
                let primary = if english { en } else { zh };
                let fallback = if english { zh } else { en };
                primary
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| fallback.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                    .unwrap_or_default()
                    .to_string()
            }
        }
    }
}

/// Supported operating systems for rule-level and manifest-level isolation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RulePlatform {
    Windows,
    Macos,
    Linux,
}

impl RulePlatform {
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Linux
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "windows" | "win" | "win32" => Some(Self::Windows),
            "macos" | "mac" | "darwin" | "osx" => Some(Self::Macos),
            "linux" => Some(Self::Linux),
            _ => None,
        }
    }
}

/// Rule category within a `mioclip.rules/v1` manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    Website,
    App,
    Adapter,
    #[serde(other)]
    Unknown,
}

impl RuleKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Website => "website",
            Self::App => "app",
            Self::Adapter => "adapter",
            Self::Unknown => "unknown",
        }
    }
}

/// Capture strategy mode declared in an `app` or `adapter` rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleCaptureMode {
    Disabled,
    PureUia,
    Aggressive,
    #[serde(other)]
    Unknown,
}

impl RuleCaptureMode {
    pub fn to_app_mode(self) -> Option<AppCaptureMode> {
        match self {
            Self::Disabled => Some(AppCaptureMode::Disabled),
            Self::PureUia => Some(AppCaptureMode::PureUia),
            Self::Aggressive => Some(AppCaptureMode::Aggressive),
            Self::Unknown => None,
        }
    }
}

/// UI Automation policy for `adapter` rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiaPolicy {
    #[default]
    Default,
    Skip,
    #[serde(other)]
    Unknown,
}

/// Point editability override policy for `adapter` rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditablePolicy {
    #[default]
    Default,
    Always,
    Never,
    Win32EditOnly,
    ClientCursors,
    #[serde(other)]
    Unknown,
}

/// Recognized Win32 cursor shapes for `EditablePolicy::ClientCursors`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorKind {
    Ibeam,
    Arrow,
    Hidden,
    Custom,
    #[serde(other)]
    Unknown,
}

/// Preferred vertical placement relative to the selection for `adapter` rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarPlacePolicy {
    #[default]
    Auto,
    Below,
    Above,
    #[serde(other)]
    Unknown,
}

/// Shortcut keystroke injected when copying selected text on clipboard fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyShortcut {
    #[default]
    #[serde(alias = "ctrl+c", alias = "ctrl_c", alias = "default")]
    CtrlC,
    #[serde(
        alias = "ctrl+insert",
        alias = "ctrl_insert",
        alias = "ctrl+ins",
        alias = "ctrl_ins"
    )]
    CtrlInsert,
    #[serde(alias = "ctrl+shift+c", alias = "ctrl_shift_c")]
    CtrlShiftC,
    None,
    #[serde(other)]
    Unknown,
}

/// Shortcut keystroke injected when pasting into a target application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteShortcut {
    #[default]
    #[serde(alias = "ctrl+v", alias = "ctrl_v", alias = "default")]
    CtrlV,
    #[serde(
        alias = "shift+insert",
        alias = "shift_insert",
        alias = "shift+ins",
        alias = "shift_ins"
    )]
    ShiftInsert,
    #[serde(alias = "ctrl+shift+v", alias = "ctrl_shift_v")]
    CtrlShiftV,
    #[serde(other)]
    Unknown,
}

/// Mouse gesture trigger kinds that an `adapter` rule can selectively suppress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleTriggerKind {
    Drag,
    DoubleClick,
    ShiftClick,
    Hold,
    #[serde(other)]
    Unknown,
}

impl RuleTriggerKind {
    pub fn matches_trigger(self, kind: crate::hook::gesture::TriggerKind) -> bool {
        use crate::hook::gesture::TriggerKind;
        matches!(
            (self, kind),
            (Self::Drag, TriggerKind::Drag)
                | (Self::DoubleClick, TriggerKind::DoubleClick)
                | (Self::ShiftClick, TriggerKind::ShiftClick)
                | (Self::Hold, TriggerKind::Hold)
        )
    }
}

/// Logical 96-DPI insets from the root window's client edges defining active regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInsets {
    #[serde(default)]
    pub top: i32,
    #[serde(default)]
    pub right: i32,
    #[serde(default)]
    pub bottom: i32,
    #[serde(default)]
    pub left: i32,
}

impl WindowInsets {
    pub fn is_zero(self) -> bool {
        self.top == 0 && self.right == 0 && self.bottom == 0 && self.left == 0
    }

    pub fn has_negative(self) -> bool {
        self.top < 0 || self.right < 0 || self.bottom < 0 || self.left < 0
    }
}

/// Resolved clipboard & keystroke policy applied when capturing or executing actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessActionPolicy {
    pub staged_write_ms: Option<u32>,
    pub allow_ctrl_c: bool,
    pub copy_shortcut: CopyShortcut,
    pub paste_shortcut: PasteShortcut,
    pub paste_settle_ms: Option<u32>,
}

impl Default for ProcessActionPolicy {
    fn default() -> Self {
        Self {
            staged_write_ms: None,
            allow_ctrl_c: true,
            copy_shortcut: CopyShortcut::CtrlC,
            paste_shortcut: PasteShortcut::CtrlV,
            paste_settle_ms: None,
        }
    }
}

/// Single window-matching conjunction clause with optional negative exclusions.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleMatchClause {
    #[serde(default)]
    pub process: Vec<String>,
    #[serde(default)]
    pub window_class: Vec<String>,
    #[serde(default)]
    pub window_title: Vec<String>,
    #[serde(default)]
    pub exclude_process: Vec<String>,
    #[serde(default)]
    pub exclude_window_class: Vec<String>,
    #[serde(default)]
    pub exclude_window_title: Vec<String>,
}

/// Runtime metadata sampled from a Win32 window for matching rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowSnapshot {
    pub process: String,
    pub class_name: Option<String>,
    pub root_class_name: Option<String>,
    pub title: Option<String>,
}

impl WindowSnapshot {
    pub fn from_process(process: impl Into<String>) -> Self {
        Self {
            process: process.into(),
            ..Default::default()
        }
    }
}

fn match_value_list(value: &str, patterns: &[String]) -> bool {
    let clean = value.trim();
    if clean.is_empty() {
        return false;
    }
    patterns.iter().any(|p| {
        let pat = p.trim();
        if pat.is_empty() {
            return false;
        }
        if pat.contains('*') || pat.contains('?') {
            glob_match(pat, clean)
        } else {
            clean.eq_ignore_ascii_case(pat)
        }
    })
}

fn has_non_empty(list: &[String]) -> bool {
    list.iter().any(|s| !s.trim().is_empty())
}

fn snap_class_matches(snap: &WindowSnapshot, patterns: &[String]) -> bool {
    snap.class_name
        .as_deref()
        .is_some_and(|c| match_value_list(c, patterns))
        || snap
            .root_class_name
            .as_deref()
            .is_some_and(|c| match_value_list(c, patterns))
}

fn snap_title_matches(snap: &WindowSnapshot, patterns: &[String]) -> bool {
    snap.title
        .as_deref()
        .is_some_and(|t| match_value_list(t, patterns))
}

impl RuleMatchClause {
    pub fn is_empty(&self) -> bool {
        // Require at least one positive condition so negative-only filters cannot match the entire OS.
        !has_non_empty(&self.process)
            && !has_non_empty(&self.window_class)
            && !has_non_empty(&self.window_title)
    }

    pub fn matches(&self, snap: &WindowSnapshot) -> bool {
        if self.is_empty() {
            return false;
        }
        if has_non_empty(&self.process) && !matches_excluded_app(&snap.process, &self.process) {
            return false;
        }
        if has_non_empty(&self.window_class) && !snap_class_matches(snap, &self.window_class) {
            return false;
        }
        if has_non_empty(&self.window_title) && !snap_title_matches(snap, &self.window_title) {
            return false;
        }
        if has_non_empty(&self.exclude_process)
            && matches_excluded_app(&snap.process, &self.exclude_process)
        {
            return false;
        }
        if has_non_empty(&self.exclude_window_class)
            && snap_class_matches(snap, &self.exclude_window_class)
        {
            return false;
        }
        if has_non_empty(&self.exclude_window_title)
            && snap_title_matches(snap, &self.exclude_window_title)
        {
            return false;
        }
        true
    }

    /// Returns true if this clause could match the given process alone (ignoring class/title clauses).
    pub fn matches_process_only(&self, process: &str) -> bool {
        has_non_empty(&self.process)
            && !has_non_empty(&self.window_class)
            && !has_non_empty(&self.window_title)
            && !has_non_empty(&self.exclude_window_class)
            && !has_non_empty(&self.exclude_window_title)
            && !matches_excluded_app(process, &self.exclude_process)
            && matches_excluded_app(process, &self.process)
    }
}

/// Window matcher accepting either one clause or a list of OR-clauses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RuleMatcher {
    One(RuleMatchClause),
    Any(Vec<RuleMatchClause>),
}

impl RuleMatcher {
    pub fn clauses(&self) -> &[RuleMatchClause] {
        match self {
            Self::One(single) => std::slice::from_ref(single),
            Self::Any(list) => list.as_slice(),
        }
    }

    pub fn is_empty(&self) -> bool {
        let clauses = self.clauses();
        clauses.is_empty() || clauses.iter().all(RuleMatchClause::is_empty)
    }

    pub fn matches(&self, snap: &WindowSnapshot) -> bool {
        self.clauses().iter().any(|c| c.matches(snap))
    }

    pub fn matches_process(&self, process: &str) -> bool {
        let snap = WindowSnapshot::from_process(process);
        self.clauses()
            .iter()
            .any(|c| !c.process.is_empty() && matches_excluded_app(&snap.process, &c.process))
    }

    pub fn summary(&self) -> String {
        let mut procs = Vec::new();
        let mut class_count = 0usize;
        let mut title_count = 0usize;
        for c in self.clauses() {
            procs.extend(c.process.iter().cloned());
            class_count += c.window_class.len();
            title_count += c.window_title.len();
        }
        let mut parts = Vec::new();
        if let Some(first) = procs.first() {
            if procs.len() == 1 {
                parts.push(first.clone());
            } else {
                parts.push(format!("{first} +{}", procs.len() - 1));
            }
        }
        if class_count > 0 {
            parts.push(format!("{class_count} class"));
        }
        if title_count > 0 {
            parts.push(format!("{title_count} title"));
        }
        parts.join(" · ")
    }
}

/// Declarative capture & editability behavior attached to an `adapter` rule.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterSpec {
    #[serde(default)]
    pub mode: Option<RuleCaptureMode>,
    #[serde(default)]
    pub uia: UiaPolicy,
    #[serde(default)]
    pub editable: EditablePolicy,
    #[serde(default)]
    pub editable_cursors: Vec<CursorKind>,
    #[serde(default)]
    pub client_area_only: Option<bool>,
    #[serde(default)]
    pub client_insets: Option<WindowInsets>,
    #[serde(default)]
    pub suppress_non_ibeam: Option<bool>,
    #[serde(default)]
    pub cursor_exempt: Option<bool>,
    #[serde(default)]
    pub disable_triggers: Vec<RuleTriggerKind>,
    #[serde(default)]
    pub staged_write_ms: Option<u32>,
    #[serde(default)]
    pub auto_copy_ms: Option<u32>,
    #[serde(default)]
    pub allow_ctrl_c: Option<bool>,
    #[serde(default)]
    pub allow_deferred: Option<bool>,
    #[serde(default)]
    pub copy_shortcut: Option<CopyShortcut>,
    #[serde(default)]
    pub paste_shortcut: Option<PasteShortcut>,
    #[serde(default)]
    pub paste_settle_ms: Option<u32>,
    #[serde(default)]
    pub is_browser: bool,
    #[serde(default)]
    pub prefer_place: BarPlacePolicy,
    #[serde(default)]
    pub address_bar_ids: Vec<String>,
    #[serde(default)]
    pub title_suffixes: Vec<String>,
}

/// Raw JSON representation of one rule item inside a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawRuleItem {
    #[serde(default)]
    pub id: String,
    pub name: LocalizedText,
    #[serde(default)]
    pub description: Option<LocalizedText>,
    pub kind: RuleKind,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default = "default_one")]
    pub api_version: u32,
    #[serde(default)]
    pub min_app_version: Option<String>,
    #[serde(default = "default_true")]
    pub enabled_by_default: bool,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub patterns: Vec<String>,
    #[serde(default, rename = "match")]
    pub matcher: Option<RuleMatcher>,
    #[serde(default)]
    pub mode: Option<RuleCaptureMode>,
    #[serde(default)]
    pub adapter: Option<AdapterSpec>,
}

/// Raw JSON representation of a `mioclip.rules/v1` subscription manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawRuleManifest {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub id: String,
    pub name: LocalizedText,
    #[serde(default)]
    pub description: Option<LocalizedText>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub min_app_version: Option<String>,
    #[serde(default)]
    pub ttl_sec: Option<u64>,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub rules: Vec<RawRuleItem>,
}

/// Per-rule compatibility outcome so newer rules never break healthy sibling rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleSupportStatus {
    Supported,
    UpgradeRequired,
    Unsupported,
}

/// Structured manifest validation error code for UI & subscription diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RuleErrorCode {
    TooLarge,
    InvalidJson,
    InvalidSchema,
    UpgradeRequired,
    MissingField,
    InvalidIdentifier,
}

impl RuleErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TooLarge => "TOO_LARGE",
            Self::InvalidJson => "INVALID_JSON",
            Self::InvalidSchema => "INVALID_SCHEMA",
            Self::UpgradeRequired => "UPGRADE_REQUIRED",
            Self::MissingField => "MISSING_FIELD",
            Self::InvalidIdentifier => "INVALID_IDENTIFIER",
        }
    }
}

/// Error returned when an entire rule manifest cannot be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleManifestError {
    pub code: RuleErrorCode,
    pub message: String,
    pub required_version: Option<String>,
}

impl std::fmt::Display for RuleManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for RuleManifestError {}

/// Validated rule item ready for display and runtime compilation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRuleItem {
    pub id: String,
    pub name: LocalizedText,
    pub description: Option<LocalizedText>,
    pub kind: RuleKind,
    pub platforms: Vec<RulePlatform>,
    pub api_version: u32,
    pub enabled_by_default: bool,
    pub priority: i32,
    pub enabled: bool,
    pub status: RuleSupportStatus,
    pub compat_reason: Option<String>,
    pub required_version: Option<String>,
    pub patterns: Vec<String>,
    pub matcher: Option<RuleMatcher>,
    pub mode: Option<AppCaptureMode>,
    pub adapter: Option<AdapterSpec>,
}

impl ResolvedRuleItem {
    pub fn is_active(&self) -> bool {
        self.enabled && self.status == RuleSupportStatus::Supported
    }

    pub fn summary(&self) -> String {
        if self.kind == RuleKind::Website {
            if let Some(first) = self.patterns.first() {
                if self.patterns.len() == 1 {
                    return first.clone();
                }
                return format!("{first} +{}", self.patterns.len() - 1);
            }
            return String::new();
        }
        self.matcher
            .as_ref()
            .map(RuleMatcher::summary)
            .unwrap_or_default()
    }
}

/// Validated rule manifest paired with per-item compatibility status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRuleManifest {
    pub schema: String,
    pub id: String,
    pub name: LocalizedText,
    pub description: Option<LocalizedText>,
    pub author: Option<String>,
    pub homepage: Option<String>,
    pub version: String,
    pub updated_at: Option<String>,
    pub min_app_version: Option<String>,
    pub ttl_sec: Option<u64>,
    pub items: Vec<ResolvedRuleItem>,
}
