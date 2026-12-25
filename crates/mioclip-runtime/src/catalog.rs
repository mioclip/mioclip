use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crate::{
    settings::{self, Settings},
    types::*,
};
use mioclip_core::Selection;
use mioclip_ext::list_item::{
    list_item_is_enabled, list_item_satisfies_required, resolve_list_item_display,
};
use mioclip_ext::model::ListFieldKind;
use mioclip_ext::registry::{self, ExtensionEntry};
use mioclip_ext::requirement::Context;
use mioclip_ext::{CompiledAction, Extension, OptionType, compile_extension_in};
/// Everything the bar can offer, assembled from the built-ins plus whatever
/// is installed, in the user's saved order.
///
/// A broken extension becomes a failed entry in the list and nothing more.
/// Refusing to start because one config on disk is malformed would be the
/// worst possible failure mode for a program that lives in the tray.
pub fn load_all(settings: &Settings) -> (Vec<ExtensionEntry>, Vec<Offer>) {
    // The built-ins come first the way PopClip's do: one entry per action,
    // each switchable and movable on its own, not one bundled pseudo-entry.
    let mut entries = builtin_entries();

    if let Some(dir) = settings::extensions_dir()
        && dir.is_dir()
    {
        match registry::scan_directory(&dir) {
            Ok(scanned) => entries.extend(scanned),
            Err(e) => tracing::warn!("could not scan {}: {e}", dir.display()),
        }
    }
    apply_platform_gate(&mut entries);
    apply_version_gate(&mut entries, mioclip_core::manifest::CURRENT_APP_VERSION);

    // Restore user-saved separators from settings.extension_order
    for id in &settings.extension_order {
        if id.starts_with(SEPARATOR_ID_PREFIX) {
            entries.push(ExtensionEntry {
                path: std::path::PathBuf::new(),
                name: "Separator".into(),
                identifier: Some(id.clone()),
                state: mioclip_ext::registry::ExtensionState::Enabled,
                action_count: 0,
                warnings: Vec::new(),
                error: None,
                extension: None,
            });
        }
    }

    // Restore user-saved folders from settings.extension_folders
    for folder in &settings.extension_folders {
        entries.push(ExtensionEntry {
            path: std::path::PathBuf::new(),
            name: folder.name.clone(),
            identifier: Some(folder.id.clone()),
            state: mioclip_ext::registry::ExtensionState::Enabled,
            action_count: folder.items.len(),
            warnings: Vec::new(),
            error: None,
            extension: None,
        });
    }

    // Apply the user's off-switches…
    for entry in &mut entries {
        if !matches!(entry.state, mioclip_ext::registry::ExtensionState::Failed)
            && settings.disabled_extensions.contains(&entry_id(entry))
        {
            entry.disable();
        }
    }
    // …and their order. Anything explicitly ordered comes first in that order;
    // unlisted extensions follow at the end, sorted alphabetically by name.
    let position = |entry: &ExtensionEntry| {
        (
            settings
                .extension_order
                .iter()
                .position(|id| id == &entry_id(entry))
                .unwrap_or(usize::MAX),
            entry.name.to_lowercase(),
        )
    };
    entries.sort_by_key(|entry| position(entry));
    entries.shrink_to_fit();

    let mut actions = compose_with_folders(
        &entries,
        &settings.extension_folders,
        &settings.extension_icons,
        &settings.merged_extension_options(),
    );
    apply_extension_app_filters(&mut actions, &settings.extension_app_filters);
    (entries, actions)
}

fn apply_filter_to_compiled_action(
    action: &mut CompiledAction,
    filter: &settings::ExtensionAppFilter,
) {
    match filter.mode {
        settings::ExtensionAppFilterMode::All => return,
        settings::ExtensionAppFilterMode::Only => {
            action.matcher.add_user_required_apps(filter.apps.clone());
        }
        settings::ExtensionAppFilterMode::Exclude => {
            action.matcher.add_user_excluded_apps(filter.apps.clone());
        }
    }
    for sub in &mut action.submenu {
        apply_filter_to_compiled_action(sub, filter);
    }
    if let mioclip_ext::runtime::CompiledKind::Submenu { items } = &mut action.kind {
        for sub in items {
            apply_filter_to_compiled_action(sub, filter);
        }
    }
}

/// Applies user-configured per-extension app filters onto all compiled offers
/// (including nested folders and submenu actions).
pub fn apply_extension_app_filters(
    offers: &mut [Offer],
    filters: &HashMap<String, settings::ExtensionAppFilter>,
) {
    if filters.is_empty() {
        return;
    }
    for offer in offers {
        if let Some(filter) = filters.get(&offer.extension_id)
            && filter.is_active()
        {
            apply_filter_to_compiled_action(&mut offer.action, filter);
        }
        if let Some(children) = &mut offer.folder_children {
            apply_extension_app_filters(children, filters);
        }
    }
}

pub fn resolve_extension_options(
    extension: &Extension,
    stored: Option<&HashMap<String, String>>,
) -> Arc<HashMap<String, String>> {
    let mut map = HashMap::new();
    for def in &extension.options {
        if def.is_supported_on_current_os()
            && !matches!(def.kind, mioclip_ext::model::OptionType::Heading)
        {
            map.insert(def.identifier.clone(), option_value(def, stored));
        }
    }
    map.shrink_to_fit();
    Arc::new(map)
}

pub fn resolve_boolean_options(extension: &Extension) -> Arc<HashSet<String>> {
    let mut set: HashSet<String> = extension
        .options
        .iter()
        .filter(|def| {
            def.is_supported_on_current_os()
                && matches!(def.kind, mioclip_ext::model::OptionType::Boolean)
        })
        .map(|def| def.identifier.clone())
        .collect();
    set.shrink_to_fit();
    Arc::new(set)
}

pub fn resolve_number_options(extension: &Extension) -> Arc<HashSet<String>> {
    let mut set: HashSet<String> = extension
        .options
        .iter()
        .filter(|def| {
            def.is_supported_on_current_os()
                && matches!(
                    def.kind,
                    OptionType::Number { .. } | OptionType::Range { .. }
                )
        })
        .map(|def| def.identifier.clone())
        .collect();
    set.shrink_to_fit();
    Arc::new(set)
}

pub fn resolve_secret_options(extension: &Extension) -> Arc<HashSet<String>> {
    let mut set: HashSet<String> = extension
        .options
        .iter()
        .filter(|def| def.is_supported_on_current_os() && matches!(def.kind, OptionType::Secret))
        .map(|def| def.identifier.clone())
        .collect();
    set.shrink_to_fit();
    Arc::new(set)
}

/// Compile the enabled entries, in order, into the bar's action list.
pub fn compose(
    entries: &[ExtensionEntry],
    custom_icons: &std::collections::HashMap<String, String>,
    stored_options: &HashMap<String, HashMap<String, String>>,
) -> Vec<Offer> {
    compose_with_folders(entries, &[], custom_icons, stored_options)
}

/// Returns true when `offer` is an extension-declared pure `submenu:` action
/// (as opposed to a user-created toolbar folder or a primary+right-click submenu).
pub fn is_extension_submenu(offer: &Offer) -> bool {
    !offer.extension_id.starts_with(FOLDER_ID_PREFIX)
        && matches!(
            offer.action.kind,
            mioclip_ext::runtime::CompiledKind::Submenu { .. }
        )
}

/// Returns true when a submenu declares `submenu option: <bool_id>` and that option
/// is currently off (`!= "1"`), requesting flat expansion on the parent bar.
pub fn submenu_should_flatten(offer: &Offer, global_options: &HashMap<String, String>) -> bool {
    let Some(opt_id) = offer.action.submenu_option.as_deref() else {
        return false;
    };
    let effective = if !offer.options.is_empty() {
        &offer.options
    } else {
        global_options
    };
    effective.get(opt_id).map(String::as_str).unwrap_or("0") != "1"
}

fn single_matched_child(children: &[Option<LiveButton>]) -> Option<&LiveButton> {
    let mut found = None;
    for btn in children.iter().flatten() {
        if found.is_some() {
            return None;
        }
        found = Some(btn);
    }
    found
}

fn resolve_file_icon(raw_icon: &str, base: Option<&std::path::Path>) -> Option<String> {
    let trimmed = raw_icon.trim();
    let (preserve_prefix, rest) = if let Some(after) = trimmed.strip_prefix("preserve-color ") {
        ("preserve-color ", after.trim())
    } else {
        ("", trimmed)
    };
    let rel = rest.strip_prefix("file:")?.trim();
    if rel.is_empty()
        || !rel.to_ascii_lowercase().ends_with(".svg")
        || rel.contains("..")
        || rel.starts_with('/')
        || rel.starts_with('\\')
        || rel.contains(':')
    {
        return None;
    }
    let dir = base?;
    let path = dir.join(rel);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 4096 {
        return None;
    }
    let content = std::fs::read_to_string(&path).ok()?;
    Some(format!("{preserve_prefix}{}", content.trim()))
}

#[allow(clippy::too_many_arguments)]
fn build_compiled_action_offers(
    action: CompiledAction,
    extension: &Extension,
    id: &str,
    ext_options: &Arc<HashMap<String, String>>,
    bool_options: &Arc<HashSet<String>>,
    num_options: &Arc<HashSet<String>>,
    secret_options: &Arc<HashSet<String>>,
    custom_icon: Option<String>,
    ext_fallback_icon: Option<&str>,
    builtin: bool,
) -> Vec<Offer> {
    if action.from_option.is_some() {
        return expand_from_option(
            action,
            extension,
            id,
            ext_options,
            bool_options,
            num_options,
            secret_options,
            ext_fallback_icon,
            builtin,
        );
    }
    if matches!(
        action.kind,
        mioclip_ext::runtime::CompiledKind::Submenu { .. }
    ) {
        let mut parent = action;
        let items = match &mut parent.kind {
            mioclip_ext::runtime::CompiledKind::Submenu { items } => std::mem::take(items),
            _ => Vec::new(),
        };
        let mut child_offers: Vec<Offer> = Vec::new();
        for child in items {
            if matches!(child.kind, mioclip_ext::runtime::CompiledKind::Separator) {
                if child_offers.last().is_some_and(|o| !o.is_separator) {
                    child_offers.push(separator_offer());
                }
                continue;
            }
            let expanded = build_compiled_action_offers(
                child,
                extension,
                id,
                ext_options,
                bool_options,
                num_options,
                secret_options,
                None,
                ext_fallback_icon,
                builtin,
            );
            child_offers.extend(expanded);
        }
        while child_offers.last().is_some_and(|o| o.is_separator) {
            child_offers.pop();
        }
        return vec![Offer {
            extension_id: id.to_owned(),
            action: parent,
            builtin,
            is_separator: false,
            custom_icon,
            options: Arc::clone(ext_options),
            boolean_options: Arc::clone(bool_options),
            number_options: Arc::clone(num_options),
            secret_options: Arc::clone(secret_options),
            item: None,
            folder_children: Some(child_offers),
        }];
    }
    let mut action = action;
    if let Some(ref raw_icon) = action.icon
        && let Some(resolved) = resolve_file_icon(raw_icon, action.base.as_deref())
    {
        action.icon = Some(resolved);
    }
    vec![Offer {
        extension_id: id.to_owned(),
        action,
        builtin,
        is_separator: false,
        custom_icon,
        options: Arc::clone(ext_options),
        boolean_options: Arc::clone(bool_options),
        number_options: Arc::clone(num_options),
        secret_options: Arc::clone(secret_options),
        item: None,
        folder_children: None,
    }]
}

fn compile_entry_offers(
    entry: &ExtensionEntry,
    custom_icons: &HashMap<String, String>,
    stored_options: &HashMap<String, HashMap<String, String>>,
) -> Vec<Offer> {
    let mut actions = Vec::new();
    let Some(extension) = &entry.extension else {
        return actions;
    };
    let id = entry_id(entry);
    let custom_icon = custom_icons.get(&id).cloned();
    let ext_options = resolve_extension_options(extension, stored_options.get(&id));
    let bool_options = resolve_boolean_options(extension);
    let num_options = resolve_number_options(extension);
    let secret_options = resolve_secret_options(extension);
    let base = (!is_builtin(entry)).then_some(entry.path.as_path());
    match compile_extension_in(extension, base) {
        Ok(compiled) => {
            for warning in &compiled.warnings {
                tracing::warn!("{}: {warning}", entry.name);
            }
            let builtin = is_builtin(entry);
            let ext_fallback_icon = custom_icon.as_deref().or(extension.icon.as_deref());
            for action in compiled.actions {
                actions.extend(build_compiled_action_offers(
                    action,
                    extension,
                    &id,
                    &ext_options,
                    &bool_options,
                    &num_options,
                    &secret_options,
                    custom_icon.clone(),
                    ext_fallback_icon,
                    builtin,
                ));
            }
        }
        Err(e) => tracing::warn!("{}: {e}", entry.name),
    }
    actions
}

/// Maximum nesting depth for user-created extension folders.
pub const MAX_FOLDER_DEPTH: usize = 4;

fn separator_offer() -> Offer {
    Offer {
        extension_id: String::new(),
        action: CompiledAction::separator(),
        builtin: false,
        is_separator: true,
        custom_icon: None,
        options: Arc::default(),
        boolean_options: Arc::default(),
        number_options: Arc::default(),
        secret_options: Arc::default(),
        item: None,
        folder_children: None,
    }
}

fn build_folder_offer(
    folder: &settings::ExtensionFolder,
    folder_map: &HashMap<&str, &settings::ExtensionFolder>,
    compiled_by_id: &HashMap<String, Vec<Offer>>,
    custom_icons: &HashMap<String, String>,
    disabled_set: &HashSet<String>,
    depth: usize,
    visiting: &mut HashSet<String>,
) -> Option<Offer> {
    if depth >= MAX_FOLDER_DEPTH || disabled_set.contains(&folder.id) {
        return None;
    }
    if !visiting.insert(folder.id.clone()) {
        return None;
    }
    let mut children = Vec::new();
    let mut has_real = false;
    for child_id in &folder.items {
        if child_id.starts_with(SEPARATOR_ID_PREFIX) {
            if has_real && !children.last().is_some_and(|o: &Offer| o.is_separator) {
                children.push(separator_offer());
            }
            continue;
        }
        if child_id.starts_with(FOLDER_ID_PREFIX) {
            if let Some(sub_folder) = folder_map.get(child_id.as_str())
                && let Some(sub_offer) = build_folder_offer(
                    sub_folder,
                    folder_map,
                    compiled_by_id,
                    custom_icons,
                    disabled_set,
                    depth + 1,
                    visiting,
                )
            {
                children.push(sub_offer);
                has_real = true;
            }
            continue;
        }
        if let Some(child_offers) = compiled_by_id.get(child_id)
            && !child_offers.is_empty()
        {
            children.extend(child_offers.iter().cloned());
            has_real = true;
        }
    }
    visiting.remove(&folder.id);
    while children.last().is_some_and(|o| o.is_separator) {
        children.pop();
    }
    if !has_real || children.is_empty() {
        return None;
    }
    let icon = folder
        .icon
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| Some("folder".into()));
    let folder_action = CompiledAction {
        title: folder.name.clone(),
        identifier: Some(folder.id.clone()),
        icon,
        matcher: mioclip_ext::matching::Matcher::new(
            mioclip_ext::requirement::Requirements::default_text(),
        ),
        kind: mioclip_ext::runtime::CompiledKind::Submenu { items: Vec::new() },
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
    Some(Offer {
        extension_id: folder.id.clone(),
        action: folder_action,
        builtin: false,
        is_separator: false,
        custom_icon: custom_icons.get(&folder.id).cloned(),
        options: Arc::default(),
        boolean_options: Arc::default(),
        number_options: Arc::default(),
        secret_options: Arc::default(),
        item: None,
        folder_children: Some(children),
    })
}

/// Compile enabled entries and user-created folders (including nested folders
/// up to [`MAX_FOLDER_DEPTH`]) into the bar's action list. Any extension, folder,
/// or separator assigned inside a folder is omitted from the top level.
pub fn compose_with_folders(
    entries: &[ExtensionEntry],
    folders: &[settings::ExtensionFolder],
    custom_icons: &HashMap<String, String>,
    stored_options: &HashMap<String, HashMap<String, String>>,
) -> Vec<Offer> {
    let mut in_folder: HashSet<&str> = HashSet::new();
    let folder_map: HashMap<&str, &settings::ExtensionFolder> = folders
        .iter()
        .map(|f| {
            for child_id in &f.items {
                in_folder.insert(child_id.as_str());
            }
            (f.id.as_str(), f)
        })
        .collect();

    let mut disabled_set: HashSet<String> = HashSet::new();
    let mut compiled_by_id: HashMap<String, Vec<Offer>> = HashMap::new();
    for entry in entries {
        let id = entry_id(entry);
        if !entry.is_enabled() {
            disabled_set.insert(id);
            continue;
        }
        if is_separator(entry) || is_folder(entry) {
            continue;
        }
        let offers = compile_entry_offers(entry, custom_icons, stored_options);
        if !offers.is_empty() {
            compiled_by_id.insert(id, offers);
        }
    }

    let mut actions = Vec::new();
    for entry in entries {
        let id = entry_id(entry);
        if in_folder.contains(id.as_str()) {
            continue;
        }
        if is_separator(entry) {
            actions.push(separator_offer());
            continue;
        }
        if !entry.is_enabled() {
            continue;
        }
        if is_folder(entry) {
            let Some(folder) = folder_map.get(id.as_str()) else {
                continue;
            };
            let mut visiting = HashSet::new();
            if let Some(offer) = build_folder_offer(
                folder,
                &folder_map,
                &compiled_by_id,
                custom_icons,
                &disabled_set,
                0,
                &mut visiting,
            ) {
                actions.push(offer);
            }
            continue;
        }
        if let Some(offers) = compiled_by_id.remove(&id) {
            actions.extend(offers);
        }
    }
    actions.shrink_to_fit();
    actions
}

fn normalize_item_for_js(
    fields: &[mioclip_ext::model::ListFieldDef],
    item: &mut serde_json::Map<String, serde_json::Value>,
) {
    use serde_json::Value;
    item.insert("enabled".to_owned(), Value::Bool(true));
    for f in fields {
        let Some(val) = item.get_mut(&f.identifier) else {
            continue;
        };
        match f.kind {
            ListFieldKind::Boolean => {
                if let Some(s) = val.as_str() {
                    let b = s.trim() == "1" || s.trim().eq_ignore_ascii_case("true");
                    *val = Value::Bool(b);
                }
            }
            ListFieldKind::Number { integer, .. } | ListFieldKind::Range { integer, .. } => {
                if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty())
                    && let Ok(n) = s.parse::<f64>()
                    && n.is_finite()
                {
                    if integer && n.fract() == 0.0 && n >= i64::MIN as f64 && n <= i64::MAX as f64 {
                        *val = Value::Number((n as i64).into());
                    } else if let Some(num) = serde_json::Number::from_f64(n) {
                        *val = Value::Number(num);
                    }
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_from_option(
    compiled_action: CompiledAction,
    ext: &Extension,
    ext_id: &str,
    ext_options: &Arc<HashMap<String, String>>,
    bool_options: &Arc<HashSet<String>>,
    num_options: &Arc<HashSet<String>>,
    secret_options: &Arc<HashSet<String>>,
    extension_fallback_icon: Option<&str>,
    builtin: bool,
) -> Vec<Offer> {
    let Some(opt_id) = compiled_action.from_option.clone() else {
        return Vec::new();
    };
    let Some(opt_def) = ext.options.iter().find(|o| o.identifier == opt_id) else {
        tracing::warn!(extension = %ext_id, option = %opt_id, "from option references unknown option");
        return Vec::new();
    };
    if !opt_def.is_supported_on_current_os() {
        return Vec::new();
    }
    let OptionType::List { fields, .. } = &opt_def.kind else {
        tracing::warn!(extension = %ext_id, option = %opt_id, "from option must reference a list option");
        return Vec::new();
    };
    let raw_json = ext_options.get(&opt_id).map(String::as_str).unwrap_or("[]");
    let items: Vec<serde_json::Map<String, serde_json::Value>> =
        match serde_json::from_str(raw_json) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(
                    extension = %ext_id,
                    option = %opt_id,
                    error = %e,
                    "invalid list option JSON"
                );
                return Vec::new();
            }
        };

    let fallback_icon = extension_fallback_icon.or(compiled_action.icon.as_deref());
    let mut out = Vec::new();
    for (idx, mut item_map) in items.into_iter().enumerate() {
        if !list_item_is_enabled(&item_map) || !list_item_satisfies_required(fields, &item_map) {
            continue;
        }
        let (resolved_icon, resolved_title) = resolve_list_item_display(
            fields,
            &item_map,
            fallback_icon,
            out.len(),
            compiled_action.icon_field.as_deref(),
            compiled_action.title_field.as_deref(),
        );
        let mut cloned = compiled_action.clone();
        cloned.title = resolved_title;
        cloned.icon = resolved_icon;
        if cloned.identifier.is_none() {
            cloned.identifier = Some(format!("{opt_id}:{idx}"));
        }
        normalize_item_for_js(fields, &mut item_map);
        out.push(Offer {
            extension_id: ext_id.to_owned(),
            action: cloned,
            builtin,
            is_separator: false,
            custom_icon: None,
            options: Arc::clone(ext_options),
            boolean_options: Arc::clone(bool_options),
            number_options: Arc::clone(num_options),
            secret_options: Arc::clone(secret_options),
            item: Some(Arc::new(serde_json::Value::Object(item_map))),
            folder_children: None,
        });
    }
    out
}

/// Marks entries that do not support the current OS as failed so synced or
/// manually dropped extensions cannot be force-enabled or touch `disabled_extensions`.
pub fn apply_platform_gate(entries: &mut [ExtensionEntry]) {
    for entry in entries {
        let Some(ext) = entry.extension.as_ref() else {
            continue;
        };
        if let Some(msg) = ext.unsupported_platform_message() {
            entry.state = mioclip_ext::registry::ExtensionState::Failed;
            entry.error = Some(msg);
            entry.extension = None;
            entry.action_count = 0;
        }
    }
}

/// Marks entries whose `mioclip version` exceeds `current_app_version` as failed
/// so synced or manually dropped extensions never crash or silently misfire on older builds.
pub fn apply_version_gate(entries: &mut [ExtensionEntry], current_app_version: &str) {
    for entry in entries {
        let Some(ext) = entry.extension.as_ref() else {
            continue;
        };
        if let Some(req) = ext.required_app_upgrade(current_app_version) {
            entry.state = mioclip_ext::registry::ExtensionState::Failed;
            entry.error = Some(format!(
                "需要 MioClip v{req} 或更高版本 / Requires MioClip v{req} or later"
            ));
            entry.extension = None;
            entry.action_count = 0;
        }
    }
}

/// The built-in actions, one entry each — the way PopClip ships Copy, Paste
/// and Search as individually managed extensions.
///
/// Each goes through the same JSON → model → compile pipeline a package
/// extension goes through, so the built-ins double as a check that the model
/// can express what we ask users to express.
///
/// Paste leads: the long-press gesture exists to make it one hold away.
pub fn builtin_entries() -> Vec<ExtensionEntry> {
    const CONFIGS: &[(&str, &str)] = &[
        (
            "mioclip.open-link",
            r#"{ "name": { "en": "Open Link", "zh": "打开链接" }, "description": { "en": "Open URL in default browser", "zh": "在默认浏览器中打开网址" }, "actions": [{ "title": { "en": "Open Link", "zh": "打开链接" }, "icon": "link", "command": "open", "requirements": ["url"] }] }"#,
        ),
        (
            "mioclip.search",
            r#"{ "name": { "en": "Search", "zh": "搜索" }, "description": { "en": "Search selected text with chosen search engine", "zh": "使用自选搜索引擎搜索所选文本" }, "options": [{ "identifier": "engine", "label": { "en": "Search Engine", "zh": "搜索引擎" }, "type": "multiple", "values": ["https://www.bing.com/search?q=", "https://www.google.com/search?q=", "https://www.baidu.com/s?wd=", "https://duckduckgo.com/?q="], "value labels": ["Bing", "Google", "Baidu (百度)", "DuckDuckGo"], "default value": "https://www.bing.com/search?q=" }], "actions": [{ "title": { "en": "Search", "zh": "搜索" }, "icon": "search", "url": "{mioclip option engine}{mioclip text}", "clean query": true }] }"#,
        ),
        (
            "mioclip.cut",
            r#"{ "name": { "en": "Cut", "zh": "剪切" }, "description": { "en": "Cut selected text to clipboard", "zh": "剪切所选文本到剪贴板" }, "actions": [{ "title": { "en": "Cut", "zh": "剪切" }, "icon": "scissors", "command": "cut", "requirements": ["cut"] }] }"#,
        ),
        (
            "mioclip.copy",
            r#"{ "name": { "en": "Copy", "zh": "复制" }, "description": { "en": "Copy selected text to clipboard", "zh": "复制所选文本到剪贴板" }, "actions": [{ "title": { "en": "Copy", "zh": "复制" }, "icon": "copy", "command": "copy" }] }"#,
        ),
        (
            "mioclip.paste",
            r#"{ "name": { "en": "Paste", "zh": "粘贴" }, "description": { "en": "Paste text from clipboard", "zh": "粘贴剪贴板文本" }, "actions": [{ "title": { "en": "Paste", "zh": "粘贴" }, "icon": "paste", "command": "paste", "requirements": ["paste"] }] }"#,
        ),
        (
            "mioclip.upper",
            r#"{ "name": { "en": "Uppercase", "zh": "大写" }, "description": { "en": "Convert text to uppercase", "zh": "将选中文本转换为大写" }, "actions": [{ "title": { "en": "Uppercase", "zh": "大写" }, "icon": "upper", "command": "upper", "after": "paste-result" }] }"#,
        ),
        (
            "mioclip.lower",
            r#"{ "name": { "en": "Lowercase", "zh": "小写" }, "description": { "en": "Convert text to lowercase", "zh": "将选中文本转换为小写" }, "actions": [{ "title": { "en": "Lowercase", "zh": "小写" }, "icon": "lower", "command": "lower", "after": "paste-result" }] }"#,
        ),
    ];

    CONFIGS
        .iter()
        .filter_map(|(identifier, config)| {
            let value: serde_json::Value = match serde_json::from_str(config) {
                Ok(value) => value,
                Err(e) => {
                    tracing::error!("built-in {identifier} does not parse: {e}");
                    return None;
                }
            };
            match Extension::from_value(&value) {
                Ok(built) => Some(ExtensionEntry {
                    path: PathBuf::new(),
                    identifier: Some((*identifier).into()),
                    state: mioclip_ext::registry::ExtensionState::Enabled,
                    warnings: built.warnings,
                    error: None,
                    name: built.extension.name.clone(),
                    action_count: built.extension.actions.len(),
                    extension: Some(built.extension),
                }),
                Err(e) => {
                    tracing::error!("built-in {identifier} does not build: {e}");
                    None
                }
            }
        })
        .collect()
}

pub fn allowed(settings: &Settings, selection: &Selection, is_hotkey: bool) -> bool {
    let compiled = mioclip_core::manifest::CompiledRules::from_local(
        &settings.app_rules,
        &settings.excluded_urls,
    );
    allowed_with_rules(&compiled, selection, is_hotkey)
}

/// Checks selection eligibility against the unified compiled ruleset (manual overrides + subscriptions).
pub fn allowed_with_rules(
    rules: &mioclip_core::manifest::CompiledRules,
    selection: &Selection,
    is_hotkey: bool,
) -> bool {
    if !is_hotkey {
        if rules.is_process_disabled(&selection.process) {
            tracing::info!(
                process = %selection.process,
                "selection suppressed by disabled app rule"
            );
            return false;
        }

        let website_patterns = rules.website_patterns();
        if !website_patterns.is_empty() {
            let hwnd = mioclip_core::win::to_hwnd(selection.hwnd);
            let snap = mioclip_core::win::window_snapshot(hwnd, Some(&selection.process));
            let adapter_info = rules.browser_adapter_for(&snap);
            let is_adapter_browser = adapter_info.is_some();
            let is_browser = is_adapter_browser
                || mioclip_core::win::is_browser_window(hwnd, &selection.process);

            if is_browser {
                let (address_bar_ids, title_suffixes) = adapter_info.unwrap_or_default();
                let window_title = snap
                    .title
                    .unwrap_or_else(|| mioclip_core::win::window_title(hwnd));

                if mioclip_core::rules::is_browser_page_excluded_with(
                    None,
                    &window_title,
                    website_patterns,
                    &title_suffixes,
                ) {
                    tracing::info!(
                        title = %window_title,
                        "selection suppressed by excluded browser website rule (matched window title)"
                    );
                    return false;
                }

                let url = mioclip_core::win::active_browser_url_with(
                    hwnd,
                    &selection.process,
                    &address_bar_ids,
                    is_adapter_browser,
                );
                if mioclip_core::rules::is_browser_page_excluded_with(
                    url.as_deref(),
                    &window_title,
                    website_patterns,
                    &title_suffixes,
                ) {
                    tracing::info!(
                        url = ?url,
                        title = %window_title,
                        "selection suppressed by excluded browser website rule"
                    );
                    return false;
                }
            }
        }
    }

    true
}

fn populate_module_buttons(
    selection: &Selection,
    offer: &Offer,
    source: &mioclip_ext::ScriptSource,
    global_options: &HashMap<String, String>,
) -> Vec<LiveButton> {
    let base_opts = if !offer.options.is_empty() {
        &*offer.options
    } else {
        global_options
    };
    // Security boundary matching PopClip: secret options are never exposed during populate.
    let non_secret_opts: HashMap<String, String> = base_opts
        .iter()
        .filter(|(k, _)| !offer.secret_options.contains(*k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let md = selection
        .html
        .as_deref()
        .map(mioclip_core::html_to_markdown);
    let app_name = selection
        .process
        .strip_suffix(".exe")
        .unwrap_or(&selection.process);
    let inv = mioclip_exec::Invocation {
        full_text: &selection.text,
        matched: &selection.text,
        html: selection.html.as_deref(),
        markdown: md.as_deref(),
        options: &non_secret_opts,
        boolean_options: Some(&offer.boolean_options),
        number_options: Some(&offer.number_options),
        item: offer.item.as_deref(),
        modifiers: mioclip_ext::keycombo::Modifiers::default(),
        can_paste: selection.can_paste(),
        can_cut: selection.can_cut(),
        app_name,
        process: &selection.process,
        copy_shortcut: Default::default(),
        paste_shortcut: Default::default(),
        paste_settle_ms: None,
    };
    let populated = match mioclip_exec::module_rt::populate_module(
        source,
        offer.action.base.as_deref(),
        &inv,
        50,
    ) {
        Ok(list) => list,
        Err(e) => {
            tracing::warn!(ext = %offer.extension_id, error = %e, "module populate failed");
            return Vec::new();
        }
    };
    let offer_arc = Arc::new(offer.clone());
    populated
        .into_iter()
        .map(|dyn_act| {
            let after = dyn_act
                .after
                .as_deref()
                .and_then(mioclip_ext::Step::parse)
                .or(offer.action.after);
            LiveButton {
                target: crate::types::LiveAction::ModuleAction(Box::new(
                    crate::types::ModuleLiveTarget {
                        extension_id: offer.extension_id.clone(),
                        source: source.clone(),
                        base: offer.action.base.clone(),
                        action_path: dyn_act.path,
                        offer: Arc::clone(&offer_arc),
                        title: dyn_act.title,
                        icon: dyn_act.icon.or_else(|| offer.custom_icon.clone()),
                        stay_visible: dyn_act.stay_visible || offer.action.stay_visible,
                        after,
                        has_primary: dyn_act.has_primary,
                        dynamic_submenu: dyn_act.submenu,
                    },
                )),
                text: selection.text.clone(),
                full_text: selection.text.clone(),
                html: selection.html.clone(),
                process: selection.process.clone(),
                deferred: None,
                can_paste: selection.can_paste(),
                can_cut: selection.can_cut(),
            }
        })
        .collect()
}

pub fn match_actions(
    selection: &Selection,
    actions: &[Offer],
    options: &HashMap<String, String>,
) -> Vec<Option<LiveButton>> {
    let mut raw_entries: Vec<Option<LiveButton>> = Vec::new();

    if selection.deferred {
        // When text capture is deferred (non-UIA apps like WeChat/Notepad++),
        // only offer general text actions (Copy, Search, Translate, etc.).
        // Do not show specialized actions like "Open Link", "Email", "Path",
        // or regex-matched tools on arbitrary non-URL text.
        for (index, offer) in actions.iter().enumerate() {
            if offer.is_separator {
                raw_entries.push(None);
            } else if offer.extension_id.starts_with(FOLDER_ID_PREFIX)
                && offer.folder_children.is_some()
            {
                let children = match_offer_children(selection, offer, options);
                if children.iter().any(Option::is_some) {
                    raw_entries.push(Some(LiveButton {
                        target: crate::types::LiveAction::Top(index),
                        text: String::new(),
                        full_text: String::new(),
                        html: None,
                        process: selection.process.clone(),
                        deferred: Some(selection.process.clone()),
                        can_paste: selection.can_paste(),
                        can_cut: selection.can_cut(),
                    }));
                }
            } else {
                let effective_options = if !offer.options.is_empty() {
                    &offer.options
                } else {
                    options
                };
                let offer_ctx = Context {
                    can_cut: selection.can_cut(),
                    can_paste: selection.can_paste(),
                    has_formatting: false,
                    html: None,
                    options: effective_options,
                };
                if is_extension_submenu(offer) {
                    if !offer
                        .action
                        .matcher
                        .matches_deferred(&selection.process, &offer_ctx)
                    {
                        continue;
                    }
                    let children = match_offer_children(selection, offer, options);
                    if submenu_should_flatten(offer, options) {
                        raw_entries.extend(children);
                    } else if offer.action.auto_unwrap
                        && let Some(only) = single_matched_child(&children)
                    {
                        raw_entries.push(Some(only.clone()));
                    } else if children.iter().any(Option::is_some) {
                        raw_entries.push(Some(LiveButton {
                            target: crate::types::LiveAction::Top(index),
                            text: String::new(),
                            full_text: String::new(),
                            html: None,
                            process: selection.process.clone(),
                            deferred: Some(selection.process.clone()),
                            can_paste: selection.can_paste(),
                            can_cut: selection.can_cut(),
                        }));
                    }
                } else if offer
                    .action
                    .matcher
                    .matches_deferred(&selection.process, &offer_ctx)
                    && !matches!(
                        offer.action.kind,
                        mioclip_ext::runtime::CompiledKind::Module { .. }
                    )
                {
                    raw_entries.push(Some(LiveButton {
                        target: crate::types::LiveAction::Top(index),
                        text: String::new(),
                        full_text: String::new(),
                        html: None,
                        process: selection.process.clone(),
                        deferred: Some(selection.process.clone()),
                        can_paste: selection.can_paste(),
                        can_cut: selection.can_cut(),
                    }));
                }
            }
        }
    } else {
        for (index, offer) in actions.iter().enumerate() {
            if offer.is_separator {
                raw_entries.push(None);
            } else if offer.extension_id.starts_with(FOLDER_ID_PREFIX)
                && offer.folder_children.is_some()
            {
                let children = match_offer_children(selection, offer, options);
                if children.iter().any(Option::is_some) {
                    raw_entries.push(Some(LiveButton {
                        target: crate::types::LiveAction::Top(index),
                        text: selection.text.clone(),
                        full_text: selection.text.clone(),
                        html: selection.html.clone(),
                        process: selection.process.clone(),
                        deferred: None,
                        can_paste: selection.can_paste(),
                        can_cut: selection.can_cut(),
                    }));
                }
            } else {
                let effective_options = if !offer.options.is_empty() {
                    &offer.options
                } else {
                    options
                };
                let offer_ctx = Context {
                    can_cut: selection.can_cut(),
                    can_paste: selection.can_paste(),
                    has_formatting: selection.html.is_some(),
                    html: selection.html.as_deref(),
                    options: effective_options,
                };
                let Some(hit) =
                    offer
                        .action
                        .matcher
                        .evaluate(&selection.text, &selection.process, &offer_ctx)
                else {
                    continue;
                };
                if let mioclip_ext::runtime::CompiledKind::Module { source } = &offer.action.kind {
                    for btn in populate_module_buttons(selection, offer, source, options) {
                        raw_entries.push(Some(btn));
                    }
                    continue;
                }
                if is_extension_submenu(offer) {
                    let children = match_offer_children(selection, offer, options);
                    if submenu_should_flatten(offer, options) {
                        raw_entries.extend(children);
                        continue;
                    }
                    if offer.action.auto_unwrap
                        && let Some(only) = single_matched_child(&children)
                    {
                        raw_entries.push(Some(only.clone()));
                        continue;
                    }
                    if !children.iter().any(Option::is_some) {
                        continue;
                    }
                }
                raw_entries.push(Some(LiveButton {
                    target: crate::types::LiveAction::Top(index),
                    text: hit.matched,
                    full_text: selection.text.clone(),
                    html: selection.html.clone(),
                    process: selection.process.clone(),
                    deferred: None,
                    can_paste: selection.can_paste(),
                    can_cut: selection.can_cut(),
                }));
            }
        }
    }

    raw_entries
}

fn clean_separators(raw: Vec<Option<LiveButton>>) -> Vec<Option<LiveButton>> {
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        if entry.is_none() {
            if out.last().is_some_and(Option::is_some) {
                out.push(None);
            }
        } else {
            out.push(entry);
        }
    }
    while out.last().is_some_and(Option::is_none) {
        out.pop();
    }
    out
}

/// Evaluates child entries of either a user extension folder, a static YAML `submenu:`,
/// or a submenu attached alongside a primary action (right-click submenu).
/// Supports deferred selection mode so folders/submenus hover-open immediately in Chrome/VS Code.
pub fn match_offer_children(
    selection: &Selection,
    parent_offer: &Offer,
    global_options: &HashMap<String, String>,
) -> Vec<Option<LiveButton>> {
    if let Some(folder_offers) = &parent_offer.folder_children {
        let mut raw_out: Vec<Option<LiveButton>> = Vec::new();
        for child_offer in folder_offers {
            if child_offer.is_separator {
                raw_out.push(None);
                continue;
            }
            if selection.deferred {
                let effective_options = if !child_offer.options.is_empty() {
                    &child_offer.options
                } else {
                    global_options
                };
                let child_ctx = Context {
                    can_cut: selection.can_cut(),
                    can_paste: selection.can_paste(),
                    has_formatting: false,
                    html: None,
                    options: effective_options,
                };
                let is_user_folder = child_offer.extension_id.starts_with(FOLDER_ID_PREFIX)
                    && child_offer.folder_children.is_some();
                if is_user_folder {
                    let nested = match_offer_children(selection, child_offer, global_options);
                    if nested.iter().any(Option::is_some) {
                        raw_out.push(Some(LiveButton {
                            target: crate::types::LiveAction::Inline(Arc::new(child_offer.clone())),
                            text: String::new(),
                            full_text: String::new(),
                            html: None,
                            process: selection.process.clone(),
                            deferred: Some(selection.process.clone()),
                            can_paste: selection.can_paste(),
                            can_cut: selection.can_cut(),
                        }));
                    }
                } else if is_extension_submenu(child_offer) {
                    if !child_offer
                        .action
                        .matcher
                        .matches_deferred(&selection.process, &child_ctx)
                    {
                        continue;
                    }
                    let nested = match_offer_children(selection, child_offer, global_options);
                    if submenu_should_flatten(child_offer, global_options) {
                        raw_out.extend(nested);
                    } else if child_offer.action.auto_unwrap
                        && let Some(only) = single_matched_child(&nested)
                    {
                        raw_out.push(Some(only.clone()));
                    } else if nested.iter().any(Option::is_some) {
                        raw_out.push(Some(LiveButton {
                            target: crate::types::LiveAction::Inline(Arc::new(child_offer.clone())),
                            text: String::new(),
                            full_text: String::new(),
                            html: None,
                            process: selection.process.clone(),
                            deferred: Some(selection.process.clone()),
                            can_paste: selection.can_paste(),
                            can_cut: selection.can_cut(),
                        }));
                    }
                } else if child_offer
                    .action
                    .matcher
                    .matches_deferred(&selection.process, &child_ctx)
                    && !matches!(
                        child_offer.action.kind,
                        mioclip_ext::runtime::CompiledKind::Module { .. }
                    )
                {
                    raw_out.push(Some(LiveButton {
                        target: crate::types::LiveAction::Inline(Arc::new(child_offer.clone())),
                        text: String::new(),
                        full_text: String::new(),
                        html: None,
                        process: selection.process.clone(),
                        deferred: Some(selection.process.clone()),
                        can_paste: selection.can_paste(),
                        can_cut: selection.can_cut(),
                    }));
                }
            } else {
                let effective_options = if !child_offer.options.is_empty() {
                    &child_offer.options
                } else {
                    global_options
                };
                let offer_ctx = Context {
                    can_cut: selection.can_cut(),
                    can_paste: selection.can_paste(),
                    has_formatting: selection.html.is_some(),
                    html: selection.html.as_deref(),
                    options: effective_options,
                };
                let Some(hit) = child_offer.action.matcher.evaluate(
                    &selection.text,
                    &selection.process,
                    &offer_ctx,
                ) else {
                    continue;
                };
                if let mioclip_ext::runtime::CompiledKind::Module { source } =
                    &child_offer.action.kind
                {
                    for btn in
                        populate_module_buttons(selection, child_offer, source, global_options)
                    {
                        raw_out.push(Some(btn));
                    }
                    continue;
                }
                if is_extension_submenu(child_offer) {
                    let nested = match_offer_children(selection, child_offer, global_options);
                    if submenu_should_flatten(child_offer, global_options) {
                        raw_out.extend(nested);
                        continue;
                    }
                    if child_offer.action.auto_unwrap
                        && let Some(only) = single_matched_child(&nested)
                    {
                        raw_out.push(Some(only.clone()));
                        continue;
                    }
                    if !nested.iter().any(Option::is_some) {
                        continue;
                    }
                } else if child_offer.folder_children.is_some() {
                    let nested = match_offer_children(selection, child_offer, global_options);
                    if !nested.iter().any(Option::is_some) {
                        continue;
                    }
                }
                raw_out.push(Some(LiveButton {
                    target: crate::types::LiveAction::Inline(Arc::new(child_offer.clone())),
                    text: hit.matched,
                    full_text: selection.text.clone(),
                    html: selection.html.clone(),
                    process: selection.process.clone(),
                    deferred: None,
                    can_paste: selection.can_paste(),
                    can_cut: selection.can_cut(),
                }));
            }
        }
        return clean_separators(raw_out);
    }
    match_submenu_children(selection, parent_offer, global_options)
}

/// Evaluates the child entries of a static YAML `submenu:` action (or attached right-click submenu)
/// against `selection`. Preserves separators (dropping leading/trailing/consecutive ones).
pub fn match_submenu_children(
    selection: &Selection,
    parent_offer: &Offer,
    global_options: &HashMap<String, String>,
) -> Vec<Option<LiveButton>> {
    if parent_offer.folder_children.is_some() {
        return match_offer_children(selection, parent_offer, global_options);
    }
    let items: &[CompiledAction] = match &parent_offer.action.kind {
        mioclip_ext::runtime::CompiledKind::Submenu { items } => items.as_slice(),
        _ if !parent_offer.action.submenu.is_empty() => parent_offer.action.submenu.as_slice(),
        _ => return Vec::new(),
    };
    let effective_options = if !parent_offer.options.is_empty() {
        &parent_offer.options
    } else {
        global_options
    };
    let offer_ctx = Context {
        can_cut: selection.can_cut(),
        can_paste: selection.can_paste(),
        options: effective_options,
        ..Context::default()
    };

    let mut out: Vec<Option<LiveButton>> = Vec::new();
    let mut pending_sep = false;

    for child in items {
        if matches!(child.kind, mioclip_ext::runtime::CompiledKind::Separator) {
            if out.iter().any(Option::is_some) {
                pending_sep = true;
            }
            continue;
        }
        let (matched, deferred_proc) = if selection.deferred {
            let is_sub = matches!(
                child.kind,
                mioclip_ext::runtime::CompiledKind::Submenu { .. }
            );
            if (!is_sub && !child.matcher.is_unconditional_text())
                || !child.matcher.app_allows(&selection.process)
            {
                continue;
            }
            (String::new(), Some(selection.process.clone()))
        } else {
            let Some(hit) = child
                .matcher
                .evaluate(&selection.text, &selection.process, &offer_ctx)
            else {
                continue;
            };
            (hit.matched, None)
        };
        let child_offer = Arc::new(Offer {
            extension_id: parent_offer.extension_id.clone(),
            action: child.clone(),
            builtin: parent_offer.builtin,
            is_separator: false,
            custom_icon: None,
            options: Arc::clone(&parent_offer.options),
            boolean_options: Arc::clone(&parent_offer.boolean_options),
            number_options: Arc::clone(&parent_offer.number_options),
            secret_options: Arc::clone(&parent_offer.secret_options),
            item: parent_offer.item.clone(),
            folder_children: None,
        });
        if matches!(
            child.kind,
            mioclip_ext::runtime::CompiledKind::Submenu { .. }
        ) {
            let nested = match_submenu_children(selection, &child_offer, global_options);
            if !nested.iter().any(Option::is_some) {
                continue;
            }
        }
        if pending_sep {
            out.push(None);
            pending_sep = false;
        }
        out.push(Some(LiveButton {
            target: crate::types::LiveAction::Inline(child_offer),
            text: matched,
            full_text: if selection.deferred {
                String::new()
            } else {
                selection.text.clone()
            },
            html: if selection.deferred {
                None
            } else {
                selection.html.clone()
            },
            process: selection.process.clone(),
            deferred: deferred_proc,
            can_paste: selection.can_paste(),
            can_cut: selection.can_cut(),
        }));
    }

    out
}

pub fn option_value(
    def: &mioclip_ext::model::OptionDef,
    stored: Option<&HashMap<String, String>>,
) -> String {
    use mioclip_ext::model::OptionType;
    if let Some(val) = stored
        .and_then(|m| m.get(&def.identifier))
        .filter(|v| !v.trim().is_empty())
    {
        return match &def.kind {
            OptionType::Path { .. } => mioclip_core::detect::expand_env_vars(val),
            _ => val.clone(),
        };
    }

    match &def.kind {
        OptionType::Path { detect, .. } => mioclip_core::detect::detect_installed_executable(
            &detect.env,
            &detect.app_names,
            detect.executable.as_deref(),
            &detect.candidates,
        )
        .or_else(|| {
            def.default_value
                .as_deref()
                .or_else(|| detect.candidates.first().map(String::as_str))
                .map(mioclip_core::detect::expand_env_vars)
        })
        .unwrap_or_default(),
        OptionType::Multiple { values, .. } => def
            .default_value
            .clone()
            .or_else(|| values.first().cloned())
            .unwrap_or_default(),
        OptionType::Boolean => def.default_value.clone().unwrap_or_else(|| "0".to_string()),
        OptionType::List { .. } => def
            .default_value
            .clone()
            .unwrap_or_else(|| "[]".to_string()),
        OptionType::Range { min, integer, .. } => def.default_value.clone().unwrap_or_else(|| {
            if *integer {
                format!("{}", min.round() as i64)
            } else {
                let s = format!("{min:.6}");
                let trimmed = s.trim_end_matches('0').trim_end_matches('.');
                if trimmed == "-0" || trimmed.is_empty() {
                    "0".to_owned()
                } else {
                    trimmed.to_owned()
                }
            }
        }),
        _ => def.default_value.clone().unwrap_or_default(),
    }
}
/// The flat options map the matcher and the URL tier see: every option of
/// every enabled extension, stored value or declared default.
pub fn flatten_options(
    entries: &[ExtensionEntry],
    stored: &std::collections::HashMap<String, std::collections::HashMap<String, String>>,
) -> HashMap<String, String> {
    let mut flat = HashMap::new();
    for entry in entries {
        if !entry.is_enabled() {
            continue;
        }
        let per = stored.get(&entry_id(entry));
        let Some(extension) = &entry.extension else {
            continue;
        };
        for def in &extension.options {
            if def.is_supported_on_current_os()
                && !matches!(def.kind, mioclip_ext::model::OptionType::Heading)
            {
                flat.insert(def.identifier.clone(), option_value(def, per));
            }
        }
    }
    flat.shrink_to_fit();
    flat
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use mioclip_ext::registry::ExtensionState;

    #[test]
    fn compose_isolates_same_named_options_across_extensions() {
        let make_entry = |id: &str, exe_default: &str, action_default: &str| -> ExtensionEntry {
            let val = serde_json::json!({
                "name": id,
                "identifier": id,
                "options": [
                    { "identifier": "exe_path", "type": "string", "default value": exe_default },
                    { "identifier": "action", "type": "string", "default value": action_default }
                ],
                "actions": [{ "title": id, "url": "https://example.com/?q={mioclip text}" }]
            });
            let built = Extension::from_value(&val).unwrap();
            ExtensionEntry {
                path: PathBuf::from(format!("{id}.mioclipext")),
                identifier: Some(id.into()),
                state: ExtensionState::Enabled,
                warnings: Vec::new(),
                error: None,
                name: built.extension.name.clone(),
                action_count: built.extension.actions.len(),
                extension: Some(built.extension),
            }
        };

        let entries = vec![
            make_entry("ext.manggo", r"C:\Manggo\Manggo.exe", "selection-text"),
            make_entry(
                "ext.stranslate",
                r"C:\STranslate\STranslate.exe",
                "translate_force",
            ),
        ];
        let mut stored = HashMap::new();
        stored.insert(
            "ext.manggo".into(),
            HashMap::from([("exe_path".into(), r"D:\Portable\Manggo.exe".into())]),
        );

        let offers = compose(&entries, &HashMap::new(), &stored);
        assert_eq!(offers.len(), 2);
        assert_eq!(offers[0].options["exe_path"], r"D:\Portable\Manggo.exe");
        assert_eq!(offers[0].options["action"], "selection-text");
        assert_eq!(
            offers[1].options["exe_path"],
            r"C:\STranslate\STranslate.exe"
        );
        assert_eq!(offers[1].options["action"], "translate_force");
    }

    #[test]
    fn compose_expands_from_option_list_items_and_filters_empty_required() {
        let val = serde_json::json!({
            "name": "Snippets",
            "identifier": "ext.snippets",
            "icon": "fileText",
            "options": [{
                "identifier": "snippets",
                "type": "list",
                "fields": [
                    { "identifier": "icon", "type": "icon", "fallback field": "content" },
                    { "identifier": "content", "type": "string", "multiline": true, "required": true }
                ],
                "default value": [
                    { "icon": "clock", "content": "{{datetime}}" },
                    { "icon": "", "content": "  " },
                    { "icon": "", "content": "收到，谢谢！\n下一行" }
                ]
            }],
            "actions": [{
                "from option": "snippets",
                "requirements": ["paste"],
                "after": "paste-result",
                "javascript": "return mioclip.item.content;"
            }]
        });
        let built = Extension::from_value(&val).unwrap();
        let entry = ExtensionEntry {
            path: PathBuf::from("Snippets.mioclipext"),
            identifier: Some("ext.snippets".into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension),
        };
        let offers = compose(&[entry], &HashMap::new(), &HashMap::new());
        assert_eq!(offers.len(), 2);
        assert_eq!(offers[0].action.icon.as_deref(), Some("clock"));
        assert_eq!(offers[0].action.title, "{{datetime}}");
        assert_eq!(offers[1].action.icon.as_deref(), Some("text:收到，谢"));
        assert_eq!(offers[1].action.title, "收到，谢谢！");
        assert_eq!(
            offers[1].item.as_ref().unwrap()["content"],
            "收到，谢谢！\n下一行"
        );
    }

    #[test]
    fn compose_skips_disabled_list_items_and_normalizes_typed_fields() {
        let val = serde_json::json!({
            "name": "TypedList",
            "identifier": "ext.typed",
            "options": [{
                "identifier": "items",
                "type": "list",
                "fields": [
                    { "identifier": "port", "type": "integer" },
                    { "identifier": "active", "type": "boolean" }
                ],
                "default value": [
                    { "enabled": false, "port": "3000", "active": "1" },
                    { "enabled": true, "port": "8080", "active": "1" }
                ]
            }],
            "actions": [{
                "from option": "items",
                "javascript": "return mioclip.item.port;"
            }]
        });
        let built = Extension::from_value(&val).unwrap();
        let entry = ExtensionEntry {
            path: PathBuf::from("TypedList.mioclipext"),
            identifier: Some("ext.typed".into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension),
        };
        let offers = compose(&[entry], &HashMap::new(), &HashMap::new());
        assert_eq!(offers.len(), 1);
        let item = offers[0].item.as_ref().unwrap();
        assert_eq!(item["port"], 8080);
        assert_eq!(item["active"], true);
        assert_eq!(item["enabled"], true);
    }

    #[test]
    fn match_actions_hides_empty_submenu_and_returns_matching_children() {
        let val = serde_json::json!({
            "name": "Format",
            "submenu": [
                { "title": "Bold", "key combo": "ctrl b", "requirements": ["text", "paste"] },
                { "separator": true },
                { "title": "Copy", "command": "copy", "requirements": ["text"] }
            ]
        });
        let built = Extension::from_value(&val).unwrap();
        let entry = ExtensionEntry {
            path: PathBuf::from("Format.mioclipext"),
            identifier: Some("ext.format".into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension),
        };
        let offers = compose(&[entry], &HashMap::new(), &HashMap::new());
        assert_eq!(offers.len(), 1);

        let mut sel = Selection::default();
        sel.text = "hello".into();
        sel.is_editable = false;
        let top = match_actions(&sel, &offers, &HashMap::new());
        // Read-only selection: only "Copy" matches, so the pure extension submenu auto-unwraps.
        assert_eq!(top.iter().filter(|x| x.is_some()).count(), 1);
        let unwrapped = top[0].as_ref().unwrap();
        assert!(matches!(unwrapped.target, LiveAction::Inline(_)));
        assert_eq!(unwrapped.offer(&offers).unwrap().action.title, "Copy");

        // Editable selection: Bold + separator + Copy all appear, so submenu stays wrapped.
        sel.is_editable = true;
        let top_rw = match_actions(&sel, &offers, &HashMap::new());
        assert!(matches!(
            top_rw[0].as_ref().unwrap().target,
            LiveAction::Top(0)
        ));
        let children_rw = match_submenu_children(&sel, &offers[0], &HashMap::new());
        assert_eq!(children_rw.len(), 3);
        assert!(children_rw[1].is_none());
    }

    #[test]
    fn compose_with_folders_groups_items_and_supports_deferred_hover() {
        let mk_entry = |id: &str, name: &str| {
            let val = serde_json::json!({
                "name": name,
                "actions": [{ "title": name, "command": "copy", "requirements": ["text"] }]
            });
            let built = Extension::from_value(&val).unwrap();
            ExtensionEntry {
                path: PathBuf::from(format!("{name}.mioclipext")),
                identifier: Some(id.into()),
                state: ExtensionState::Enabled,
                warnings: Vec::new(),
                error: None,
                name: built.extension.name.clone(),
                action_count: built.extension.actions.len(),
                extension: Some(built.extension),
            }
        };
        let folder_entry = ExtensionEntry {
            path: PathBuf::new(),
            identifier: Some("mioclip.folder.tools".into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: "Tools".into(),
            action_count: 2,
            extension: None,
        };
        let entries = vec![
            folder_entry,
            mk_entry("ext.a", "Alpha"),
            mk_entry("ext.b", "Beta"),
            mk_entry("ext.c", "Gamma"),
        ];
        let folders = vec![settings::ExtensionFolder {
            id: "mioclip.folder.tools".into(),
            name: "Tools".into(),
            icon: Some("wrench".into()),
            items: vec!["ext.a".into(), "ext.b".into()],
        }];

        let offers = compose_with_folders(&entries, &folders, &HashMap::new(), &HashMap::new());
        // Only the folder and Gamma appear at top level; Alpha & Beta are grouped inside.
        assert_eq!(offers.len(), 2);
        assert_eq!(offers[0].extension_id, "mioclip.folder.tools");
        assert_eq!(offers[0].folder_children.as_ref().unwrap().len(), 2);
        assert_eq!(offers[1].extension_id, "ext.c");

        let mut sel = Selection::default();
        sel.text = "hello".into();
        let top = match_actions(&sel, &offers, &HashMap::new());
        assert_eq!(top.len(), 2);
        let children = match_offer_children(&sel, &offers[0], &HashMap::new());
        assert_eq!(children.len(), 2);
        assert_eq!(
            children[0]
                .as_ref()
                .unwrap()
                .offer(&offers)
                .unwrap()
                .action
                .title,
            "Alpha"
        );

        // Deferred selection still exposes the folder and its general-text children for hover-expand.
        sel.deferred = true;
        sel.text.clear();
        let top_def = match_actions(&sel, &offers, &HashMap::new());
        assert_eq!(top_def.len(), 2);
        let children_def = match_offer_children(&sel, &offers[0], &HashMap::new());
        assert_eq!(children_def.len(), 2);
        assert!(children_def[0].as_ref().unwrap().deferred.is_some());
    }

    #[test]
    fn dynamic_module_populates_strips_secrets_and_executes_with_full_options() {
        let root = std::env::temp_dir().join(format!(
            "mioclip-mod-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let pkg = root.join("QuickCalc.mioclipext");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(
            pkg.join("Config.yaml"),
            r#"name: Quick Calc
identifier: ext.quick.calc
module: module.js
entitlements: [dynamic]
options:
  - identifier: api_key
    label: API Key
    type: secret
  - identifier: prefix
    label: Prefix
    type: string
    default value: RES
"#,
        )
        .unwrap();
        std::fs::write(
            pkg.join("module.js"),
            r#"
exports.actions = (input, options) => {
  if (options.api_key !== undefined) {
    return [{ title: "LEAKED", code: () => popclip.showText("LEAKED") }];
  }
  const expr = input.text.trim();
  if (!/^\d+\s*\*\s*\d+$/.test(expr)) return [];
  const val = String(eval(expr));
  return [{
    title: `= ${val}`,
    icon: `text:= ${val}`,
    code: (_inp, opts) => popclip.showText(`${opts.prefix}:${val}:${opts.api_key}`, { style: "large" })
  }];
};
"#,
        )
        .unwrap();

        let scanned = mioclip_ext::registry::scan_directory(&root).unwrap();
        assert_eq!(scanned.len(), 1);
        assert_eq!(
            scanned[0].state,
            ExtensionState::Enabled,
            "{:?}",
            scanned[0].error
        );

        let mut ext_opts = HashMap::new();
        let mut inner = HashMap::new();
        inner.insert("api_key".to_owned(), "TOP_SECRET".to_owned());
        inner.insert("prefix".to_owned(), "RES".to_owned());
        ext_opts.insert("ext.quick.calc".to_owned(), inner);

        let offers = compose(&scanned, &HashMap::new(), &ext_opts);
        assert_eq!(offers.len(), 1);
        assert!(offers[0].secret_options.contains("api_key"));

        let mut sel = Selection::default();
        sel.text = "hello".into();
        assert!(match_actions(&sel, &offers, &HashMap::new()).is_empty());

        sel.text = "12 * 34".into();
        let matched = match_actions(&sel, &offers, &HashMap::new());
        assert_eq!(matched.len(), 1);
        let btn = matched[0].as_ref().unwrap();
        let crate::types::LiveAction::ModuleAction(ref target) = btn.target else {
            panic!("expected ModuleAction");
        };
        assert_eq!(target.title, "= 408");
        assert!(target.has_primary);

        let mut fb = None;
        crate::action_runner::run_module_action_with_callbacks(
            target,
            &btn.full_text,
            &btn.text,
            btn.html.as_deref(),
            true,
            true,
            "notepad.exe",
            mioclip_core::manifest::ProcessActionPolicy::default(),
            mioclip_ext::keycombo::Modifiers::default(),
            |f| fb = Some(f),
        );
        match fb.expect("expected feedback") {
            crate::action_runner::ActionFeedback::Result {
                text,
                pastable,
                large,
                preview,
                ..
            } => {
                assert_eq!(text, "RES:408:TOP_SECRET");
                assert!(!pastable);
                assert!(large);
                assert!(!preview);
            }
            other => panic!("unexpected feedback: {other:?}"),
        }
    }

    #[test]
    fn primary_action_with_attached_submenu_preserves_primary_and_children() {
        let val = serde_json::json!({
            "name": "Quick Search",
            "icon": "magnifyingglass",
            "url": "https://www.google.com/search?q=***",
            "submenu": [
                { "title": "Bing", "url": "https://www.bing.com/search?q=***" },
                { "title": "GitHub", "url": "https://github.com/search?q=***" }
            ]
        });
        let built = Extension::from_value(&val).unwrap();
        let entry = ExtensionEntry {
            path: PathBuf::from("QuickSearch.mioclipext"),
            identifier: Some("ext.quick.search".into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension),
        };
        let offers = compose(&[entry], &HashMap::new(), &HashMap::new());
        assert_eq!(offers.len(), 1);
        assert!(matches!(
            offers[0].action.kind,
            mioclip_ext::runtime::CompiledKind::Url { .. }
        ));
        assert_eq!(offers[0].action.submenu.len(), 2);

        let mut sel = Selection::default();
        sel.text = "rust".into();
        let top = match_actions(&sel, &offers, &HashMap::new());
        assert_eq!(top.len(), 1);
        let children = match_offer_children(&sel, &offers[0], &HashMap::new());
        assert_eq!(children.len(), 2);
        assert_eq!(
            children[0]
                .as_ref()
                .unwrap()
                .offer(&offers)
                .unwrap()
                .action
                .title,
            "Bing"
        );
        assert_eq!(
            children[1]
                .as_ref()
                .unwrap()
                .offer(&offers)
                .unwrap()
                .action
                .title,
            "GitHub"
        );
    }

    #[test]
    fn compose_with_nested_folders_supports_multi_level_and_blocks_cycles() {
        let mk_ext = |id: &str, name: &str| {
            let built = Extension::from_value(&serde_json::json!({
                "name": name,
                "actions": [{ "title": name, "command": "copy", "requirements": ["text"] }]
            }))
            .unwrap();
            ExtensionEntry {
                path: PathBuf::from(format!("{name}.mioclipext")),
                identifier: Some(id.into()),
                state: ExtensionState::Enabled,
                warnings: Vec::new(),
                error: None,
                name: built.extension.name.clone(),
                action_count: built.extension.actions.len(),
                extension: Some(built.extension),
            }
        };
        let mk_folder = |id: &str, name: &str| ExtensionEntry {
            path: PathBuf::new(),
            identifier: Some(id.into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: name.into(),
            action_count: 0,
            extension: None,
        };
        let sep_entry = ExtensionEntry {
            path: PathBuf::new(),
            identifier: Some("mioclip.separator.1".into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: "Separator".into(),
            action_count: 0,
            extension: None,
        };

        let entries = vec![
            mk_folder("mioclip.folder.root", "RootFolder"),
            mk_folder("mioclip.folder.sub", "SubFolder"),
            mk_ext("ext.a", "Alpha"),
            sep_entry,
            mk_ext("ext.b", "Beta"),
        ];
        let folders = vec![
            settings::ExtensionFolder {
                id: "mioclip.folder.root".into(),
                name: "RootFolder".into(),
                icon: Some("folder".into()),
                items: vec!["mioclip.folder.sub".into()],
            },
            settings::ExtensionFolder {
                id: "mioclip.folder.sub".into(),
                name: "SubFolder".into(),
                icon: Some("folder".into()),
                items: vec!["ext.a".into(), "mioclip.separator.1".into(), "ext.b".into()],
            },
        ];

        let offers = compose_with_folders(&entries, &folders, &HashMap::new(), &HashMap::new());
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].extension_id, "mioclip.folder.root");

        let mut sel = Selection::default();
        sel.text = "hello".into();
        let top = match_actions(&sel, &offers, &HashMap::new());
        assert_eq!(top.len(), 1);

        let level1 = match_offer_children(&sel, &offers[0], &HashMap::new());
        assert_eq!(level1.len(), 1);
        let sub_offer = offers[0].folder_children.as_ref().unwrap()[0].clone();
        assert_eq!(sub_offer.extension_id, "mioclip.folder.sub");

        let level2 = match_offer_children(&sel, &sub_offer, &HashMap::new());
        assert_eq!(level2.len(), 3);
        assert!(level2[1].is_none());

        // Deferred hover-expand also traverses nested folders cleanly.
        sel.deferred = true;
        sel.text.clear();
        assert_eq!(match_actions(&sel, &offers, &HashMap::new()).len(), 1);
        assert_eq!(
            match_offer_children(&sel, &offers[0], &HashMap::new()).len(),
            1
        );
        assert_eq!(
            match_offer_children(&sel, &sub_offer, &HashMap::new()).len(),
            3
        );

        // Cycle A -> B -> A terminates safely without panic or stack overflow.
        let cyclic_folders = vec![
            settings::ExtensionFolder {
                id: "mioclip.folder.a".into(),
                name: "A".into(),
                icon: None,
                items: vec!["mioclip.folder.b".into()],
            },
            settings::ExtensionFolder {
                id: "mioclip.folder.b".into(),
                name: "B".into(),
                icon: None,
                items: vec!["mioclip.folder.a".into(), "ext.a".into()],
            },
        ];
        let cyclic_entries = vec![
            mk_folder("mioclip.folder.a", "A"),
            mk_folder("mioclip.folder.b", "B"),
            mk_ext("ext.a", "Alpha"),
        ];
        let _ = compose_with_folders(
            &cyclic_entries,
            &cyclic_folders,
            &HashMap::new(),
            &HashMap::new(),
        );
    }

    #[test]
    fn apply_version_gate_marks_incompatible_entries_failed() {
        let mk = |id: &str, min_ver: &str| {
            let built = Extension::from_value(&serde_json::json!({
                "name": id,
                "identifier": id,
                "mioclip version": min_ver,
                "url": "https://example.com/***"
            }))
            .unwrap();
            ExtensionEntry {
                path: PathBuf::from(format!("{id}.mioclipext")),
                name: built.extension.name.clone(),
                identifier: Some(id.into()),
                state: mioclip_ext::registry::ExtensionState::Enabled,
                action_count: built.extension.actions.len(),
                warnings: Vec::new(),
                error: None,
                extension: Some(built.extension),
            }
        };
        let mut entries = vec![mk("ext.ok", "0.2.0"), mk("ext.future", "9.9.0")];
        apply_version_gate(&mut entries, "0.2.0");

        assert_eq!(
            entries[0].state,
            mioclip_ext::registry::ExtensionState::Enabled
        );
        assert!(entries[0].error.is_none());
        assert!(entries[0].extension.is_some());

        assert_eq!(
            entries[1].state,
            mioclip_ext::registry::ExtensionState::Failed
        );
        assert!(
            entries[1]
                .error
                .as_deref()
                .is_some_and(|e| e.contains("9.9.0"))
        );
        assert!(entries[1].extension.is_none());
        assert_eq!(entries[1].action_count, 0);
    }

    #[test]
    fn submenu_expands_from_option_and_auto_unwraps_single_item() {
        let mk_entry = || {
            let built = Extension::from_value(&serde_json::json!({
                "name": "Snippets",
                "identifier": "ext.snippets",
                "options": [{
                    "identifier": "snippets",
                    "type": "list",
                    "fields": [
                        { "identifier": "label", "type": "string", "required": true },
                        { "identifier": "content", "type": "string", "required": true }
                    ]
                }],
                "submenu": [{
                    "from option": "snippets",
                    "title field": "label",
                    "javascript": "return mioclip.item.content;",
                    "after": "paste-result"
                }]
            }))
            .unwrap();
            ExtensionEntry {
                path: PathBuf::from("Snippets.mioclipext"),
                identifier: Some("ext.snippets".into()),
                state: ExtensionState::Enabled,
                warnings: Vec::new(),
                error: None,
                name: built.extension.name.clone(),
                action_count: built.extension.actions.len(),
                extension: Some(built.extension),
            }
        };

        let mut sel = Selection::default();
        sel.text = "hi".into();
        sel.is_editable = true;

        // 0 enabled items -> submenu hidden completely.
        let mut stored_0 = HashMap::new();
        stored_0.insert(
            "ext.snippets".to_owned(),
            HashMap::from([("snippets".to_owned(), "[]".to_owned())]),
        );
        let offers_0 = compose(&[mk_entry()], &HashMap::new(), &stored_0);
        assert!(match_actions(&sel, &offers_0, &HashMap::new()).is_empty());

        // 1 enabled item -> auto-unwraps to Inline button preserving `item`.
        let mut stored_1 = HashMap::new();
        stored_1.insert(
            "ext.snippets".to_owned(),
            HashMap::from([(
                "snippets".to_owned(),
                r#"[{"label":"Greet","content":"Hello"}]"#.to_owned(),
            )]),
        );
        let offers_1 = compose(&[mk_entry()], &HashMap::new(), &stored_1);
        let matched_1 = match_actions(&sel, &offers_1, &HashMap::new());
        assert_eq!(matched_1.len(), 1);
        let btn_1 = matched_1[0].as_ref().unwrap();
        assert!(matches!(btn_1.target, LiveAction::Inline(_)));
        let offer_1 = btn_1.offer(&offers_1).unwrap();
        assert_eq!(offer_1.action.title, "Greet");
        assert_eq!(offer_1.item.as_ref().unwrap()["content"], "Hello");

        // 2 enabled items -> stays wrapped as submenu with both children.
        let mut stored_2 = HashMap::new();
        stored_2.insert(
            "ext.snippets".to_owned(),
            HashMap::from([(
                "snippets".to_owned(),
                r#"[{"label":"A","content":"1"},{"label":"B","content":"2"}]"#.to_owned(),
            )]),
        );
        let offers_2 = compose(&[mk_entry()], &HashMap::new(), &stored_2);
        let matched_2 = match_actions(&sel, &offers_2, &HashMap::new());
        assert_eq!(matched_2.len(), 1);
        assert!(matches!(
            matched_2[0].as_ref().unwrap().target,
            LiveAction::Top(0)
        ));
        let kids = match_offer_children(&sel, &offers_2[0], &HashMap::new());
        assert_eq!(kids.len(), 2);
        assert_eq!(
            kids[0]
                .as_ref()
                .unwrap()
                .offer(&offers_2)
                .unwrap()
                .action
                .title,
            "A"
        );
        assert_eq!(
            kids[1]
                .as_ref()
                .unwrap()
                .offer(&offers_2)
                .unwrap()
                .action
                .title,
            "B"
        );
    }

    #[test]
    fn static_submenu_auto_unwraps_in_deferred_and_option_gates_submenu_vs_flat() {
        let built = Extension::from_value(&serde_json::json!({
            "name": "Brackets",
            "identifier": "ext.brackets",
            "options": [
                { "identifier": "use_submenu", "type": "boolean", "default value": true },
                { "identifier": "round", "type": "boolean", "default value": true },
                { "identifier": "square", "type": "boolean", "default value": false }
            ],
            "actions": [
                {
                    "title": "Brackets",
                    "requirements": ["text", "paste", "option-use_submenu=1"],
                    "submenu": [
                        { "title": "(round)", "command": "copy", "requirements": ["text", "option-round=1"] },
                        { "title": "[square]", "command": "copy", "requirements": ["text", "option-square=1"] }
                    ]
                },
                { "title": "(round)", "command": "copy", "requirements": ["text", "paste", "option-round=1", "!option-use_submenu=1"] },
                { "title": "[square]", "command": "copy", "requirements": ["text", "paste", "option-square=1", "!option-use_submenu=1"] }
            ]
        }))
        .unwrap();
        let entry = ExtensionEntry {
            path: PathBuf::from("Brackets.mioclipext"),
            identifier: Some("ext.brackets".into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension),
        };

        // Deferred editable selection with only `round` enabled -> unwraps to `(round)` directly.
        let mut sel = Selection::default();
        sel.deferred = true;
        sel.is_editable = true;
        let offers = compose(
            std::slice::from_ref(&entry),
            &HashMap::new(),
            &HashMap::new(),
        );
        let matched = match_actions(&sel, &offers, &HashMap::new());
        assert_eq!(matched.len(), 1);
        assert_eq!(
            matched[0]
                .as_ref()
                .unwrap()
                .offer(&offers)
                .unwrap()
                .action
                .title,
            "(round)"
        );

        // Read-only deferred selection -> hidden because of `paste`.
        sel.is_editable = false;
        assert!(match_actions(&sel, &offers, &HashMap::new()).is_empty());

        // Turn off `use_submenu` and enable both brackets -> flat 2 buttons.
        sel.is_editable = true;
        let mut stored_flat = HashMap::new();
        stored_flat.insert(
            "ext.brackets".to_owned(),
            HashMap::from([
                ("use_submenu".to_owned(), "0".to_owned()),
                ("round".to_owned(), "1".to_owned()),
                ("square".to_owned(), "1".to_owned()),
            ]),
        );
        let offers_flat = compose(&[entry], &HashMap::new(), &stored_flat);
        let matched_flat = match_actions(&sel, &offers_flat, &HashMap::new());
        assert_eq!(matched_flat.len(), 2);
        assert!(matches!(
            matched_flat[0].as_ref().unwrap().target,
            LiveAction::Top(1)
        ));
        assert!(matches!(
            matched_flat[1].as_ref().unwrap().target,
            LiveAction::Top(2)
        ));
    }

    #[test]
    fn user_folder_with_single_child_does_not_auto_unwrap() {
        let built = Extension::from_value(&serde_json::json!({
            "name": "Alpha",
            "identifier": "ext.alpha",
            "actions": [{ "title": "Alpha", "command": "copy", "requirements": ["text"] }]
        }))
        .unwrap();
        let entries = vec![
            ExtensionEntry {
                path: PathBuf::new(),
                identifier: Some("mioclip.folder.one".into()),
                state: ExtensionState::Enabled,
                warnings: Vec::new(),
                error: None,
                name: "One".into(),
                action_count: 1,
                extension: None,
            },
            ExtensionEntry {
                path: PathBuf::from("Alpha.mioclipext"),
                identifier: Some("ext.alpha".into()),
                state: ExtensionState::Enabled,
                warnings: Vec::new(),
                error: None,
                name: built.extension.name.clone(),
                action_count: 1,
                extension: Some(built.extension),
            },
        ];
        let folders = vec![settings::ExtensionFolder {
            id: "mioclip.folder.one".into(),
            name: "One".into(),
            icon: None,
            items: vec!["ext.alpha".into()],
        }];
        let offers = compose_with_folders(&entries, &folders, &HashMap::new(), &HashMap::new());
        let mut sel = Selection::default();
        sel.text = "hello".into();
        let matched = match_actions(&sel, &offers, &HashMap::new());
        assert_eq!(matched.len(), 1);
        assert!(matches!(
            matched[0].as_ref().unwrap().target,
            LiveAction::Top(0)
        ));
        assert_eq!(
            matched[0]
                .as_ref()
                .unwrap()
                .offer(&offers)
                .unwrap()
                .action
                .title,
            "One"
        );
    }

    #[test]
    fn submenu_option_switches_between_collapsed_auto_unwrap_and_flat_without_duplication() {
        let mk_entry = || {
            let built = Extension::from_value(&serde_json::json!({
                "name": "Snippets",
                "identifier": "ext.snippets",
                "options": [
                    { "identifier": "use_submenu", "type": "boolean", "default value": true },
                    {
                        "identifier": "snippets",
                        "type": "list",
                        "fields": [
                            { "identifier": "label", "type": "string", "required": true },
                            { "identifier": "content", "type": "string", "required": true }
                        ]
                    }
                ],
                "submenu option": "use_submenu",
                "submenu": [{
                    "from option": "snippets",
                    "title field": "label",
                    "javascript": "return mioclip.item.content;",
                    "after": "paste-result"
                }]
            }))
            .unwrap();
            ExtensionEntry {
                path: PathBuf::from("Snippets.mioclipext"),
                identifier: Some("ext.snippets".into()),
                state: ExtensionState::Enabled,
                warnings: Vec::new(),
                error: None,
                name: built.extension.name.clone(),
                action_count: built.extension.actions.len(),
                extension: Some(built.extension),
            }
        };

        let two_items = r#"[{"label":"A","content":"1"},{"label":"B","content":"2"}]"#;
        let one_item = r#"[{"label":"Only","content":"1"}]"#;
        let mut sel = Selection::default();
        sel.text = "hi".into();
        sel.is_editable = true;

        // Collapsed + 2 items -> submenu.
        let mut stored_sub = HashMap::new();
        stored_sub.insert(
            "ext.snippets".to_owned(),
            HashMap::from([
                ("use_submenu".to_owned(), "1".to_owned()),
                ("snippets".to_owned(), two_items.to_owned()),
            ]),
        );
        let offers_sub = compose(&[mk_entry()], &HashMap::new(), &stored_sub);
        let matched_sub = match_actions(&sel, &offers_sub, &HashMap::new());
        assert_eq!(matched_sub.len(), 1);
        assert!(matches!(
            matched_sub[0].as_ref().unwrap().target,
            LiveAction::Top(0)
        ));

        // Collapsed + 1 item -> auto-unwrap to direct Inline button.
        let mut stored_one = HashMap::new();
        stored_one.insert(
            "ext.snippets".to_owned(),
            HashMap::from([
                ("use_submenu".to_owned(), "1".to_owned()),
                ("snippets".to_owned(), one_item.to_owned()),
            ]),
        );
        let offers_one = compose(&[mk_entry()], &HashMap::new(), &stored_one);
        let matched_one = match_actions(&sel, &offers_one, &HashMap::new());
        assert_eq!(matched_one.len(), 1);
        assert!(matches!(
            matched_one[0].as_ref().unwrap().target,
            LiveAction::Inline(_)
        ));

        // Expanded (`use_submenu = 0`) + 2 items -> flat 2 buttons in BOTH normal & deferred modes.
        let mut stored_flat = HashMap::new();
        stored_flat.insert(
            "ext.snippets".to_owned(),
            HashMap::from([
                ("use_submenu".to_owned(), "0".to_owned()),
                ("snippets".to_owned(), two_items.to_owned()),
            ]),
        );
        let offers_flat = compose(&[mk_entry()], &HashMap::new(), &stored_flat);
        for deferred in [false, true] {
            let mut s = sel.clone();
            s.deferred = deferred;
            let m = match_actions(&s, &offers_flat, &HashMap::new());
            assert_eq!(m.len(), 2, "deferred={deferred}");
            assert_eq!(
                m[0].as_ref()
                    .unwrap()
                    .offer(&offers_flat)
                    .unwrap()
                    .action
                    .title,
                "A"
            );
            assert_eq!(
                m[1].as_ref()
                    .unwrap()
                    .offer(&offers_flat)
                    .unwrap()
                    .action
                    .title,
                "B"
            );
        }
    }

    #[test]
    fn submenu_auto_unwrap_false_keeps_single_item_inside_submenu() {
        let built = Extension::from_value(&serde_json::json!({
            "name": "LockedMenu",
            "identifier": "ext.locked",
            "auto unwrap": false,
            "submenu": [
                { "title": "Solo", "command": "copy", "requirements": ["text"] }
            ]
        }))
        .unwrap();
        let entry = ExtensionEntry {
            path: PathBuf::from("LockedMenu.mioclipext"),
            identifier: Some("ext.locked".into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension),
        };
        let offers = compose(&[entry], &HashMap::new(), &HashMap::new());
        let mut sel = Selection::default();
        sel.text = "hi".into();
        let matched = match_actions(&sel, &offers, &HashMap::new());
        assert_eq!(matched.len(), 1);
        assert!(matches!(
            matched[0].as_ref().unwrap().target,
            LiveAction::Top(0)
        ));
    }

    #[test]
    fn builtin_cut_matches_only_editable_non_hold_selections() {
        let entries = builtin_entries();
        assert!(entries.iter().any(|e| entry_id(e) == "mioclip.cut"));
        let offers = compose(&entries, &HashMap::new(), &HashMap::new());
        let has_cut = |buttons: &[Option<LiveButton>]| {
            buttons.iter().flatten().any(|b| match b.target {
                LiveAction::Top(idx) => offers[idx].extension_id == "mioclip.cut",
                _ => false,
            })
        };

        let mut editable = Selection::default();
        editable.text = "hello".into();
        editable.is_editable = true;
        let matched_editable = match_actions(&editable, &offers, &HashMap::new());
        assert!(has_cut(&matched_editable));

        let mut readonly = Selection::default();
        readonly.text = "hello".into();
        readonly.is_editable = false;
        let matched_readonly = match_actions(&readonly, &offers, &HashMap::new());
        assert!(!has_cut(&matched_readonly));

        let mut hold = Selection::default();
        hold.text = "hello".into();
        hold.is_editable = true;
        hold.trigger_kind = Some(mioclip_core::hook::gesture::TriggerKind::Hold);
        let matched_hold = match_actions(&hold, &offers, &HashMap::new());
        assert!(!has_cut(&matched_hold));
    }

    #[test]
    fn submenu_without_parent_requirements_matches_blank_editable_paste_children() {
        let mk_entry = || {
            let built = Extension::from_value(&serde_json::json!({
                "name": "Snippets",
                "identifier": "ext.snippets.paste",
                "options": [
                    {
                        "identifier": "collapse_menu",
                        "label": "Collapse",
                        "type": "boolean",
                        "default value": true
                    },
                    {
                        "identifier": "snippets",
                        "label": "Snippets",
                        "type": "list",
                        "fields": [
                            { "identifier": "icon", "label": "Icon", "type": "icon" },
                            { "identifier": "content", "label": "Content", "type": "string" }
                        ]
                    }
                ],
                "submenu option": "collapse_menu",
                "submenu": [
                    {
                        "from option": "snippets",
                        "icon field": "icon",
                        "title field": "content",
                        "requirements": ["paste"],
                        "after": "paste-result",
                        "javascript": "return mioclip.item.content;"
                    }
                ]
            }))
            .unwrap();
            ExtensionEntry {
                path: PathBuf::from("Snippets.mioclipext"),
                identifier: Some("ext.snippets.paste".into()),
                state: ExtensionState::Enabled,
                warnings: Vec::new(),
                error: None,
                name: built.extension.name.clone(),
                action_count: built.extension.actions.len(),
                extension: Some(built.extension),
            }
        };

        let two_items = r#"[{"icon":"","content":"A"},{"icon":"","content":"B"}]"#;
        let one_item = r#"[{"icon":"","content":"A"}]"#;

        let mut blank_editable = Selection::default();
        blank_editable.text = String::new();
        blank_editable.is_editable = true;
        blank_editable.trigger_kind = Some(mioclip_core::hook::gesture::TriggerKind::Hold);

        let mut blank_readonly = Selection::default();
        blank_readonly.text = String::new();
        blank_readonly.is_editable = false;
        blank_readonly.trigger_kind = None;

        // 1. Collapsed submenu mode (2 snippets) -> 1 submenu button on blank editable input.
        let mut stored_sub = HashMap::new();
        stored_sub.insert(
            "ext.snippets.paste".to_owned(),
            HashMap::from([
                ("collapse_menu".to_owned(), "1".to_owned()),
                ("snippets".to_owned(), two_items.to_owned()),
            ]),
        );
        let offers_sub = compose(&[mk_entry()], &HashMap::new(), &stored_sub);
        let matched_sub = match_actions(&blank_editable, &offers_sub, &HashMap::new());
        assert_eq!(matched_sub.len(), 1);
        assert!(matches!(
            matched_sub[0].as_ref().unwrap().target,
            LiveAction::Top(0)
        ));

        // 2. Auto-unwrap mode (1 snippet) -> unwraps directly to the 1 snippet button.
        let mut stored_one = HashMap::new();
        stored_one.insert(
            "ext.snippets.paste".to_owned(),
            HashMap::from([
                ("collapse_menu".to_owned(), "1".to_owned()),
                ("snippets".to_owned(), one_item.to_owned()),
            ]),
        );
        let offers_one = compose(&[mk_entry()], &HashMap::new(), &stored_one);
        let matched_one = match_actions(&blank_editable, &offers_one, &HashMap::new());
        assert_eq!(matched_one.len(), 1);
        assert!(matches!(
            matched_one[0].as_ref().unwrap().target,
            LiveAction::Inline(_)
        ));

        // 3. Flattened mode (2 snippets) -> 2 flat snippet buttons.
        let mut stored_flat = HashMap::new();
        stored_flat.insert(
            "ext.snippets.paste".to_owned(),
            HashMap::from([
                ("collapse_menu".to_owned(), "0".to_owned()),
                ("snippets".to_owned(), two_items.to_owned()),
            ]),
        );
        let offers_flat = compose(&[mk_entry()], &HashMap::new(), &stored_flat);
        let matched_flat = match_actions(&blank_editable, &offers_flat, &HashMap::new());
        assert_eq!(matched_flat.len(), 2);

        // 4. Blank non-editable selection -> 0 buttons.
        let matched_ro = match_actions(&blank_readonly, &offers_sub, &HashMap::new());
        assert!(matched_ro.is_empty());
    }

    #[test]
    fn platform_gate_blocks_unsupported_extensions_and_prevents_force_enable() {
        let (other_os, other_label) = if cfg!(target_os = "windows") {
            ("macos", "macOS")
        } else {
            ("windows", "Windows")
        };

        let built = Extension::from_value(&serde_json::json!({
            "name": "Other OS Ext",
            "identifier": "ext.other.os",
            "platforms": [other_os],
            "url": "https://example.com/?q={mioclip text}"
        }))
        .unwrap();
        let mut entries = vec![ExtensionEntry {
            path: PathBuf::from("Other.mioclipext"),
            identifier: Some("ext.other.os".into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension),
        }];

        apply_platform_gate(&mut entries);
        assert_eq!(entries[0].state, ExtensionState::Failed);
        assert_eq!(entries[0].action_count, 0);
        assert!(entries[0].extension.is_none());
        assert_eq!(
            entries[0].error.as_deref(),
            Some(format!("仅支持 {other_label} 平台 / Supported on {other_label} only").as_str())
        );

        entries[0].enable();
        assert_eq!(entries[0].state, ExtensionState::Failed);
    }

    #[test]
    fn option_resolution_skips_other_platform_options() {
        let (current_os, other_os) = if cfg!(target_os = "windows") {
            ("windows", "macos")
        } else if cfg!(target_os = "linux") {
            ("linux", "macos")
        } else {
            ("macos", "windows")
        };

        let built = Extension::from_value(&serde_json::json!({
            "name": "Cross Opts",
            "identifier": "ext.cross.opts",
            "options": [
                { "identifier": "shared", "type": "string", "default value": "all" },
                { "identifier": "cur_only", "type": "string", "platforms": [current_os], "default value": "cur" },
                { "identifier": "other_only", "type": "string", "platforms": [other_os], "default value": "other" }
            ],
            "actions": [{ "title": "Go", "url": "https://example.com/?q={mioclip text}" }]
        }))
        .unwrap();
        let entry = ExtensionEntry {
            path: PathBuf::from("Cross.mioclipext"),
            identifier: Some("ext.cross.opts".into()),
            state: ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension.clone()),
        };

        let resolved = resolve_extension_options(&built.extension, None);
        assert_eq!(resolved.get("shared").map(String::as_str), Some("all"));
        assert_eq!(resolved.get("cur_only").map(String::as_str), Some("cur"));
        assert!(!resolved.contains_key("other_only"));

        let flat = flatten_options(&[entry], &HashMap::new());
        assert_eq!(flat.get("shared").map(String::as_str), Some("all"));
        assert_eq!(flat.get("cur_only").map(String::as_str), Some("cur"));
        assert!(!flat.contains_key("other_only"));
    }

    #[test]
    fn apply_extension_app_filters_gates_normal_and_deferred_matches() {
        let entries = builtin_entries();
        let copy_entry = entries
            .iter()
            .find(|e| entry_id(e) == "mioclip.copy")
            .expect("copy builtin")
            .clone();
        let mut offers = compose(&[copy_entry], &HashMap::new(), &HashMap::new());
        assert_eq!(offers.len(), 1);

        let mut filters = HashMap::new();
        filters.insert(
            "mioclip.copy".to_owned(),
            settings::ExtensionAppFilter {
                mode: settings::ExtensionAppFilterMode::Only,
                apps: vec!["code.exe".to_owned()],
            },
        );
        apply_extension_app_filters(&mut offers, &filters);

        let sel_code = Selection {
            text: "hello".into(),
            process: "code.exe".into(),
            ..Default::default()
        };
        let sel_note = Selection {
            text: "hello".into(),
            process: "notepad.exe".into(),
            ..Default::default()
        };
        assert_eq!(match_actions(&sel_code, &offers, &HashMap::new()).len(), 1);
        assert!(match_actions(&sel_note, &offers, &HashMap::new()).is_empty());

        let def_code = Selection {
            deferred: true,
            process: "code.exe".into(),
            ..Default::default()
        };
        let def_note = Selection {
            deferred: true,
            process: "notepad.exe".into(),
            ..Default::default()
        };
        assert_eq!(match_actions(&def_code, &offers, &HashMap::new()).len(), 1);
        assert!(match_actions(&def_note, &offers, &HashMap::new()).is_empty());
    }

    #[test]
    fn extension_app_filter_persists_to_disk_and_prunes_cleanly() {
        let dir =
            std::env::temp_dir().join(format!("mioclip-ext-app-filter-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings_path = dir.join("settings.json");

        let mut s = Settings::default();
        s.extension_app_filters.insert(
            "mioclip.copy".to_owned(),
            settings::ExtensionAppFilter {
                mode: settings::ExtensionAppFilterMode::Only,
                apps: vec!["code.exe".to_owned()],
            },
        );
        std::fs::write(
            &settings_path,
            serde_json::to_string_pretty(&s.sync_value()).unwrap(),
        )
        .unwrap();

        let raw_on_disk: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&settings_path).unwrap()).unwrap();
        assert!(
            raw_on_disk.get("extension app filters").is_some(),
            "active filter must be persisted in settings.json"
        );

        let (reloaded, warnings) = Settings::from_value(&raw_on_disk);
        assert!(warnings.is_empty(), "warnings: {warnings:?}");
        let entries = builtin_entries();
        let copy_entry = entries
            .iter()
            .find(|e| entry_id(e) == "mioclip.copy")
            .unwrap()
            .clone();
        let mut offers = compose(
            std::slice::from_ref(&copy_entry),
            &HashMap::new(),
            &HashMap::new(),
        );
        apply_extension_app_filters(&mut offers, &reloaded.extension_app_filters);
        assert_eq!(
            match_actions(
                &Selection {
                    text: "abc".into(),
                    process: "code.exe".into(),
                    ..Default::default()
                },
                &offers,
                &HashMap::new()
            )
            .len(),
            1
        );
        assert!(
            match_actions(
                &Selection {
                    text: "abc".into(),
                    process: "notepad.exe".into(),
                    ..Default::default()
                },
                &offers,
                &HashMap::new()
            )
            .is_empty()
        );

        // Clearing filter removes the key entirely from settings.json and restores matching.
        let mut cleared = reloaded;
        cleared.extension_app_filters.clear();
        std::fs::write(
            &settings_path,
            serde_json::to_string_pretty(&cleared.sync_value()).unwrap(),
        )
        .unwrap();
        let raw_cleared: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&settings_path).unwrap()).unwrap();
        assert!(
            raw_cleared.get("extension app filters").is_none(),
            "empty filters must be pruned from settings.json"
        );
        let (reloaded_cleared, _) = Settings::from_value(&raw_cleared);
        let mut offers_cleared = compose(&[copy_entry], &HashMap::new(), &HashMap::new());
        apply_extension_app_filters(&mut offers_cleared, &reloaded_cleared.extension_app_filters);
        assert_eq!(
            match_actions(
                &Selection {
                    text: "abc".into(),
                    process: "notepad.exe".into(),
                    ..Default::default()
                },
                &offers_cleared,
                &HashMap::new()
            )
            .len(),
            1
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
