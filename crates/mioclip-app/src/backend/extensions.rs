use mioclip_ext::{
    model::{ListFieldKind, OptionType},
    registry::ExtensionEntry,
};
use mioclip_runtime::{
    catalog,
    settings::{ExtensionFolder, Settings},
    types::{FOLDER_ID_PREFIX, SEPARATOR_ID_PREFIX, entry_id, is_builtin, is_folder, is_separator},
};
use serde_json::{Value, json};
use std::collections::HashMap;

pub const MAX_CUSTOM_ICON_BYTES: usize = crate::ui::icons::MAX_INLINE_SVG_BYTES;

#[cfg(test)]
mod tests;

pub fn describe_item(
    entry: &ExtensionEntry,
    settings: &Settings,
) -> crate::backend::types::ExtensionItem {
    use crate::backend::types::{
        ChoiceItem, ExtensionField, ExtensionItem, ListSubField, TokenChoice,
    };

    let id = entry_id(entry);
    let merged_stored = settings.merged_extension_options_for(&id);
    let stored = merged_stored.as_ref();
    let ext = entry.extension.as_ref();
    let fields: Vec<ExtensionField> = ext
        .into_iter()
        .flat_map(|e| &e.options)
        .filter(|def| def.is_supported_on_current_os())
        .map(|def| {
            let mut field = ExtensionField {
                id: def.identifier.clone(),
                label: def.label.as_ref().unwrap_or(&def.identifier).clone(),
                hint: def.description.clone(),
                kind: String::new(),
                value: None,
                choices: None,
                filters: None,
                configured: false,
                integer: false,
                min: None,
                max: None,
                step: None,
                unit: None,
                tokens: None,
                item_label: None,
                list_fields: None,
            };
            let kind = match &def.kind {
                OptionType::String { multiline, tokens } => {
                    if !tokens.is_empty() {
                        field.tokens = Some(
                            tokens
                                .iter()
                                .map(|t| TokenChoice {
                                    token: t.token.clone(),
                                    label: t.label.clone(),
                                    hint: t.hint.clone(),
                                    group: t.group.clone(),
                                })
                                .collect(),
                        );
                    }
                    if *multiline { "multiline" } else { "text" }
                }
                OptionType::Number {
                    integer,
                    min,
                    max,
                    step,
                    unit,
                } => {
                    field.integer = *integer;
                    field.min = *min;
                    field.max = *max;
                    field.step = *step;
                    field.unit = unit.clone();
                    "number"
                }
                OptionType::Range {
                    integer,
                    min,
                    max,
                    step,
                    unit,
                } => {
                    field.integer = *integer;
                    field.min = Some(*min);
                    field.max = Some(*max);
                    field.step = *step;
                    field.unit = unit.clone();
                    "range"
                }
                OptionType::Path { filters, .. } => {
                    field.filters = Some(filters.clone());
                    "path"
                }
                OptionType::Boolean => "toggle",
                OptionType::Multiple { values, labels } => {
                    field.choices = Some(
                        values
                            .iter()
                            .enumerate()
                            .map(|(i, v)| ChoiceItem {
                                value: v.clone(),
                                label: labels.get(i).unwrap_or(v).clone(),
                            })
                            .collect(),
                    );
                    "choice"
                }
                OptionType::List { fields, item_label } => {
                    field.item_label = item_label.clone();
                    field.list_fields = Some(
                        fields
                            .iter()
                            .map(|f| {
                                let mut sub = ListSubField {
                                    id: f.identifier.clone(),
                                    label: f.label.as_ref().unwrap_or(&f.identifier).clone(),
                                    placeholder: f.placeholder.clone(),
                                    kind: String::new(),
                                    choices: None,
                                    filters: None,
                                    default_value: f.default_value.clone(),
                                    required: f.required,
                                    fallback_field: None,
                                    integer: false,
                                    min: None,
                                    max: None,
                                    step: None,
                                    unit: None,
                                    tokens: None,
                                };
                                let fkind = match &f.kind {
                                    ListFieldKind::String { multiline, tokens } => {
                                        if !tokens.is_empty() {
                                            sub.tokens = Some(
                                                tokens
                                                    .iter()
                                                    .map(|t| TokenChoice {
                                                        token: t.token.clone(),
                                                        label: t.label.clone(),
                                                        hint: t.hint.clone(),
                                                        group: t.group.clone(),
                                                    })
                                                    .collect(),
                                            );
                                        }
                                        if *multiline { "multiline" } else { "text" }
                                    }
                                    ListFieldKind::Number {
                                        integer,
                                        min,
                                        max,
                                        step,
                                        unit,
                                    } => {
                                        sub.integer = *integer;
                                        sub.min = *min;
                                        sub.max = *max;
                                        sub.step = *step;
                                        sub.unit = unit.clone();
                                        "number"
                                    }
                                    ListFieldKind::Range {
                                        integer,
                                        min,
                                        max,
                                        step,
                                        unit,
                                    } => {
                                        sub.integer = *integer;
                                        sub.min = Some(*min);
                                        sub.max = Some(*max);
                                        sub.step = *step;
                                        sub.unit = unit.clone();
                                        "range"
                                    }
                                    ListFieldKind::Boolean => "toggle",
                                    ListFieldKind::Multiple { values, labels } => {
                                        sub.choices = Some(
                                            values
                                                .iter()
                                                .enumerate()
                                                .map(|(i, v)| ChoiceItem {
                                                    value: v.clone(),
                                                    label: labels.get(i).unwrap_or(v).clone(),
                                                })
                                                .collect(),
                                        );
                                        "choice"
                                    }
                                    ListFieldKind::Path { filters } => {
                                        sub.filters = Some(filters.clone());
                                        "path"
                                    }
                                    ListFieldKind::Icon { fallback_field } => {
                                        sub.fallback_field = fallback_field.clone();
                                        "icon"
                                    }
                                };
                                sub.kind = fkind.to_owned();
                                sub
                            })
                            .collect(),
                    );
                    "list"
                }
                OptionType::Secret => "secret",
                OptionType::Heading => "heading",
            };
            field.kind = kind.to_owned();
            if matches!(def.kind, OptionType::Secret) {
                field.configured = stored
                    .and_then(|m| m.get(&def.identifier))
                    .is_some_and(|v| !v.trim().is_empty());
            } else if !matches!(def.kind, OptionType::Heading) {
                field.value = Some(catalog::option_value(def, stored));
            }
            field
        })
        .collect();
    let folder = is_folder(entry)
        .then(|| settings.extension_folders.iter().find(|f| f.id == id))
        .flatten();
    let folder_items: Vec<String> = folder.map(|f| f.items.clone()).unwrap_or_default();
    let parent_folder = settings
        .extension_folders
        .iter()
        .find(|f| f.items.iter().any(|child| child == &id))
        .map(|f| f.id.clone());
    let (default_icon, custom_icon) = if let Some(folder) = folder {
        let custom = folder
            .icon
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "folder")
            .map(str::to_owned);
        (Some("folder".to_owned()), custom)
    } else {
        let default = ext
            .and_then(|e| e.icon.clone())
            .or_else(|| ext.and_then(|e| e.actions.first().and_then(|a| a.icon.clone())));
        let custom = settings.extension_icons.get(&id).cloned();
        (default, custom)
    };
    let icon = custom_icon.clone().or_else(|| default_icon.clone());
    let app_filter = settings
        .extension_app_filters
        .get(&id)
        .filter(|f| f.is_active())
        .map(|f| crate::backend::types::ExtensionAppFilterView {
            mode: match f.mode {
                mioclip_runtime::settings::ExtensionAppFilterMode::All => "all",
                mioclip_runtime::settings::ExtensionAppFilterMode::Only => "only",
                mioclip_runtime::settings::ExtensionAppFilterMode::Exclude => "exclude",
            }
            .to_owned(),
            apps: f.apps.clone(),
        });
    ExtensionItem {
        version: ext.and_then(|e| e.version.clone()),
        online: settings.extension_sources.contains_key(&id),
        id,
        name: entry.name.clone(),
        enabled: entry.is_enabled(),
        builtin: is_builtin(entry),
        error: entry.error.clone(),
        separator: is_separator(entry),
        folder: is_folder(entry),
        folder_items,
        parent_folder,
        icon,
        custom_icon,
        default_icon,
        description: ext.and_then(|e| e.description.clone()),
        fields,
        has_settings_ui: ext.is_some_and(|e| e.settings_ui),
        app_filter,
    }
}

#[cfg(test)]
pub fn describe(entry: &ExtensionEntry, settings: &Settings) -> Value {
    serde_json::to_value(describe_item(entry, settings)).unwrap_or_default()
}

pub fn move_to(
    entries: &[ExtensionEntry],
    prefs: &mut Settings,
    id: &str,
    target: usize,
) -> Result<(), String> {
    let mut ids: Vec<_> = entries.iter().map(entry_id).collect();
    let from = ids.iter().position(|v| v == id).ok_or("找不到扩展")?;
    if target >= ids.len() {
        return Err("无效的目标位置".into());
    }
    let item = ids.remove(from);
    ids.insert(target, item);
    // Keep the saved positions of packages that are temporarily unavailable.
    let mut remaining = ids.iter();
    for slot in &mut prefs.extension_order {
        if ids.contains(slot)
            && let Some(next) = remaining.next()
        {
            *slot = next.clone();
        }
    }
    prefs.extension_order.extend(remaining.cloned());
    Ok(())
}

pub fn edit(entries: &[ExtensionEntry], prefs: &mut Settings, payload: &str) -> Result<(), String> {
    let (id, changes): (String, HashMap<String, String>) =
        serde_json::from_str(payload).map_err(|_| "选项格式无效")?;
    let ext = entries
        .iter()
        .find(|e| entry_id(e) == id)
        .and_then(|e| e.extension.as_ref())
        .ok_or("找不到扩展")?;
    let mut clear_secret_keys = Vec::new();
    let mut synced_changes = HashMap::with_capacity(changes.len());
    let mut secret_changes = HashMap::new();
    let mut local_changes = HashMap::new();
    for (key, value) in changes {
        let def = ext
            .options
            .iter()
            .find(|o| o.identifier == key)
            .ok_or("未知选项")?;
        let valid = match &def.kind {
            OptionType::String { .. } | OptionType::Path { .. } | OptionType::Secret => true,
            OptionType::Number {
                integer, min, max, ..
            } => validate_number_value(&value, *integer, *min, *max).is_ok(),
            OptionType::Range {
                integer, min, max, ..
            } => validate_number_value(&value, *integer, Some(*min), Some(*max)).is_ok(),
            OptionType::Boolean => matches!(value.as_str(), "0" | "1"),
            OptionType::Multiple { values, .. } => values.contains(&value),
            OptionType::List { fields, .. } => validate_list_payload(&value, fields).is_ok(),
            OptionType::Heading => false,
        };
        if !valid {
            if let OptionType::List { fields, .. } = &def.kind
                && let Err(msg) = validate_list_payload(&value, fields)
            {
                return Err(msg);
            }
            if let OptionType::Number {
                integer, min, max, ..
            } = &def.kind
                && let Err(msg) = validate_number_value(&value, *integer, *min, *max)
            {
                return Err(msg);
            }
            if let OptionType::Range {
                integer, min, max, ..
            } = &def.kind
                && let Err(msg) = validate_number_value(&value, *integer, Some(*min), Some(*max))
            {
                return Err(msg);
            }
            return Err(format!("选项无效：{key}"));
        }
        if matches!(def.kind, OptionType::Path { .. }) {
            local_changes.insert(key, value);
        } else if matches!(def.kind, OptionType::Secret) {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                clear_secret_keys.push(key);
            } else {
                secret_changes.insert(key, trimmed.to_owned());
            }
        } else {
            synced_changes.insert(key, value);
        }
    }

    let prune_keys = |map: &mut HashMap<String, HashMap<String, String>>, keys: &[&String]| {
        if keys.is_empty() {
            return;
        }
        if let Some(entry) = map.get_mut(&id) {
            for k in keys {
                entry.remove(*k);
            }
            if entry.is_empty() {
                map.remove(&id);
            }
        }
    };

    let synced_keys: Vec<&String> = synced_changes.keys().collect();
    let secret_keys: Vec<&String> = secret_changes
        .keys()
        .chain(clear_secret_keys.iter())
        .collect();
    let local_keys: Vec<&String> = local_changes.keys().collect();

    prune_keys(&mut prefs.extension_options, &secret_keys);
    prune_keys(&mut prefs.extension_options, &local_keys);
    prune_keys(&mut prefs.secret_extension_options, &synced_keys);
    prune_keys(&mut prefs.secret_extension_options, &local_keys);
    prune_keys(&mut prefs.local_extension_options, &synced_keys);
    prune_keys(&mut prefs.local_extension_options, &secret_keys);

    if !synced_changes.is_empty() {
        prefs
            .extension_options
            .entry(id.clone())
            .or_default()
            .extend(synced_changes);
    }
    if !clear_secret_keys.is_empty() {
        let clear_refs: Vec<&String> = clear_secret_keys.iter().collect();
        prune_keys(&mut prefs.secret_extension_options, &clear_refs);
    }
    if !secret_changes.is_empty() {
        prefs
            .secret_extension_options
            .entry(id.clone())
            .or_default()
            .extend(secret_changes);
    }
    if !local_changes.is_empty() {
        prefs
            .local_extension_options
            .entry(id)
            .or_default()
            .extend(local_changes);
    }
    Ok(())
}

fn validate_icon_value(raw: &str) -> Result<(), String> {
    let icon = raw.trim();
    if icon.is_empty() {
        return Ok(());
    }
    let lower = icon.to_ascii_lowercase();
    if lower.starts_with("<svg") {
        if icon.len() > MAX_CUSTOM_ICON_BYTES {
            return Err("SVG 图标不能超过 4 KB".into());
        }
        if !lower.contains("</svg>") {
            return Err("SVG 图标格式无效".into());
        }
    } else if lower.starts_with("iconify:") {
        if crate::backend::iconify::parse_iconify_id(Some(icon)).is_none() {
            return Err("在线图标格式无效，应为 iconify:图标集:名称".into());
        }
    } else if icon.len() > 128 {
        return Err("图标名称过长".into());
    }
    Ok(())
}

fn validate_number_value(
    raw: &str,
    integer: bool,
    min: Option<f64>,
    max: Option<f64>,
) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let n = trimmed
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| "请输入有效数字".to_owned())?;
    if integer && n.fract() != 0.0 {
        return Err("请输入整数".to_owned());
    }
    if let Some(lo) = min
        && n < lo
    {
        return Err(format!("数值不能小于 {lo}"));
    }
    if let Some(hi) = max
        && n > hi
    {
        return Err(format!("数值不能大于 {hi}"));
    }
    Ok(())
}

fn validate_list_payload(
    raw: &str,
    fields: &[mioclip_ext::model::ListFieldDef],
) -> Result<(), String> {
    const MAX_LIST_ITEMS: usize = 50;
    let items: Vec<serde_json::Map<String, Value>> =
        serde_json::from_str(raw).map_err(|_| "列表选项格式无效".to_owned())?;
    if items.len() > MAX_LIST_ITEMS {
        return Err(format!("列表条目不能超过 {MAX_LIST_ITEMS} 条"));
    }
    for item in &items {
        if let Some(en) = item.get("enabled") {
            let ok = en.is_boolean()
                || en
                    .as_str()
                    .is_some_and(|s| matches!(s, "0" | "1" | "true" | "false"));
            if !ok {
                return Err("选项无效：enabled".to_owned());
            }
        }
        for f in fields {
            let Some(val) = item.get(&f.identifier) else {
                continue;
            };
            match &f.kind {
                ListFieldKind::Multiple { values, .. } => {
                    if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty())
                        && !values.iter().any(|v| v == s)
                    {
                        return Err(format!("选项无效：{}", f.identifier));
                    }
                }
                ListFieldKind::Boolean => {
                    let ok = val.is_boolean()
                        || val
                            .as_str()
                            .is_some_and(|s| matches!(s, "0" | "1" | "true" | "false"));
                    if !ok {
                        return Err(format!("选项无效：{}", f.identifier));
                    }
                }
                ListFieldKind::Number {
                    integer, min, max, ..
                } => {
                    let s = match val {
                        Value::Number(n) => n.to_string(),
                        Value::String(s) => s.clone(),
                        _ => return Err(format!("选项无效：{}", f.identifier)),
                    };
                    validate_number_value(&s, *integer, *min, *max)?;
                }
                ListFieldKind::Range {
                    integer, min, max, ..
                } => {
                    let s = match val {
                        Value::Number(n) => n.to_string(),
                        Value::String(s) => s.clone(),
                        _ => return Err(format!("选项无效：{}", f.identifier)),
                    };
                    validate_number_value(&s, *integer, Some(*min), Some(*max))?;
                }
                ListFieldKind::Icon { .. } => {
                    if let Some(s) = val.as_str() {
                        validate_icon_value(s)?;
                    }
                }
                ListFieldKind::String { .. } | ListFieldKind::Path { .. } => {}
            }
        }
    }
    Ok(())
}

pub fn set_icon(
    entries: &[ExtensionEntry],
    prefs: &mut Settings,
    payload: &str,
) -> Result<(), String> {
    let (id, raw_icon): (String, String) =
        serde_json::from_str(payload).map_err(|_| "图标设置格式无效")?;
    let entry = entries
        .iter()
        .find(|e| entry_id(e) == id)
        .ok_or("找不到扩展")?;
    if is_separator(entry) {
        return Err("分隔线不支持自定义图标".into());
    }
    let icon = raw_icon.trim();
    if is_folder(entry) {
        let folder = prefs
            .extension_folders
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or("找不到文件夹")?;
        prefs.extension_icons.remove(&id);
        if icon.is_empty() || icon == "folder" {
            folder.icon = None;
            return Ok(());
        }
        validate_icon_value(icon)?;
        folder.icon = Some(icon.to_string());
        return Ok(());
    }
    if icon.is_empty() {
        prefs.extension_icons.remove(&id);
        return Ok(());
    }
    validate_icon_value(icon)?;
    prefs.extension_icons.insert(id, icon.to_string());
    Ok(())
}

fn folder_depth(folders: &[ExtensionFolder], id: &str) -> usize {
    let mut depth = 0usize;
    let mut cur = id;
    let mut seen = std::collections::HashSet::new();
    while seen.insert(cur) {
        if let Some(parent) = folders.iter().find(|f| f.items.iter().any(|c| c == cur)) {
            depth += 1;
            cur = parent.id.as_str();
            if depth > catalog::MAX_FOLDER_DEPTH {
                break;
            }
        } else {
            break;
        }
    }
    depth
}

fn subtree_height(folders: &[ExtensionFolder], id: &str) -> usize {
    fn inner(
        folders: &[ExtensionFolder],
        id: &str,
        seen: &mut std::collections::HashSet<String>,
    ) -> usize {
        let Some(folder) = folders.iter().find(|f| f.id == id) else {
            return 0;
        };
        if !seen.insert(id.to_owned()) {
            return 0;
        }
        let mut max_child = 0usize;
        for cid in &folder.items {
            if cid.starts_with(FOLDER_ID_PREFIX) {
                max_child = max_child.max(1 + inner(folders, cid, seen));
            }
        }
        seen.remove(id);
        max_child
    }
    if !id.starts_with(FOLDER_ID_PREFIX) {
        return 0;
    }
    let mut seen = std::collections::HashSet::new();
    inner(folders, id, &mut seen)
}

fn would_create_cycle(folders: &[ExtensionFolder], target_folder_id: &str, child_id: &str) -> bool {
    if target_folder_id == child_id {
        return true;
    }
    if !child_id.starts_with(FOLDER_ID_PREFIX) {
        return false;
    }
    let mut stack = vec![child_id];
    let mut seen = std::collections::HashSet::new();
    while let Some(cur) = stack.pop() {
        if cur == target_folder_id {
            return true;
        }
        if !seen.insert(cur) {
            continue;
        }
        if let Some(folder) = folders.iter().find(|f| f.id == cur) {
            for c in &folder.items {
                if c.starts_with(FOLDER_ID_PREFIX) {
                    stack.push(c.as_str());
                }
            }
        }
    }
    false
}

fn find_root_ancestor(folders: &[ExtensionFolder], id: &str) -> String {
    let mut cur = id.to_owned();
    let mut seen = std::collections::HashSet::new();
    while seen.insert(cur.clone()) {
        if let Some(parent) = folders.iter().find(|f| f.items.iter().any(|c| c == &cur)) {
            cur = parent.id.clone();
        } else {
            break;
        }
    }
    cur
}

fn insert_id_after(
    entries: &[ExtensionEntry],
    prefs: &mut Settings,
    new_id: &str,
    after_id: Option<&str>,
    check_folder_depth: bool,
) {
    for entry in entries {
        let id = entry_id(entry);
        if !prefs.extension_order.contains(&id) {
            prefs.extension_order.push(id);
        }
    }
    if let Some(anchor) = after_id.filter(|s| !s.is_empty())
        && !prefs.disabled_extensions.iter().any(|d| d == anchor)
    {
        if let Some(parent_idx) = prefs
            .extension_folders
            .iter()
            .position(|f| f.items.iter().any(|c| c == anchor))
        {
            let parent_id = prefs.extension_folders[parent_idx].id.clone();
            let depth_ok = !check_folder_depth
                || folder_depth(&prefs.extension_folders, &parent_id) + 1
                    < catalog::MAX_FOLDER_DEPTH;
            if depth_ok {
                if let Some(pos) = prefs.extension_folders[parent_idx]
                    .items
                    .iter()
                    .position(|c| c == anchor)
                {
                    prefs.extension_folders[parent_idx]
                        .items
                        .insert(pos + 1, new_id.to_owned());
                    // Keep ID in extension_order so catalog::load_all restores separators too.
                    prefs.extension_order.push(new_id.to_owned());
                    return;
                }
            } else {
                let root_id = find_root_ancestor(&prefs.extension_folders, &parent_id);
                if let Some(pos) = prefs.extension_order.iter().position(|x| x == &root_id) {
                    prefs.extension_order.insert(pos + 1, new_id.to_owned());
                } else {
                    prefs.extension_order.insert(0, new_id.to_owned());
                }
                return;
            }
        } else if let Some(pos) = prefs.extension_order.iter().position(|x| x == anchor) {
            prefs.extension_order.insert(pos + 1, new_id.to_owned());
            return;
        }
    }
    prefs.extension_order.insert(0, new_id.to_owned());
}

pub fn create_folder_after(
    entries: &[ExtensionEntry],
    prefs: &mut Settings,
    default_name: &str,
    after_id: Option<&str>,
) -> Result<String, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let id = format!("{FOLDER_ID_PREFIX}{stamp}");
    let name = default_name.trim();
    prefs.extension_folders.push(ExtensionFolder {
        id: id.clone(),
        name: if name.is_empty() {
            "文件夹".into()
        } else {
            name.to_owned()
        },
        icon: None,
        items: Vec::new(),
    });
    insert_id_after(entries, prefs, &id, after_id, true);
    Ok(id)
}

pub fn create_separator_after(
    entries: &[ExtensionEntry],
    prefs: &mut Settings,
    after_id: Option<&str>,
) -> Result<String, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let id = format!("{SEPARATOR_ID_PREFIX}{stamp}");
    insert_id_after(entries, prefs, &id, after_id, false);
    Ok(id)
}

pub fn create_folder(
    entries: &[ExtensionEntry],
    prefs: &mut Settings,
    default_name: &str,
    parent_folder: Option<&str>,
) -> Result<String, String> {
    if let Some(pid) = parent_folder {
        if !prefs.extension_folders.iter().any(|f| f.id == pid) {
            return Err("找不到父文件夹".into());
        }
        if folder_depth(&prefs.extension_folders, pid) + 1 >= catalog::MAX_FOLDER_DEPTH {
            return Err(format!("文件夹嵌套最多 {} 层", catalog::MAX_FOLDER_DEPTH));
        }
    }
    for entry in entries {
        let id = entry_id(entry);
        if !prefs.extension_order.contains(&id) {
            prefs.extension_order.push(id);
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let id = format!("{FOLDER_ID_PREFIX}{stamp}");
    let name = default_name.trim();
    prefs.extension_folders.push(ExtensionFolder {
        id: id.clone(),
        name: if name.is_empty() {
            "文件夹".into()
        } else {
            name.to_owned()
        },
        icon: None,
        items: Vec::new(),
    });
    if let Some(pid) = parent_folder {
        if let Some(parent) = prefs.extension_folders.iter_mut().find(|f| f.id == pid) {
            parent.items.insert(0, id.clone());
        }
        prefs.extension_order.push(id.clone());
    } else {
        prefs.extension_order.insert(0, id.clone());
    }
    Ok(id)
}

pub fn rename_folder(prefs: &mut Settings, payload: &str) -> Result<(), String> {
    let (id, raw_name): (String, String) =
        serde_json::from_str(payload).map_err(|_| "文件夹名称格式无效")?;
    let name = raw_name.trim();
    if name.is_empty() {
        return Err("文件夹名称不能为空".into());
    }
    let folder = prefs
        .extension_folders
        .iter_mut()
        .find(|f| f.id == id)
        .ok_or("找不到文件夹")?;
    folder.name = name.to_owned();
    Ok(())
}

pub fn delete_folder(prefs: &mut Settings, folder_id: &str) -> Result<(), String> {
    let idx = prefs
        .extension_folders
        .iter()
        .position(|f| f.id == folder_id)
        .ok_or("找不到文件夹")?;
    let removed = prefs.extension_folders.remove(idx);
    prefs.disabled_extensions.retain(|id| id != folder_id);
    prefs.extension_icons.remove(folder_id);
    prefs.extension_order.retain(|id| id != folder_id);

    // If deleted folder lived inside another folder, promote its children into that parent in-place.
    let mut promoted_into_parent = false;
    for parent in &mut prefs.extension_folders {
        if let Some(pos) = parent.items.iter().position(|id| id == folder_id) {
            parent.items.remove(pos);
            let mut insert_at = pos;
            for child_id in &removed.items {
                if child_id != &parent.id && !parent.items.contains(child_id) {
                    parent.items.insert(insert_at, child_id.clone());
                    insert_at += 1;
                }
            }
            promoted_into_parent = true;
            break;
        }
    }
    if !promoted_into_parent {
        // Restore former children into the root order so nothing gets lost.
        let mut insert_at = 0usize;
        for child_id in removed.items {
            if !prefs.extension_order.contains(&child_id) {
                prefs.extension_order.insert(insert_at, child_id);
                insert_at += 1;
            }
        }
    }
    Ok(())
}

pub fn set_folder_items(
    entries: &[ExtensionEntry],
    prefs: &mut Settings,
    payload: &str,
) -> Result<(), String> {
    let (folder_id, raw_items): (String, Vec<String>) =
        serde_json::from_str(payload).map_err(|_| "文件夹成员格式无效")?;
    if !prefs.extension_folders.iter().any(|f| f.id == folder_id) {
        return Err("找不到文件夹".into());
    }
    let target_depth = folder_depth(&prefs.extension_folders, &folder_id);
    let mut seen = std::collections::HashSet::new();
    let valid_items: Vec<String> = raw_items
        .into_iter()
        .filter(|id| {
            if id.is_empty()
                || !entries.iter().any(|e| entry_id(e) == *id)
                || !seen.insert(id.clone())
            {
                return false;
            }
            if id.starts_with(FOLDER_ID_PREFIX) {
                if would_create_cycle(&prefs.extension_folders, &folder_id, id) {
                    return false;
                }
                let child_h = subtree_height(&prefs.extension_folders, id);
                if target_depth + 1 + child_h >= catalog::MAX_FOLDER_DEPTH {
                    return false;
                }
            }
            true
        })
        .collect();
    for folder in &mut prefs.extension_folders {
        if folder.id != folder_id {
            folder.items.retain(|id| !valid_items.contains(id));
        }
    }
    if let Some(target) = prefs
        .extension_folders
        .iter_mut()
        .find(|f| f.id == folder_id)
    {
        target.items = valid_items;
    }
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct TreeMovePayload {
    id: String,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    index: usize,
}

/// Moves any extension, folder, or separator anywhere in the folder tree,
/// guarding against cycles and exceeding [`catalog::MAX_FOLDER_DEPTH`].
pub fn tree_move(
    entries: &[ExtensionEntry],
    prefs: &mut Settings,
    payload: &str,
) -> Result<(), String> {
    let req: TreeMovePayload = serde_json::from_str(payload).map_err(|_| "移动参数无效")?;
    if !entries.iter().any(|e| entry_id(e) == req.id) {
        return Err("找不到目标项目".into());
    }
    let is_moving_folder = req.id.starts_with(FOLDER_ID_PREFIX);
    if let Some(ref pid) = req.parent_id {
        if !prefs.extension_folders.iter().any(|f| f.id == *pid) {
            return Err("找不到目标文件夹".into());
        }
        if is_moving_folder {
            if would_create_cycle(&prefs.extension_folders, pid, &req.id) {
                return Err("不能将文件夹移动到自身或其子文件夹内".into());
            }
            let target_depth = folder_depth(&prefs.extension_folders, pid);
            let sub_h = subtree_height(&prefs.extension_folders, &req.id);
            if target_depth + 1 + sub_h >= catalog::MAX_FOLDER_DEPTH {
                return Err(format!("文件夹嵌套最多 {} 层", catalog::MAX_FOLDER_DEPTH));
            }
        }
    }

    // Remove from any existing parent folder first.
    for folder in &mut prefs.extension_folders {
        folder.items.retain(|cid| cid != &req.id);
    }

    if let Some(pid) = req.parent_id {
        if let Some(target) = prefs.extension_folders.iter_mut().find(|f| f.id == pid) {
            let pos = req.index.min(target.items.len());
            target.items.insert(pos, req.id);
        }
    } else {
        // Moving to root: ensure root ordering contains all root entries in visual order.
        let in_any_folder: std::collections::HashSet<String> = prefs
            .extension_folders
            .iter()
            .flat_map(|f| f.items.iter().cloned())
            .collect();
        let mut root_ids: Vec<String> = entries
            .iter()
            .map(entry_id)
            .filter(|id| !in_any_folder.contains(id))
            .collect();
        root_ids.retain(|id| id != &req.id);
        let pos = req.index.min(root_ids.len());
        root_ids.insert(pos, req.id.clone());

        // Rebuild extension_order keeping hidden/nested/unavailable IDs preserved at the end.
        let mut new_order = root_ids.clone();
        let placed: std::collections::HashSet<&str> = root_ids.iter().map(String::as_str).collect();
        for old_id in &prefs.extension_order {
            if !placed.contains(old_id.as_str()) {
                new_order.push(old_id.clone());
            }
        }
        for entry in entries {
            let id = entry_id(entry);
            if !new_order.contains(&id) {
                new_order.push(id);
            }
        }
        prefs.extension_order = new_order;
    }
    Ok(())
}

/// Returns the local directory containing a non-builtin extension bundle.
pub fn extension_dir_path(entry: &ExtensionEntry) -> Result<std::path::PathBuf, String> {
    if is_builtin(entry) || is_folder(entry) || is_separator(entry) {
        return Err("内置项或虚拟项没有本地目录".into());
    }
    let path = &entry.path;
    if path.is_dir() {
        Ok(path.clone())
    } else if path.is_file() {
        path.parent()
            .map(std::path::Path::to_path_buf)
            .ok_or_else(|| "扩展目录不存在".into())
    } else {
        Err("扩展目录不存在".into())
    }
}

/// Reads the manifest and text script files of an extension bundle for the source viewer.
pub fn read_extension_source(
    entry: &ExtensionEntry,
) -> Result<crate::backend::ExtensionSourceView, String> {
    let id = entry_id(entry);
    let name = entry.name.clone();
    if is_builtin(entry) || is_folder(entry) || is_separator(entry) {
        return Err("内置项或虚拟项不支持查看源码".into());
    }
    let dir = &entry.path;
    if !dir.exists() {
        return Err("扩展目录不存在".into());
    }
    let mut files = Vec::new();
    let mut yaml_content: Option<String> = None;
    let mut candidates = Vec::new();
    if dir.is_file() {
        candidates.push(dir.clone());
    } else if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() {
                candidates.push(p);
            }
        }
    }
    candidates.sort_by(|a, b| {
        let a_cfg = a
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().starts_with("config."));
        let b_cfg = b
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().starts_with("config."));
        b_cfg
            .cmp(&a_cfg)
            .then_with(|| a.file_name().cmp(&b.file_name()))
    });
    const MAX_FILE_BYTES: u64 = 64 * 1024;
    for path in candidates.into_iter().take(12) {
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let low = fname.to_ascii_lowercase();
        let is_text = low.ends_with(".yaml")
            || low.ends_with(".yml")
            || low.ends_with(".json")
            || low.ends_with(".js")
            || low.ends_with(".ts")
            || low.ends_with(".ps1")
            || low.ends_with(".sh")
            || low.ends_with(".py")
            || low.ends_with(".md");
        if !is_text {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        if let Ok(content) = std::fs::read_to_string(&path) {
            if low.starts_with("config.") && (low.ends_with(".yaml") || low.ends_with(".yml")) {
                yaml_content = Some(content.clone());
            }
            files.push(crate::backend::ExtensionSourceFile {
                name: fname.to_owned(),
                content,
            });
        }
    }
    let snippet = yaml_content.map(|y| {
        let trimmed = y.trim_start();
        if trimmed.starts_with("# mioclip") || trimmed.starts_with("# popclip") {
            trimmed.to_owned()
        } else {
            format!("# mioclip\n{trimmed}")
        }
    });
    Ok(crate::backend::ExtensionSourceView {
        id,
        name,
        snippet,
        files,
    })
}

/// Duplicates a non-builtin extension bundle on disk with a fresh identifier and copies its options.
pub fn duplicate_extension_bundle(
    entry: &ExtensionEntry,
    entries: &[ExtensionEntry],
    prefs: &mut Settings,
    english: bool,
) -> Result<String, String> {
    if is_builtin(entry) || is_folder(entry) || is_separator(entry) {
        return Err("内置扩展或虚拟项无法创建副本".into());
    }
    let src = &entry.path;
    if !src.is_dir() {
        return Err("仅支持复制目录格式扩展".into());
    }
    let parent = src.parent().ok_or("找不到扩展目录")?;
    let stem = src
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|n| {
            n.strip_suffix(".mioclipext")
                .or_else(|| n.strip_suffix(".popclipext"))
        })
        .unwrap_or("extension");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1);
    let mut seq = 0u32;
    let dst = loop {
        let suffix = if seq == 0 {
            format!("copy-{stamp}")
        } else {
            format!("copy-{stamp}-{seq}")
        };
        let cand = parent.join(format!("{stem}-{suffix}.mioclipext"));
        if !cand.exists() {
            break cand;
        }
        seq += 1;
    };
    copy_dir_recursive(src, &dst).map_err(|e| e.to_string())?;

    let old_id = entry_id(entry);
    let new_id = format!(
        "{old_id}.copy.{stamp}{}",
        if seq == 0 {
            String::new()
        } else {
            format!(".{seq}")
        }
    );
    let copy_label = if english { " (Copy)" } else { " (副本)" };

    for cfg_name in ["Config.yaml", "Config.yml", "Config.json"] {
        let cfg_path = dst.join(cfg_name);
        if !cfg_path.is_file() {
            continue;
        }
        let raw = std::fs::read_to_string(&cfg_path).map_err(|e| e.to_string())?;
        let updated = if cfg_name.ends_with(".json") {
            let mut val: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert("identifier".into(), json!(new_id));
                match obj.get_mut("name") {
                    Some(Value::String(s)) => s.push_str(copy_label),
                    Some(Value::Object(m)) => {
                        for (lang, v) in m.iter_mut() {
                            if let Some(s) = v.as_str() {
                                let lbl = if lang.to_ascii_lowercase().starts_with("zh") {
                                    " (副本)"
                                } else {
                                    " (Copy)"
                                };
                                *v = json!(format!("{s}{lbl}"));
                            }
                        }
                    }
                    _ => {}
                }
            }
            serde_json::to_string_pretty(&val).map_err(|e| e.to_string())?
        } else {
            rewrite_yaml_id_and_name(&raw, &new_id, copy_label)
        };
        std::fs::write(&cfg_path, updated).map_err(|e| e.to_string())?;
        break;
    }

    if let Some(opts) = prefs.extension_options.get(&old_id).cloned() {
        prefs.extension_options.insert(new_id.clone(), opts);
    }
    if let Some(sec) = prefs.secret_extension_options.get(&old_id).cloned() {
        prefs.secret_extension_options.insert(new_id.clone(), sec);
    }
    if let Some(loc) = prefs.local_extension_options.get(&old_id).cloned() {
        prefs.local_extension_options.insert(new_id.clone(), loc);
    }
    if let Some(ic) = prefs.extension_icons.get(&old_id).cloned() {
        prefs.extension_icons.insert(new_id.clone(), ic);
    }

    // Ensure order contains existing entries and place the copy right after the original.
    for e in entries {
        let eid = entry_id(e);
        if !prefs.extension_order.contains(&eid) {
            prefs.extension_order.push(eid);
        }
    }
    if let Some(pos) = prefs.extension_order.iter().position(|id| id == &old_id) {
        prefs.extension_order.insert(pos + 1, new_id.clone());
    } else {
        prefs.extension_order.push(new_id.clone());
    }
    Ok(new_id)
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            std::fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

fn rewrite_yaml_id_and_name(raw: &str, new_id: &str, copy_suffix: &str) -> String {
    let mut out = Vec::new();
    let mut saw_id = false;
    let mut in_name_map = false;
    for line in raw.lines() {
        let trimmed = line.trim_start();
        let is_top_level = !line.is_empty() && !line.starts_with([' ', '\t']);
        if is_top_level {
            in_name_map = false;
        }
        if is_top_level && let Some(rest) = trimmed.strip_prefix("identifier:") {
            let _ = rest;
            out.push(format!("identifier: {new_id}"));
            saw_id = true;
            continue;
        }
        if is_top_level && let Some(rest) = trimmed.strip_prefix("name:") {
            let val = rest.trim();
            if val.is_empty() {
                in_name_map = true;
                out.push(line.to_owned());
            } else {
                let unquoted = val.trim_matches(['"', '\'']);
                out.push(format!("name: \"{unquoted}{copy_suffix}\""));
            }
            continue;
        }
        if in_name_map && let Some((k, v)) = trimmed.split_once(':') {
            let indent_len = line.len() - trimmed.len();
            let indent = &line[..indent_len];
            let sfx = if k.trim().to_ascii_lowercase().starts_with("zh") {
                " (副本)"
            } else {
                " (Copy)"
            };
            let unquoted = v.trim().trim_matches(['"', '\'']);
            if !unquoted.is_empty() {
                out.push(format!("{indent}{k}: \"{unquoted}{sfx}\""));
                continue;
            }
        }
        out.push(line.to_owned());
    }
    if !saw_id {
        out.insert(0, format!("identifier: {new_id}"));
    }
    let mut joined = out.join("\n");
    if raw.ends_with('\n') {
        joined.push('\n');
    }
    joined
}
