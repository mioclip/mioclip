//! Running an action.
//!
//! The stage after matching: the bar decided *which* buttons to show and the
//! user clicked one, and this crate makes something happen. It is the only
//! layer allowed to touch the world — clipboard, keyboard, shell — which is why
//! it is separate from `mioclip-ext`, where everything stays a pure function of
//! its inputs.
//!
//! ## Threading
//!
//! Never call [`run`] on the UI thread. `restore pasteboard` sleeps, a paste
//! has to wait for the target app, and a script host will wait on a subprocess.
//! Anything the UI must do comes back as an [`Effect`] to be posted to the
//! event loop.

pub mod builtin;
pub mod ui;
pub use ui as card;
pub mod fs_ops;
pub mod http;
pub mod javascript;
pub mod media;
pub mod module_rt;
pub mod shell;
pub mod speak;
pub mod steps;
pub mod storage;

mod open;
mod send;

use std::collections::{HashMap, HashSet};

use mioclip_ext::keycombo::Modifiers;
use mioclip_ext::model::Step;
use mioclip_ext::runtime::{CompiledAction, CompiledKind};
use mioclip_ext::url;

use serde::{Deserialize, Serialize};

pub use builtin::Builtin;
pub use open::dir_in_default_manager as open_dir_in_default_manager;
pub use open::{
    path_in_default_app as open_path_in_default_app,
    reveal_in_default_manager as open_reveal_in_default_manager, url as open_url,
};
pub use send::current_modifiers;

/// Everything about the click that invoked an action.
#[derive(Debug, Clone, Copy)]
pub struct Invocation<'a> {
    /// The selection in full, before any narrowing.
    pub full_text: &'a str,
    /// What the action acts on: narrowed by `requirements`, then cut down to
    /// the `regex` match. Usually, but not always, a substring of `full_text`
    /// — a `url` requirement can add a scheme that was never selected.
    pub matched: &'a str,
    /// Optional HTML fragment captured from Windows `CF_HTML`.
    pub html: Option<&'a str>,
    /// Optional Markdown converted from `html`.
    pub markdown: Option<&'a str>,
    /// Resolved option values, by identifier.
    pub options: &'a HashMap<String, String>,
    /// Option identifiers whose declared config type is `boolean`.
    /// When `Some`, only these identifiers coerce `"0"` / `"1"` to JS booleans;
    /// numeric string/multiple options stay strings.
    pub boolean_options: Option<&'a HashSet<String>>,
    /// Option identifiers whose declared config type is `number` / `integer`.
    /// When `Some`, finite numeric strings are coerced to JS numbers.
    pub number_options: Option<&'a HashSet<String>>,
    /// List item object injected for actions expanded via `from option` (`mioclip.item`).
    pub item: Option<&'a serde_json::Value>,
    /// Modifier keys held when the button was clicked.
    pub modifiers: Modifiers,
    /// Whether the source app can accept a paste. Governs whether
    /// `paste-result` pastes or falls back to copying.
    pub can_paste: bool,
    /// Whether the source app can accept a cut.
    pub can_cut: bool,
    /// Human-readable foreground app name (e.g. `"chrome"` / `"Notepad"`).
    pub app_name: &'a str,
    /// Foreground process the selection came from, lowercased basename
    /// (`"chrome.exe"`). PopClip calls the equivalent the bundle identifier;
    /// scripts receive it as an environment variable.
    pub process: &'a str,
    /// Rule-configured copy shortcut used by `before/after: copy` steps.
    pub copy_shortcut: mioclip_core::manifest::CopyShortcut,
    /// Rule-configured paste shortcut used by `paste`, `paste-plain`, `paste-result`, and JS `mioclip.paste()`.
    pub paste_shortcut: mioclip_core::manifest::PasteShortcut,
    /// Rule-configured paste settling wait before restoring the clipboard (`None` uses default 150ms).
    pub paste_settle_ms: Option<u32>,
}

/// Opt-in persistence slot for remembering a movable/detached window's last origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RememberPosition {
    Bool(bool),
    Key(String),
}

/// Orthogonal window behavior and host top-bar button visibility options
/// shared by `showText`, `showImage`, and `showUI` under `window: { ... }`.
///
/// The host close button (`×`) is always rendered unconditionally and cannot be
/// hidden by extensions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BubbleWindowOpts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub movable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_on_blur: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub always_on_top: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remember_position: Option<RememberPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_copy: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_pin: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_settings: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resizable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_width: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_height: Option<u16>,
}

impl BubbleWindowOpts {
    pub fn is_empty(&self) -> bool {
        self.movable.is_none()
            && self.close_on_blur.is_none()
            && self.always_on_top.is_none()
            && self.remember_position.is_none()
            && self.show_copy.is_none()
            && self.show_pin.is_none()
            && self.show_settings.is_none()
            && self.resizable.is_none()
            && self.min_width.is_none()
            && self.min_height.is_none()
    }

    /// Sanitizes persistence slot keys and resizable min dimensions.
    pub fn sanitized(mut self) -> Self {
        self.remember_position = self.remember_position.and_then(|rp| match rp {
            RememberPosition::Bool(b) => Some(RememberPosition::Bool(b)),
            RememberPosition::Key(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(RememberPosition::Key(trimmed.chars().take(64).collect()))
                }
            }
        });
        if let Some(w) = self.min_width {
            self.min_width = Some(w.clamp(220, 1000));
        }
        if let Some(h) = self.min_height {
            self.min_height = Some(h.clamp(160, 800));
        }
        if self.resizable == Some(true) {
            self.movable = Some(true);
        }
        self
    }

    pub fn is_resizable(&self) -> bool {
        self.resizable.unwrap_or(false)
    }

    pub fn remember_position_key(&self) -> Option<&str> {
        match &self.remember_position {
            Some(RememberPosition::Bool(true)) => Some("default"),
            Some(RememberPosition::Key(k)) if !k.trim().is_empty() => Some(k.trim()),
            _ => None,
        }
    }

    pub fn is_always_on_top(&self) -> bool {
        self.always_on_top.unwrap_or(false)
    }

    pub fn is_close_on_blur(&self) -> bool {
        self.close_on_blur.unwrap_or(!self.is_always_on_top())
    }

    pub fn is_movable(&self) -> bool {
        self.movable.unwrap_or(
            self.is_resizable()
                || self.remember_position_key().is_some()
                || !self.is_close_on_blur()
                || self.is_always_on_top(),
        )
    }

    pub fn uses_panel_window(&self) -> bool {
        self.is_movable() || !self.is_close_on_blur() || self.is_always_on_top()
    }

    pub fn allow_copy_button(&self, default_visible: bool) -> bool {
        self.show_copy.unwrap_or(default_visible)
    }

    /// Defaults to `false` on lightweight bubbles (opt-in via `showPin: true`),
    /// and `true` inside panel/detached windows so the user can toggle always-on-top
    /// unless explicitly hidden with `showPin: false`.
    pub fn allow_pin_button(&self, detached: bool) -> bool {
        self.show_pin
            .unwrap_or(detached || self.uses_panel_window())
    }

    pub fn allow_settings_button(&self) -> bool {
        self.show_settings.unwrap_or(false)
    }
}

/// What the UI must do once the action has run.
///
/// Everything needing a window ends up here, because [`run`] is on a worker
/// thread and Slint objects belong to the event loop.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    /// Show the result. `pastable` means the window may offer click-to-paste.
    ShowResult {
        text: String,
        pastable: bool,
        large: bool,
        preview: bool,
        window: BubbleWindowOpts,
    },
    /// Show an inline SVG, base64 data URI, or local raster image card inside the floating bubble.
    ShowImage {
        svg: Option<String>,
        data_uri: Option<String>,
        file_path: Option<String>,
        caption: String,
        width: u16,
        height: u16,
        window: BubbleWindowOpts,
    },
    /// Show a declarative structured UI panel (`mioclip.showUI`).
    ShowCard(Box<card::ResultCardDoc>),
    /// A tick or a cross.
    ShowStatus {
        ok: bool,
    },
    /// Open the extension's settings dialog.
    ShowSettings,
    /// Show the bar again for the same selection.
    Reappear,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePayload {
    pub svg: Option<String>,
    pub data_uri: Option<String>,
    pub file_path: Option<String>,
    pub caption: String,
    pub width: u16,
    pub height: u16,
    pub window: BubbleWindowOpts,
}

#[derive(Default)]
struct PerformOutcome {
    text: Option<String>,
    explicit_show: bool,
    show_large: bool,
    show_preview: bool,
    show_window: BubbleWindowOpts,
    show_image: Option<ImagePayload>,
    show_card: Option<card::ResultCardDoc>,
    show_settings: bool,
    failure_status: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ExecError {
    #[error("unknown built-in command {0:?}")]
    UnknownBuiltin(String),
    #[error("{kind} actions cannot run on Windows: {reason}")]
    Unsupported {
        kind: &'static str,
        reason: &'static str,
    },
    #[error("{0} actions are not implemented yet")]
    NotImplemented(&'static str),
    #[error("the {step:?} step needs a result, but the action produced none")]
    NoResult { step: Step },
    #[error("nothing would open {0:?}")]
    OpenFailed(String),
    #[error("could not put text on the clipboard")]
    ClipboardWrite,
    #[error("could not start {program:?}: {detail}")]
    Spawn { program: String, detail: String },
    #[error("a script file was named but the action has no package directory")]
    MissingBase,
    #[error("script file {name:?} is missing from the package")]
    MissingScript { name: String },
    #[error("script path {0:?} was rejected (forbidden traversal or absolute path)")]
    InvalidScriptPath(String),
    #[error("the script exited with status {code}{}", .detail.as_ref().map(|d| format!(": {d}")).unwrap_or_default())]
    ScriptStatus { code: i32, detail: Option<String> },
    #[error("the script did not finish within its timeout")]
    ScriptTimeout,
    #[error("the action was cancelled")]
    Cancelled,
    #[error("JavaScript error: {0}")]
    JavaScript(String),
    #[error("{0}")]
    Io(String),
}

/// Callback invoked when JS calls `mioclip.showText(...)` so streaming responses
/// can update the floating result bubble in real time before the script returns.
pub type LiveShowCallback =
    std::sync::Arc<dyn Fn(String, bool, bool, bool, BubbleWindowOpts) + Send + Sync>;

/// Callback invoked when JS calls declarative UI APIs (`showUI`, `patchUI`, `setUIState`, `toast`, `pushUI`, `popUI`).
/// The second argument is `single_entry_ignore_missing` for V1 single-node `patchUI(id, patch)` compat.
pub type LiveCardCallback = std::sync::Arc<dyn Fn(ui::UiUpdate, bool) + Send + Sync>;

#[derive(Clone)]
struct ExtensionScope {
    storage_dir: Option<std::path::PathBuf>,
    sync_storage_dir: Option<std::path::PathBuf>,
    secret_storage_dir: Option<std::path::PathBuf>,
    data_dir: Option<std::path::PathBuf>,
    cache_dir: Option<std::path::PathBuf>,
    extension_id: String,
}

std::thread_local! {
    static ACTIVE_CANCEL: std::cell::RefCell<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> =
        const { std::cell::RefCell::new(None) };
    static ACTIVE_LIVE_SHOW: std::cell::RefCell<Option<LiveShowCallback>> =
        const { std::cell::RefCell::new(None) };
    static ACTIVE_LIVE_CARD: std::cell::RefCell<Option<LiveCardCallback>> =
        const { std::cell::RefCell::new(None) };
    static ACTIVE_EXTENSION_SCOPE: std::cell::RefCell<Option<ExtensionScope>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `f` with a live result-bubble update callback active on the current worker thread.
pub fn with_live_show<R>(cb: LiveShowCallback, f: impl FnOnce() -> R) -> R {
    struct Guard(Option<LiveShowCallback>);
    impl Drop for Guard {
        fn drop(&mut self) {
            ACTIVE_LIVE_SHOW.with(|slot| {
                *slot.borrow_mut() = self.0.take();
            });
        }
    }
    let prev = ACTIVE_LIVE_SHOW.with(|slot| slot.replace(Some(cb)));
    let _guard = Guard(prev);
    f()
}

pub(crate) fn emit_live_show(
    text: String,
    pastable: bool,
    large: bool,
    preview: bool,
    window: BubbleWindowOpts,
) {
    ACTIVE_LIVE_SHOW.with(|slot| {
        if let Some(cb) = slot.borrow().as_ref() {
            cb(text, pastable, large, preview, window);
        }
    });
}

/// Runs `f` with a live structured-card update callback active on the current worker thread.
pub fn with_live_card<R>(cb: LiveCardCallback, f: impl FnOnce() -> R) -> R {
    struct Guard(Option<LiveCardCallback>);
    impl Drop for Guard {
        fn drop(&mut self) {
            ACTIVE_LIVE_CARD.with(|slot| {
                *slot.borrow_mut() = self.0.take();
            });
        }
    }
    let prev = ACTIVE_LIVE_CARD.with(|slot| slot.replace(Some(cb)));
    let _guard = Guard(prev);
    f()
}

pub(crate) fn has_live_card() -> bool {
    ACTIVE_LIVE_CARD.with(|slot| slot.borrow().is_some())
}

pub(crate) fn emit_live_card(update: ui::UiUpdate, single_entry_ignore_missing: bool) {
    ACTIVE_LIVE_CARD.with(|slot| {
        if let Some(cb) = slot.borrow().as_ref() {
            cb(update, single_entry_ignore_missing);
        }
    });
}

/// Runs `f` with a per-extension local/sync/secret storage and data directory scope active on the current worker thread.
pub fn with_extension_scope_full<R>(
    storage_dir: Option<std::path::PathBuf>,
    sync_storage_dir: Option<std::path::PathBuf>,
    secret_storage_dir: Option<std::path::PathBuf>,
    data_dir: Option<std::path::PathBuf>,
    extension_id: String,
    f: impl FnOnce() -> R,
) -> R {
    struct Guard(Option<ExtensionScope>);
    impl Drop for Guard {
        fn drop(&mut self) {
            ACTIVE_EXTENSION_SCOPE.with(|slot| {
                *slot.borrow_mut() = self.0.take();
            });
        }
    }
    let cache_dir = data_dir
        .as_ref()
        .and_then(|d| d.parent().map(|p| p.join("cache")));
    let next = Some(ExtensionScope {
        storage_dir,
        sync_storage_dir,
        secret_storage_dir,
        data_dir,
        cache_dir,
        extension_id,
    });
    let prev = ACTIVE_EXTENSION_SCOPE.with(|slot| slot.replace(next));
    let _guard = Guard(prev);
    f()
}

/// Runs `f` with a per-extension local/sync storage and data directory scope active on the current worker thread.
/// Derives `secret_storage_dir` as a sibling `secret_storage` directory next to `storage_dir` when set.
pub fn with_extension_scope<R>(
    storage_dir: Option<std::path::PathBuf>,
    sync_storage_dir: Option<std::path::PathBuf>,
    data_dir: Option<std::path::PathBuf>,
    extension_id: String,
    f: impl FnOnce() -> R,
) -> R {
    let secret_storage_dir = storage_dir
        .as_ref()
        .and_then(|d| d.parent().map(|p| p.join("secret_storage")));
    with_extension_scope_full(
        storage_dir,
        sync_storage_dir,
        secret_storage_dir,
        data_dir,
        extension_id,
        f,
    )
}

/// Runs `f` with a per-extension local storage target active on the current worker thread.
pub fn with_storage_scope<R>(
    storage_dir: Option<std::path::PathBuf>,
    extension_id: String,
    f: impl FnOnce() -> R,
) -> R {
    let data_dir = storage_dir.as_ref().map(|d| d.join("data"));
    with_extension_scope(storage_dir, None, data_dir, extension_id, f)
}

pub(crate) fn current_storage_target() -> Option<(std::path::PathBuf, String)> {
    ACTIVE_EXTENSION_SCOPE.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|s| s.storage_dir.clone().map(|d| (d, s.extension_id.clone())))
    })
}

pub(crate) fn current_sync_storage_target() -> Option<(std::path::PathBuf, String)> {
    ACTIVE_EXTENSION_SCOPE.with(|slot| {
        slot.borrow().as_ref().and_then(|s| {
            s.sync_storage_dir
                .clone()
                .map(|d| (d, s.extension_id.clone()))
        })
    })
}

pub(crate) fn current_secret_storage_target() -> Option<(std::path::PathBuf, String)> {
    ACTIVE_EXTENSION_SCOPE.with(|slot| {
        slot.borrow().as_ref().and_then(|s| {
            s.secret_storage_dir
                .clone()
                .map(|d| (d, s.extension_id.clone()))
        })
    })
}

pub(crate) fn current_data_dir_target() -> Option<(std::path::PathBuf, String)> {
    ACTIVE_EXTENSION_SCOPE.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|s| s.data_dir.clone().map(|d| (d, s.extension_id.clone())))
    })
}

pub(crate) fn current_cache_dir_target() -> Option<(std::path::PathBuf, String)> {
    ACTIVE_EXTENSION_SCOPE.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|s| s.cache_dir.clone().map(|d| (d, s.extension_id.clone())))
    })
}

pub(crate) fn current_extension_id() -> Option<String> {
    ACTIVE_EXTENSION_SCOPE.with(|slot| slot.borrow().as_ref().map(|s| s.extension_id.clone()))
}

/// Runs `f` with a cooperative cancellation flag active on the current worker thread.
pub fn with_cancel<R>(
    flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    f: impl FnOnce() -> R,
) -> R {
    struct Guard(Option<std::sync::Arc<std::sync::atomic::AtomicBool>>);
    impl Drop for Guard {
        fn drop(&mut self) {
            ACTIVE_CANCEL.with(|slot| {
                *slot.borrow_mut() = self.0.take();
            });
        }
    }
    let prev = ACTIVE_CANCEL.with(|slot| slot.replace(Some(flag)));
    let _guard = Guard(prev);
    f()
}

/// Returns whether the currently executing action on this thread has been cancelled.
pub(crate) fn is_cancelled() -> bool {
    ACTIVE_CANCEL.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Acquire))
    })
}

/// Resolves a relative script path strictly inside `base`, rejecting absolute paths,
/// Windows root-relative (`\foo`) or drive-relative (`D:foo`) paths, `..` traversal,
/// and symlinks pointing outside `base`.
pub(crate) fn resolve_script_file(
    base: Option<&std::path::Path>,
    file_name: &str,
) -> Result<std::path::PathBuf, ExecError> {
    use std::path::{Component, Path};

    let Some(base_dir) = base else {
        return Err(ExecError::MissingBase);
    };
    let file_bytes = file_name.as_bytes();
    let looks_windows_escape = file_name.starts_with('\\')
        || (file_bytes.len() >= 2 && file_bytes[0].is_ascii_alphabetic() && file_bytes[1] == b':');
    let file_path = Path::new(file_name);
    if looks_windows_escape
        || file_path.is_absolute()
        || file_path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(ExecError::InvalidScriptPath(file_name.to_owned()));
    }
    let path = base_dir.join(file_path);
    if !path.is_file() {
        return Err(ExecError::MissingScript {
            name: file_name.to_owned(),
        });
    }
    if !storage::path_is_inside_dir(&path, base_dir) {
        return Err(ExecError::InvalidScriptPath(file_name.to_owned()));
    }
    Ok(path)
}

/// Returns a cloned handle to the current thread's cooperative cancellation flag, if any.
pub(crate) fn current_cancel_flag() -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
    ACTIVE_CANCEL.with(|slot| slot.borrow().clone())
}

/// Run an action: `before` step, the action itself, `after` step.
///
/// A failure part-way through stops the rest. Half of a `copy` → run →
/// `paste-result` sequence is worse than none of it: the user would be left
/// with a clipboard they did not ask for and no idea why.
pub fn run(action: &CompiledAction, inv: &Invocation<'_>) -> Result<Effect, ExecError> {
    if let Some(step) = action.before {
        steps::before(step, inv)?;
    }
    if let CompiledKind::Module { source } = &action.kind {
        return module_rt::execute_module_action(
            source,
            action.base.as_deref(),
            &[0],
            action.after,
            action.restore_pasteboard,
            None,
            inv,
        );
    }
    let outcome = perform(action, inv)?;
    if outcome.show_settings {
        return Ok(Effect::ShowSettings);
    }
    if outcome.failure_status {
        return Ok(Effect::ShowStatus { ok: false });
    }
    if let Some(doc) = outcome.show_card {
        return Ok(Effect::ShowCard(Box::new(doc)));
    }
    if let Some(img) = outcome.show_image {
        return Ok(Effect::ShowImage {
            svg: img.svg,
            data_uri: img.data_uri,
            file_path: img.file_path,
            caption: img.caption,
            width: img.width,
            height: img.height,
            window: img.window,
        });
    }
    match action.after {
        Some(step) => steps::after(
            step,
            outcome.text.as_deref(),
            inv,
            action.restore_pasteboard,
        ),
        None if outcome.explicit_show => {
            Ok(outcome
                .text
                .map_or(Effect::None, |text| Effect::ShowResult {
                    text,
                    pastable: outcome.show_preview && inv.can_paste,
                    large: outcome.show_large,
                    preview: outcome.show_preview,
                    window: outcome.show_window,
                }))
        }
        None => Ok(Effect::None),
    }
}

/// The action itself.
fn perform(action: &CompiledAction, inv: &Invocation<'_>) -> Result<PerformOutcome, ExecError> {
    match &action.kind {
        CompiledKind::Url { template, flags } => {
            // Holding Alt asks for an exact-phrase search; the config
            // cannot know, so it is filled in here.
            let flags = url::UrlFlags {
                verbatim: inv.modifiers.alt,
                ..*flags
            };
            let target = url::expand(template, inv.matched, inv.options, flags);
            open::url(&target)?;
            Ok(PerformOutcome::default())
        }

        CompiledKind::Keys { steps } => {
            let unresolved = send::play(steps);
            if unresolved > 0 {
                tracing::warn!(
                    unresolved,
                    "some chords have no key on the active keyboard layout"
                );
            }
            Ok(PerformOutcome::default())
        }

        CompiledKind::Builtin { command } => Ok(PerformOutcome {
            text: run_builtin(builtin::parse(command)?, inv)?,
            ..Default::default()
        }),

        // A label. Several official extensions exist only to compute and show
        // a value, so this is a legitimate action, not a stub.
        CompiledKind::Display | CompiledKind::Submenu { .. } | CompiledKind::Separator => {
            Ok(PerformOutcome::default())
        }

        CompiledKind::Shell {
            source,
            interpreter,
            stdin,
        } => Ok(PerformOutcome {
            text: shell::run(
                source,
                interpreter.as_deref(),
                stdin.as_deref(),
                action.base.as_deref(),
                action.identifier.as_deref(),
                inv,
            )?,
            ..Default::default()
        }),

        CompiledKind::JavaScript { source } => {
            let out = javascript::run_outcome(
                source,
                action.base.as_deref(),
                action.identifier.as_deref(),
                inv,
            )?;
            Ok(PerformOutcome {
                text: out.text,
                explicit_show: out.explicit_show,
                show_large: out.show_large,
                show_preview: out.show_preview,
                show_window: out.show_window,
                show_image: out.show_image,
                show_card: out.show_card,
                show_settings: out.show_settings,
                failure_status: out.failure_status,
            })
        }
        CompiledKind::Module { source } => {
            match module_rt::execute_module_action(
                source,
                action.base.as_deref(),
                &[0],
                action.after,
                action.restore_pasteboard,
                None,
                inv,
            )? {
                Effect::ShowResult {
                    text,
                    large,
                    preview,
                    window,
                    ..
                } => Ok(PerformOutcome {
                    text: Some(text),
                    explicit_show: true,
                    show_large: large,
                    show_preview: preview,
                    show_window: window,
                    ..Default::default()
                }),
                Effect::ShowCard(doc) => Ok(PerformOutcome {
                    show_card: Some(*doc),
                    ..Default::default()
                }),
                Effect::ShowImage {
                    svg,
                    data_uri,
                    file_path,
                    caption,
                    width,
                    height,
                    window,
                } => Ok(PerformOutcome {
                    show_image: Some(ImagePayload {
                        svg,
                        data_uri,
                        file_path,
                        caption,
                        width,
                        height,
                        window,
                    }),
                    ..Default::default()
                }),
                Effect::ShowSettings => Ok(PerformOutcome {
                    show_settings: true,
                    ..Default::default()
                }),
                Effect::ShowStatus { ok: false } => Ok(PerformOutcome {
                    failure_status: true,
                    ..Default::default()
                }),
                _ => Ok(PerformOutcome::default()),
            }
        }

        CompiledKind::Unsupported { kind, reason } => Err(ExecError::Unsupported { kind, reason }),
    }
}

fn run_builtin(command: Builtin, inv: &Invocation<'_>) -> Result<Option<String>, ExecError> {
    if let Some(text) = command.transform(inv.matched) {
        return Ok(Some(text));
    }
    match command {
        Builtin::Copy => {
            if !mioclip_core::capture::clipboard::write_text(inv.matched) {
                return Err(ExecError::ClipboardWrite);
            }
        }
        Builtin::Cut => steps::before(Step::Cut, inv)?,
        Builtin::Paste => steps::before(Step::Paste, inv)?,
        Builtin::Open => open::url(inv.matched)?,
        Builtin::Mail => open::url(&format!("mailto:{}", inv.matched.trim()))?,
        // Every remaining variant is a transform, handled above.
        other => unreachable!("{other:?} is a transform"),
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every command is either a transform or handled by `run_builtin`; the
    /// `unreachable!` there depends on it, so make the split explicit.
    #[test]
    fn transforms_and_effects_partition_the_command_set() {
        for name in ["copy", "cut", "paste", "open", "mail"] {
            assert!(!Builtin::parse(name).unwrap().is_transform());
        }
        for name in ["upper", "lower", "title", "trim"] {
            let command = Builtin::parse(name).unwrap();
            assert!(command.is_transform());
            assert!(command.transform("x").is_some());
        }
    }

    #[test]
    fn an_unknown_command_names_itself() {
        assert_eq!(
            builtin::parse("frobnicate"),
            Err(ExecError::UnknownBuiltin("frobnicate".into()))
        );
    }

    #[test]
    fn javascript_show_text_emits_show_result_effect() {
        let options = HashMap::new();
        let action = CompiledAction {
            title: "Pinyin".into(),
            identifier: None,
            icon: None,
            matcher: mioclip_ext::Matcher::default(),
            kind: CompiledKind::JavaScript {
                source: mioclip_ext::ScriptSource::Inline("mioclip.showText('wén běn');".into()),
            },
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
            base: None,
        };
        let inv = Invocation {
            full_text: "文本",
            matched: "文本",
            html: None,
            markdown: None,
            options: &options,
            boolean_options: None,
            number_options: None,
            item: None,
            modifiers: Modifiers::default(),
            can_paste: false,
            can_cut: false,
            app_name: "notepad",
            process: "notepad.exe",
            copy_shortcut: Default::default(),
            paste_shortcut: Default::default(),
            paste_settle_ms: None,
        };
        let eff = run(&action, &inv).unwrap();
        assert_eq!(
            eff,
            Effect::ShowResult {
                text: "wén běn".into(),
                pastable: false,
                large: false,
                preview: false,
                window: Default::default(),
            }
        );
    }

    #[test]
    fn resolve_script_file_blocks_windows_and_parent_escapes() {
        let dir = std::env::temp_dir().join(format!("mioclip_script_guard_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok_file = dir.join("main.js");
        std::fs::write(&ok_file, "1;").unwrap();

        assert_eq!(resolve_script_file(Some(&dir), "main.js").unwrap(), ok_file);
        for bad in [
            "../evil.js",
            "sub/../../evil.js",
            r"\Windows\Temp\evil.js",
            "/etc/passwd",
            "D:evil.js",
        ] {
            let err = resolve_script_file(Some(&dir), bad);
            assert!(
                matches!(err, Err(ExecError::InvalidScriptPath(_))),
                "expected InvalidScriptPath for {bad:?}, got {err:?}"
            );
        }
        assert!(matches!(
            resolve_script_file(Some(&dir), "missing.js"),
            Err(ExecError::MissingScript { .. })
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn module_action_with_copy_result_runs_after_step_once() {
        let options = HashMap::new();
        let action = CompiledAction {
            title: "Mod".into(),
            identifier: None,
            icon: None,
            matcher: mioclip_ext::Matcher::default(),
            kind: CompiledKind::Module {
                source: mioclip_ext::ScriptSource::Inline(
                    "module.exports = { actions: [{ title: 'Go', code: () => 'hello' }] };".into(),
                ),
            },
            before: None,
            after: Some(Step::CopyResult),
            stay_visible: false,
            capture_html: false,
            restore_pasteboard: false,
            from_option: None,
            icon_field: None,
            title_field: None,
            submenu_option: None,
            auto_unwrap: true,
            submenu: Vec::new(),
            base: None,
        };
        let inv = Invocation {
            full_text: "hi",
            matched: "hi",
            html: None,
            markdown: None,
            options: &options,
            boolean_options: None,
            number_options: None,
            item: None,
            modifiers: Modifiers::default(),
            can_paste: false,
            can_cut: false,
            app_name: "notepad",
            process: "notepad.exe",
            copy_shortcut: Default::default(),
            paste_shortcut: Default::default(),
            paste_settle_ms: None,
        };
        let res = run(&action, &inv);
        #[cfg(any(windows, target_os = "macos"))]
        assert_eq!(
            res.expect("module action should not fail with NoResult"),
            Effect::None
        );
        #[cfg(target_os = "linux")]
        assert!(
            matches!(res, Ok(Effect::None) | Err(ExecError::ClipboardWrite)),
            "module action must not fail with NoResult, got {res:?}"
        );
    }
}
