use super::*;

#[test]
fn search_engine_survives_settings_round_trip() {
    let entries = catalog::builtin_entries();
    let mut prefs = Settings::default();
    let id = "mioclip.search";
    let engine = "https://duckduckgo.com/?q=";
    edit(
        &entries,
        &mut prefs,
        &json!([id, { "engine": engine }]).to_string(),
    )
    .unwrap();
    assert!(
        edit(
            &entries,
            &mut prefs,
            &json!([id, { "engine": "invalid" }]).to_string()
        )
        .is_err()
    );
    let restored = Settings::from_value(&prefs.to_value()).0;
    let entry = entries.iter().find(|e| entry_id(e) == id).unwrap();
    assert_eq!(describe(entry, &restored)["fields"][0]["value"], engine);
    assert_eq!(
        catalog::flatten_options(&entries, &restored.extension_options)["engine"],
        engine
    );
}

#[test]
fn reorder_preserves_missing_packages() {
    let entries = catalog::builtin_entries();
    let mut prefs = Settings::default();
    let mut expected: Vec<_> = entries.iter().map(entry_id).collect();
    prefs.extension_order = expected.clone();
    prefs.extension_order.insert(1, "uninstalled".into());
    assert!(move_to(&entries, &mut prefs, &expected[0], entries.len()).is_err());
    move_to(&entries, &mut prefs, &expected[1], 0).unwrap();
    expected.swap(0, 1);
    expected.insert(1, "uninstalled".into());
    assert_eq!(
        Settings::from_value(&prefs.to_value()).0.extension_order,
        expected
    );
}

#[test]
fn secret_is_not_exposed_and_can_be_updated_or_cleared() {
    let mut entries = catalog::builtin_entries();
    let idx = entries
        .iter()
        .position(|e| entry_id(e) == "mioclip.search")
        .unwrap();
    entries[idx].extension.as_mut().unwrap().options[0].kind = OptionType::Secret;
    let mut prefs = Settings::default();
    prefs
        .secret_extension_options
        .entry(entry_id(&entries[idx]))
        .or_default()
        .insert("engine".into(), "hidden-token".into());
    let desc = describe(&entries[idx], &prefs);
    assert!(!desc.to_string().contains("hidden-token"));
    assert_eq!(desc["fields"][0]["configured"], true);
    assert!(desc["fields"][0]["value"].is_null());

    edit(
        &entries,
        &mut prefs,
        r#"["mioclip.search",{"engine":"  sk-new-secret  "}]"#,
    )
    .unwrap();
    let updated_desc = describe(&entries[idx], &prefs);
    assert!(!updated_desc.to_string().contains("sk-new-secret"));
    assert_eq!(updated_desc["fields"][0]["configured"], true);
    assert!(
        prefs
            .extension_options
            .get("mioclip.search")
            .and_then(|m| m.get("engine"))
            .is_none()
    );
    assert_eq!(
        prefs.secret_extension_options["mioclip.search"]["engine"],
        "sk-new-secret"
    );
    assert_eq!(
        catalog::flatten_options(&entries, &prefs.merged_extension_options())["engine"],
        "sk-new-secret"
    );

    edit(&entries, &mut prefs, r#"["mioclip.search",{"engine":""}]"#).unwrap();
    let cleared_desc = describe(&entries[idx], &prefs);
    assert_eq!(cleared_desc["fields"][0]["configured"], false);
    assert!(
        prefs
            .secret_extension_options
            .get("mioclip.search")
            .and_then(|m| m.get("engine"))
            .is_none()
    );
}

#[test]
fn custom_icon_validates_svg_size_and_round_trips() {
    let entries = catalog::builtin_entries();
    let mut prefs = Settings::default();
    let id = "mioclip.copy";

    set_icon(&entries, &mut prefs, &json!([id, "sparkles"]).to_string()).unwrap();
    let entry = entries.iter().find(|e| entry_id(e) == id).unwrap();
    let desc = describe(entry, &prefs);
    assert_eq!(desc["icon"], "sparkles");
    assert_eq!(desc["customIcon"], "sparkles");

    let valid_svg = r#"<svg viewBox="0 0 24 24"><path d="M5 12h14"/></svg>"#;
    set_icon(&entries, &mut prefs, &json!([id, valid_svg]).to_string()).unwrap();
    assert_eq!(describe(entry, &prefs)["icon"], valid_svg);

    let bad_svg = "<svg viewBox=\"0 0 24 24\"><path d=\"M0 0\"/>";
    assert!(set_icon(&entries, &mut prefs, &json!([id, bad_svg]).to_string()).is_err());

    let oversized_svg = format!(
        "<svg viewBox=\"0 0 24 24\"><path d=\"{}\"/></svg>",
        "M0 0 ".repeat(2000)
    );
    assert!(oversized_svg.len() > MAX_CUSTOM_ICON_BYTES);
    assert!(
        set_icon(
            &entries,
            &mut prefs,
            &json!([id, oversized_svg]).to_string()
        )
        .is_err()
    );

    set_icon(&entries, &mut prefs, &json!([id, ""]).to_string()).unwrap();
    let reset_desc = describe(entry, &prefs);
    assert!(reset_desc["customIcon"].is_null());
    assert_eq!(reset_desc["icon"], reset_desc["defaultIcon"]);

    set_icon(
        &entries,
        &mut prefs,
        &json!([id, "iconify:lucide:sparkles"]).to_string(),
    )
    .unwrap();
    assert_eq!(describe(entry, &prefs)["icon"], "iconify:lucide:sparkles");
    assert!(
        set_icon(
            &entries,
            &mut prefs,
            &json!([id, "iconify:../bad"]).to_string()
        )
        .is_err()
    );
}

#[test]
fn list_option_serializes_and_validates_nested_fields() {
    let val = json!({
        "name": "Snippets",
        "identifier": "ext.snippets",
        "options": [{
            "identifier": "snippets",
            "label": "常用片段",
            "type": "list",
            "item label": "片段",
            "fields": [
                { "identifier": "icon", "type": "icon", "fallback field": "content" },
                { "identifier": "content", "type": "string", "multiline": true, "required": true, "tokens": [{ "token": "{{date}}", "label": "当前日期", "group": "时间" }] },
                { "identifier": "mode", "type": "multiple", "values": ["a", "b"] }
            ],
            "default value": [{ "icon": "clock", "content": "{{time}}", "mode": "a" }]
        }],
        "actions": [{
            "from option": "snippets",
            "javascript": "return mioclip.item.content;"
        }]
    });
    let built = mioclip_ext::Extension::from_value(&val).unwrap();
    let entry = ExtensionEntry {
        path: std::path::PathBuf::from("Snippets.mioclipext"),
        identifier: Some("ext.snippets".into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: built.extension.name.clone(),
        action_count: built.extension.actions.len(),
        extension: Some(built.extension),
    };
    let entries = vec![entry];
    let mut prefs = Settings::default();

    let desc = describe(&entries[0], &prefs);
    assert_eq!(desc["fields"][0]["kind"], "list");
    assert_eq!(desc["fields"][0]["itemLabel"], "片段");
    assert_eq!(desc["fields"][0]["listFields"][0]["kind"], "icon");
    assert_eq!(
        desc["fields"][0]["listFields"][0]["fallbackField"],
        "content"
    );
    assert_eq!(
        desc["fields"][0]["listFields"][1]["tokens"][0]["token"],
        "{{date}}"
    );
    assert_eq!(
        desc["fields"][0]["listFields"][1]["tokens"][0]["group"],
        "时间"
    );

    let updated = json!([{ "icon": "text:Hi", "content": "Hello", "mode": "b" }]).to_string();
    edit(
        &entries,
        &mut prefs,
        &json!(["ext.snippets", { "snippets": updated }]).to_string(),
    )
    .unwrap();
    assert_eq!(
        catalog::flatten_options(&entries, &prefs.extension_options)["snippets"],
        updated
    );

    let bad_enum = json!([{ "icon": "", "content": "x", "mode": "invalid" }]).to_string();
    assert!(
        edit(
            &entries,
            &mut prefs,
            &json!(["ext.snippets", { "snippets": bad_enum }]).to_string(),
        )
        .is_err()
    );

    let oversized_svg = format!(
        "<svg viewBox=\"0 0 24 24\"><path d=\"{}\"/></svg>",
        "M0 0 ".repeat(1000)
    );
    let bad_svg_list = json!([{ "icon": oversized_svg, "content": "x" }]).to_string();
    assert!(
        edit(
            &entries,
            &mut prefs,
            &json!(["ext.snippets", { "snippets": bad_svg_list }]).to_string(),
        )
        .is_err()
    );
}

#[test]
fn number_options_and_list_enabled_flags_validate_cleanly() {
    let val = json!({
        "name": "Numbers",
        "identifier": "ext.numbers",
        "options": [
            { "identifier": "port", "type": "integer", "min": 1, "max": 65535, "step": 1, "default value": 3000 },
            {
                "identifier": "profiles",
                "type": "list",
                "fields": [
                    { "identifier": "weight", "type": "number", "min": 0.0, "max": 10.0, "step": 0.5 },
                    { "identifier": "timeout", "type": "integer", "min": 1, "max": 60 }
                ],
                "default value": [{ "enabled": false, "weight": "1.5", "timeout": "10" }]
            }
        ],
        "actions": [{
            "from option": "profiles",
            "javascript": "return mioclip.options.port;"
        }]
    });
    let built = mioclip_ext::Extension::from_value(&val).unwrap();
    let entry = ExtensionEntry {
        path: std::path::PathBuf::from("Numbers.mioclipext"),
        identifier: Some("ext.numbers".into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: built.extension.name.clone(),
        action_count: built.extension.actions.len(),
        extension: Some(built.extension),
    };
    let entries = vec![entry];
    let mut prefs = Settings::default();

    let desc = describe(&entries[0], &prefs);
    assert_eq!(desc["fields"][0]["kind"], "number");
    assert_eq!(desc["fields"][0]["integer"], true);
    assert_eq!(desc["fields"][0]["max"], 65535.0);

    assert!(edit(&entries, &mut prefs, r#"["ext.numbers",{"port":"8080"}]"#).is_ok());
    assert!(edit(&entries, &mut prefs, r#"["ext.numbers",{"port":"80.5"}]"#).is_err());
    assert!(edit(&entries, &mut prefs, r#"["ext.numbers",{"port":"99999"}]"#).is_err());
    assert!(edit(
        &entries,
        &mut prefs,
        r#"["ext.numbers",{"profiles":"[{\"enabled\":false,\"weight\":\"2.5\",\"timeout\":\"30\"}]"}]"#,
    ).is_ok());
    assert!(
        edit(
            &entries,
            &mut prefs,
            r#"["ext.numbers",{"profiles":"[{\"timeout\":\"1.5\"}]"}]"#,
        )
        .is_err()
    );
}

#[test]
fn range_options_describe_unit_and_validate_bounds() {
    let val = json!({
        "name": "Ranges",
        "identifier": "ext.ranges",
        "options": [
            { "identifier": "delay", "type": "range", "min": 100, "max": 2000, "step": 50, "unit": "ms", "default value": 500 },
            { "identifier": "opacity", "type": "range", "min": 0, "max": 1, "step": 0.05 },
            {
                "identifier": "presets",
                "type": "list",
                "fields": [
                    { "identifier": "delay", "type": "range", "min": 0, "max": 1000, "step": 50, "unit": "ms" }
                ]
            }
        ],
        "actions": [{
            "from option": "presets",
            "javascript": "return mioclip.options.delay;"
        }]
    });
    let built = mioclip_ext::Extension::from_value(&val).unwrap();
    let entry = ExtensionEntry {
        path: std::path::PathBuf::from("Ranges.mioclipext"),
        identifier: Some("ext.ranges".into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: built.extension.name.clone(),
        action_count: built.extension.actions.len(),
        extension: Some(built.extension),
    };
    let entries = vec![entry];
    let mut prefs = Settings::default();

    let desc = describe(&entries[0], &prefs);
    assert_eq!(desc["fields"][0]["kind"], "range");
    assert_eq!(desc["fields"][0]["integer"], true);
    assert_eq!(desc["fields"][0]["min"], 100.0);
    assert_eq!(desc["fields"][0]["max"], 2000.0);
    assert_eq!(desc["fields"][0]["step"], 50.0);
    assert_eq!(desc["fields"][0]["unit"], "ms");
    assert_eq!(desc["fields"][1]["value"], "0");
    assert_eq!(desc["fields"][2]["listFields"][0]["kind"], "range");
    assert_eq!(desc["fields"][2]["listFields"][0]["unit"], "ms");

    assert!(edit(&entries, &mut prefs, r#"["ext.ranges",{"delay":"750"}]"#).is_ok());
    assert!(edit(&entries, &mut prefs, r#"["ext.ranges",{"delay":"50"}]"#).is_err());
    assert!(edit(&entries, &mut prefs, r#"["ext.ranges",{"delay":"2500"}]"#).is_err());
    assert!(edit(&entries, &mut prefs, r#"["ext.ranges",{"delay":"150.5"}]"#).is_err());
    assert!(edit(&entries, &mut prefs, r#"["ext.ranges",{"opacity":"0.75"}]"#).is_ok());
    assert!(edit(&entries, &mut prefs, r#"["ext.ranges",{"opacity":"1.2"}]"#).is_err());
    assert!(
        edit(
            &entries,
            &mut prefs,
            r#"["ext.ranges",{"presets":"[{\"delay\":\"250\"}]"}]"#,
        )
        .is_ok()
    );
    assert!(
        edit(
            &entries,
            &mut prefs,
            r#"["ext.ranges",{"presets":"[{\"delay\":\"1500\"}]"}]"#,
        )
        .is_err()
    );
}

#[test]
fn path_option_is_stored_in_local_extension_options_only() {
    let val = json!({
        "name": "Paths",
        "identifier": "ext.paths",
        "options": [
            { "identifier": "exe", "type": "path" },
            { "identifier": "label", "type": "string" }
        ],
        "actions": [{
            "title": "Run",
            "javascript": "return mioclip.options.exe;"
        }]
    });
    let built = mioclip_ext::Extension::from_value(&val).unwrap();
    let entry = ExtensionEntry {
        path: std::path::PathBuf::from("Paths.mioclipext"),
        identifier: Some("ext.paths".into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: built.extension.name.clone(),
        action_count: built.extension.actions.len(),
        extension: Some(built.extension),
    };
    let entries = vec![entry];
    let mut prefs = Settings::default();

    edit(
        &entries,
        &mut prefs,
        r#"["ext.paths",{"exe":"C:\\Tools\\app.exe","label":"Demo"}]"#,
    )
    .unwrap();

    assert_eq!(
        prefs.local_extension_options["ext.paths"]["exe"],
        r"C:\Tools\app.exe"
    );
    assert!(
        prefs
            .extension_options
            .get("ext.paths")
            .and_then(|m| m.get("exe"))
            .is_none()
    );
    assert_eq!(prefs.extension_options["ext.paths"]["label"], "Demo");
    let merged = prefs.merged_extension_options();
    assert_eq!(
        catalog::flatten_options(&entries, &merged)["exe"],
        r"C:\Tools\app.exe"
    );
    let desc = describe(&entries[0], &prefs);
    assert_eq!(desc["fields"][0]["value"], r"C:\Tools\app.exe");
    assert_eq!(desc["fields"][1]["value"], "Demo");
}

#[test]
fn folder_lifecycle_create_rename_items_delete_and_persist() {
    let dir = tempfile::tempdir().unwrap();
    let settings_path = dir.path().join("settings.json");

    let mk_entry = |id: &str, name: &str| {
        let built = mioclip_ext::Extension::from_value(&json!({
            "name": name,
            "identifier": id,
            "actions": [{ "title": name, "command": "copy" }]
        }))
        .unwrap();
        ExtensionEntry {
            path: std::path::PathBuf::from(format!("{name}.mioclipext")),
            identifier: Some(id.into()),
            state: mioclip_ext::registry::ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension),
        }
    };
    let entries = vec![mk_entry("ext.alpha", "Alpha"), mk_entry("ext.beta", "Beta")];
    let mut prefs = Settings::default();
    let fid = create_folder(&entries, &mut prefs, "新建文件夹", None).unwrap();
    assert_eq!(prefs.extension_order[0], fid);

    prefs.save(&settings_path).unwrap();
    let raw = std::fs::read_to_string(&settings_path).unwrap();
    assert!(raw.contains("\"extension folders\""));

    let (reloaded, warnings) = Settings::load(&settings_path);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(reloaded.extension_folders.len(), 1);
    assert_eq!(reloaded.extension_folders[0].id, fid);
    assert_eq!(reloaded.extension_order[0], fid);

    prefs = reloaded;
    rename_folder(
        &mut prefs,
        &serde_json::to_string(&(fid.clone(), "常用工具")).unwrap(),
    )
    .unwrap();
    assert_eq!(prefs.extension_folders[0].name, "常用工具");

    set_folder_items(
        &entries,
        &mut prefs,
        &serde_json::to_string(&(fid.clone(), vec!["ext.alpha", "ext.beta"])).unwrap(),
    )
    .unwrap();
    assert_eq!(
        prefs.extension_folders[0].items,
        vec!["ext.alpha".to_owned(), "ext.beta".to_owned()]
    );

    delete_folder(&mut prefs, &fid).unwrap();
    assert!(prefs.extension_folders.is_empty());
    assert!(prefs.extension_order.contains(&"ext.alpha".to_owned()));
    assert!(prefs.extension_order.contains(&"ext.beta".to_owned()));
}

#[test]
fn nested_folders_tree_move_cycle_guard_and_promote_on_delete() {
    let mk_entry = |id: &str, name: &str| {
        let built = mioclip_ext::Extension::from_value(&json!({
            "name": name,
            "identifier": id,
            "actions": [{ "title": name, "command": "copy" }]
        }))
        .unwrap();
        ExtensionEntry {
            path: std::path::PathBuf::from(format!("{name}.mioclipext")),
            identifier: Some(id.into()),
            state: mioclip_ext::registry::ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension),
        }
    };
    let mk_folder_entry = |id: &str, name: &str| ExtensionEntry {
        path: std::path::PathBuf::new(),
        identifier: Some(id.into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: name.into(),
        action_count: 0,
        extension: None,
    };

    let mut entries = vec![mk_entry("ext.a", "Alpha"), mk_entry("ext.b", "Beta")];
    let mut prefs = Settings::default();

    let f1 = create_folder(&entries, &mut prefs, "Root", None).unwrap();
    entries.push(mk_folder_entry(&f1, "Root"));
    let f2 = create_folder(&entries, &mut prefs, "Mid", Some(&f1)).unwrap();
    entries.push(mk_folder_entry(&f2, "Mid"));
    let f3 = create_folder(&entries, &mut prefs, "Leaf", Some(&f2)).unwrap();
    entries.push(mk_folder_entry(&f3, "Leaf"));
    let f4 = create_folder(&entries, &mut prefs, "Deep", Some(&f3)).unwrap();
    entries.push(mk_folder_entry(&f4, "Deep"));

    // Depth 5 (index 4) must be rejected.
    assert!(create_folder(&entries, &mut prefs, "TooDeep", Some(&f4)).is_err());

    // Moving Root into its descendant Leaf must be rejected (cycle guard).
    assert!(
        tree_move(
            &entries,
            &mut prefs,
            &json!({ "id": f1, "parentId": f3, "index": 0 }).to_string(),
        )
        .is_err()
    );

    // Move ext.a into Mid, then reorder inside Mid.
    tree_move(
        &entries,
        &mut prefs,
        &json!({ "id": "ext.a", "parentId": f2, "index": 1 }).to_string(),
    )
    .unwrap();
    assert_eq!(
        prefs
            .extension_folders
            .iter()
            .find(|f| f.id == f2)
            .unwrap()
            .items,
        vec![f3.clone(), "ext.a".to_owned()]
    );

    // Delete Mid -> its children (Leaf, ext.a) are promoted directly into Root.
    delete_folder(&mut prefs, &f2).unwrap();
    assert_eq!(
        prefs
            .extension_folders
            .iter()
            .find(|f| f.id == f1)
            .unwrap()
            .items,
        vec![f3.clone(), "ext.a".to_owned()]
    );

    // Move ext.a back to root at index 0.
    tree_move(
        &entries,
        &mut prefs,
        &json!({ "id": "ext.a", "parentId": null, "index": 0 }).to_string(),
    )
    .unwrap();
    assert_eq!(prefs.extension_order[0], "ext.a");
}

#[test]
fn source_viewer_and_duplicate_extension_bundle_work() {
    let dir = tempfile::tempdir().unwrap();
    let ext_dir = dir.path().join("Demo.mioclipext");
    std::fs::create_dir_all(&ext_dir).unwrap();
    let yaml = "name:\n  en: Demo\n  zh-CN: 示例\nidentifier: com.test.demo\nactions:\n  - title: Run\n    module: main.js\n";
    std::fs::write(ext_dir.join("Config.yaml"), yaml).unwrap();
    std::fs::write(ext_dir.join("main.js"), "exports.actions = () => [];").unwrap();

    let entry = ExtensionEntry {
        path: ext_dir.clone(),
        identifier: Some("com.test.demo".into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: "Demo".into(),
        action_count: 1,
        extension: None,
    };

    let src = read_extension_source(&entry).expect("read source");
    assert_eq!(src.files.len(), 2);
    assert_eq!(src.files[0].name, "Config.yaml");
    assert!(src.snippet.as_deref().unwrap().starts_with("# mioclip\n"));

    let mut prefs = Settings::default();
    prefs.extension_options.insert(
        "com.test.demo".into(),
        [("mode".into(), "paste".into())].into(),
    );
    let new_id =
        duplicate_extension_bundle(&entry, std::slice::from_ref(&entry), &mut prefs, false)
            .expect("duplicate");
    assert!(new_id.starts_with("com.test.demo.copy."));
    assert_eq!(prefs.extension_options[&new_id]["mode"], "paste");
    let copied_dirs: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("Demo-copy-"))
        .collect();
    assert_eq!(copied_dirs.len(), 1);
    let copied_cfg = std::fs::read_to_string(copied_dirs[0].path().join("Config.yaml")).unwrap();
    assert!(copied_cfg.contains(&new_id));
    assert!(copied_cfg.contains("示例 (副本)"));
    assert!(copied_cfg.contains("Demo (Copy)"));
}

#[test]
fn create_folder_and_separator_after_selection_and_top_fallback() {
    let mk_entry = |id: &str, name: &str| ExtensionEntry {
        path: std::path::PathBuf::new(),
        name: name.into(),
        identifier: Some(id.into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        action_count: 1,
        warnings: vec![],
        error: None,
        extension: None,
    };
    let entries = vec![
        mk_entry("ext.a", "Alpha"),
        mk_entry("ext.b", "Beta"),
        mk_entry("ext.c", "Gamma"),
    ];
    let mut prefs = Settings {
        extension_order: vec!["ext.a".into(), "ext.b".into(), "ext.c".into()],
        ..Default::default()
    };

    // No selection -> inserts at top (index 0).
    let top_sep = create_separator_after(&entries, &mut prefs, None).unwrap();
    assert_eq!(prefs.extension_order[0], top_sep);

    // Selected root item ext.b -> inserts right after ext.b.
    let mid_folder = create_folder_after(&entries, &mut prefs, "Mid", Some("ext.b")).unwrap();
    let pos_b = prefs
        .extension_order
        .iter()
        .position(|x| x == "ext.b")
        .unwrap();
    assert_eq!(prefs.extension_order[pos_b + 1], mid_folder);

    // Selected child inside folder -> inserts right after child inside folder.items.
    prefs
        .extension_folders
        .iter_mut()
        .find(|f| f.id == mid_folder)
        .unwrap()
        .items = vec!["ext.a".into(), "ext.c".into()];
    let inner_sep = create_separator_after(&entries, &mut prefs, Some("ext.a")).unwrap();
    let items = &prefs
        .extension_folders
        .iter()
        .find(|f| f.id == mid_folder)
        .unwrap()
        .items;
    assert_eq!(
        items,
        &vec!["ext.a".to_owned(), inner_sep.clone(), "ext.c".to_owned()]
    );
    assert!(prefs.extension_order.contains(&inner_sep));

    // Disabled selection falls back to index 0.
    prefs.disabled_extensions = vec!["ext.c".into()];
    let f_top = create_folder_after(&entries, &mut prefs, "Top", Some("ext.c")).unwrap();
    assert_eq!(prefs.extension_order[0], f_top);
}

#[test]
fn folder_set_icon_uses_folder_field_and_never_writes_extension_icons() {
    let mut prefs = Settings::default();
    let fid = create_folder(&[], &mut prefs, "翻译", None).unwrap();
    assert_eq!(prefs.extension_folders[0].icon, None);

    let folder_entry = ExtensionEntry {
        path: std::path::PathBuf::from(format!("mioclip-folder://{fid}")),
        identifier: Some(fid.clone()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: "翻译".into(),
        action_count: 0,
        extension: None,
    };
    let entries = vec![folder_entry.clone()];

    // Default icon state
    let d0 = describe(&folder_entry, &prefs);
    assert_eq!(d0["icon"], "folder");
    assert_eq!(d0["defaultIcon"], "folder");
    assert!(d0["customIcon"].is_null());

    // Set custom Iconify icon -> stored on folder.icon only
    set_icon(
        &entries,
        &mut prefs,
        &json!([fid, "iconify:solar:translate-bold"]).to_string(),
    )
    .unwrap();
    assert_eq!(
        prefs.extension_folders[0].icon.as_deref(),
        Some("iconify:solar:translate-bold")
    );
    assert!(!prefs.extension_icons.contains_key(&fid));
    let d1 = describe(&folder_entry, &prefs);
    assert_eq!(d1["icon"], "iconify:solar:translate-bold");
    assert_eq!(d1["customIcon"], "iconify:solar:translate-bold");
    assert_eq!(d1["defaultIcon"], "folder");

    // Reset with empty string -> folder.icon becomes None
    set_icon(&entries, &mut prefs, &json!([fid, ""]).to_string()).unwrap();
    assert_eq!(prefs.extension_folders[0].icon, None);
    assert!(!prefs.extension_icons.contains_key(&fid));
    let d2 = describe(&folder_entry, &prefs);
    assert_eq!(d2["icon"], "folder");
    assert!(d2["customIcon"].is_null());
    assert_eq!(d2["defaultIcon"], "folder");

    // Reset with explicit "folder" -> folder.icon becomes None
    set_icon(&entries, &mut prefs, &json!([fid, "star"]).to_string()).unwrap();
    set_icon(&entries, &mut prefs, &json!([fid, "folder"]).to_string()).unwrap();
    assert_eq!(prefs.extension_folders[0].icon, None);
    assert!(!prefs.extension_icons.contains_key(&fid));
}

#[test]
fn describe_item_hides_options_for_other_platforms() {
    let (current_os, other_os) = if cfg!(target_os = "windows") {
        ("windows", "macos")
    } else if cfg!(target_os = "linux") {
        ("linux", "macos")
    } else {
        ("macos", "windows")
    };

    let built = mioclip_ext::Extension::from_value(&json!({
        "name": "Cross",
        "identifier": "ext.cross",
        "options": [
            { "identifier": "shared", "type": "string" },
            { "identifier": "cur_only", "type": "path", "platforms": [current_os] },
            { "identifier": "other_only", "type": "path", "platforms": [other_os] }
        ],
        "actions": [{ "title": "Go", "url": "https://example.com/?q={mioclip text}" }]
    }))
    .unwrap();
    let entry = ExtensionEntry {
        path: std::path::PathBuf::from("Cross.mioclipext"),
        identifier: Some("ext.cross".into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: built.extension.name.clone(),
        action_count: built.extension.actions.len(),
        extension: Some(built.extension),
    };

    let item = describe_item(&entry, &Settings::default());
    let ids: Vec<&str> = item.fields.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, vec!["shared", "cur_only"]);
}

#[test]
fn extension_dir_path_handles_dir_file_missing_and_virtual_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let ext_dir = tmp.path().join("MyExt.mioclipext");
    std::fs::create_dir_all(&ext_dir).unwrap();
    let file_path = tmp.path().join("single.js");
    std::fs::write(&file_path, "// ok").unwrap();

    let mk = |id: &str, path: std::path::PathBuf| ExtensionEntry {
        path,
        identifier: Some(id.into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: "Test".into(),
        action_count: 1,
        extension: None,
    };

    assert_eq!(
        extension_dir_path(&mk("com.test.dir", ext_dir.clone())).unwrap(),
        ext_dir
    );
    assert_eq!(
        extension_dir_path(&mk("com.test.file", file_path)).unwrap(),
        tmp.path()
    );
    assert!(extension_dir_path(&mk("com.test.missing", tmp.path().join("nope"))).is_err());
    assert!(extension_dir_path(&mk("mioclip.copy", std::path::PathBuf::new())).is_err());
    assert!(extension_dir_path(&mk("mioclip.folder.1", ext_dir.clone())).is_err());
    assert!(extension_dir_path(&mk("mioclip.separator.1", ext_dir)).is_err());
}
