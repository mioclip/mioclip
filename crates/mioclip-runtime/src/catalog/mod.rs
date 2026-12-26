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

const POPULATE_MODULE_TIMEOUT_MS: u64 = 120;

#[derive(Default)]
struct PopulateCache {
    markdown: Option<Option<String>>,
    input_json: Option<String>,
}

fn populate_module_buttons(
    selection: &Selection,
    offer: &Offer,
    source: &mioclip_ext::ScriptSource,
    global_options: &HashMap<String, String>,
    cache: &mut PopulateCache,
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
    let md = cache
        .markdown
        .get_or_insert_with(|| {
            selection
                .html
                .as_deref()
                .map(mioclip_core::html_to_markdown)
        })
        .as_deref();
    let app_name = selection
        .process
        .strip_suffix(".exe")
        .unwrap_or(&selection.process);
    let inv = mioclip_exec::Invocation {
        full_text: &selection.text,
        matched: &selection.text,
        html: selection.html.as_deref(),
        markdown: md,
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
    let input_json = cache
        .input_json
        .get_or_insert_with(|| mioclip_exec::module_rt::build_populate_input_json(&inv));
    let populated = match mioclip_exec::module_rt::populate_module_with_input_json(
        source,
        offer.action.base.as_deref(),
        &inv,
        Some(input_json.as_str()),
        POPULATE_MODULE_TIMEOUT_MS,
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
    let mut populate_cache = PopulateCache::default();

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
                let children =
                    match_offer_children_with_cache(selection, offer, options, &mut populate_cache);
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
                    let children = match_offer_children_with_cache(
                        selection,
                        offer,
                        options,
                        &mut populate_cache,
                    );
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
                let children =
                    match_offer_children_with_cache(selection, offer, options, &mut populate_cache);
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
                    for btn in populate_module_buttons(
                        selection,
                        offer,
                        source,
                        options,
                        &mut populate_cache,
                    ) {
                        raw_entries.push(Some(btn));
                    }
                    continue;
                }
                if is_extension_submenu(offer) {
                    let children = match_offer_children_with_cache(
                        selection,
                        offer,
                        options,
                        &mut populate_cache,
                    );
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
    let mut populate_cache = PopulateCache::default();
    match_offer_children_with_cache(selection, parent_offer, global_options, &mut populate_cache)
}

fn match_offer_children_with_cache(
    selection: &Selection,
    parent_offer: &Offer,
    global_options: &HashMap<String, String>,
    populate_cache: &mut PopulateCache,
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
                    let nested = match_offer_children_with_cache(
                        selection,
                        child_offer,
                        global_options,
                        populate_cache,
                    );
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
                    let nested = match_offer_children_with_cache(
                        selection,
                        child_offer,
                        global_options,
                        populate_cache,
                    );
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
                    for btn in populate_module_buttons(
                        selection,
                        child_offer,
                        source,
                        global_options,
                        populate_cache,
                    ) {
                        raw_out.push(Some(btn));
                    }
                    continue;
                }
                if is_extension_submenu(child_offer) {
                    let nested = match_offer_children_with_cache(
                        selection,
                        child_offer,
                        global_options,
                        populate_cache,
                    );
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
                    let nested = match_offer_children_with_cache(
                        selection,
                        child_offer,
                        global_options,
                        populate_cache,
                    );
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
mod tests;
