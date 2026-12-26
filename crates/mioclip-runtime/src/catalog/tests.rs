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

#[test]
fn multiple_dynamic_modules_populate_cleanly_on_multiline_log_selection() {
    let root = std::env::temp_dir().join(format!(
        "mioclip-multi-mod-test-{}-{}",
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

    for (dir_name, id, title) in [
        ("ModOne.mioclipext", "ext.mod.one", "One"),
        ("ModTwo.mioclipext", "ext.mod.two", "Two"),
    ] {
        let pkg = root.join(dir_name);
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(
            pkg.join("Config.yaml"),
            format!(
                "name: {title}\nidentifier: {id}\nmodule: module.js\nentitlements: [dynamic]\n"
            ),
        )
        .unwrap();
        std::fs::write(
            pkg.join("module.js"),
            format!(
                r#"
exports.actions = (input) => {{
  if (!input.data || !Array.isArray(input.data.urls) || input.data.urls.length !== 1) return [];
  if (!Array.isArray(input.data.paths) || input.data.paths.length !== 0) return [];
  return [{{ title: "{title}", code: () => popclip.showText("{title}") }}];
}};
"#
            ),
        )
        .unwrap();
    }

    let scanned = mioclip_ext::registry::scan_directory(&root).unwrap();
    assert_eq!(scanned.len(), 2);
    let offers = compose(&scanned, &HashMap::new(), &HashMap::new());
    assert_eq!(offers.len(), 2);

    let mut lines = Vec::new();
    for i in 0..25 {
        lines.push(format!(
            "2026-12-26T02:06:{:02}.123Z DEBUG mioclip_core::hook::gesture: sample line {i}",
            i % 60
        ));
    }
    lines.push("see https://example.com/logs for details".to_owned());
    lines.push(r"\\nonexistent-server\share\debug.log".to_owned());

    let mut sel = Selection::default();
    sel.text = lines.join("\n");
    let matched = match_actions(&sel, &offers, &HashMap::new());
    let titles: Vec<String> = matched
        .into_iter()
        .flatten()
        .filter_map(|btn| match btn.target {
            crate::types::LiveAction::ModuleAction(t) => Some(t.title),
            _ => None,
        })
        .collect();
    assert_eq!(titles, vec!["One", "Two"]);
}
