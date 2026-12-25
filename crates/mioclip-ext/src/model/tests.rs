use super::*;
use serde_json::json;

fn build(value: Value) -> Built {
    Extension::from_value(&value).expect("should build")
}

#[test]
fn top_level_config_can_be_the_only_action() {
    let built = build(json!({ "name": "Open", "url": "https://x.com/?q=***" }));
    assert_eq!(built.extension.actions.len(), 1);
    assert!(matches!(
        built.extension.actions[0].kind,
        ActionKind::Url { .. }
    ));
}

/// The cascade: fields set once at the top level reach every action.
#[test]
fn top_level_action_fields_cascade() {
    let built = build(json!({
        "name": "Formatting",
        "requirements": ["cut", "formatting"],
        "stay visible": true,
        "actions": [
            { "title": "Bold", "key combo": "command b" },
            { "title": "Italic", "key combo": "command i", "stay visible": false }
        ]
    }));

    let actions = &built.extension.actions;
    assert_eq!(actions.len(), 2);
    assert_eq!(actions[0].requirements.specs().len(), 2);
    assert_eq!(actions[1].requirements.specs().len(), 2);
    assert!(actions[0].stay_visible);
    // An action's own value wins over the inherited one.
    assert!(!actions[1].stay_visible);
}

/// Only listed fields cascade — an extension's `name` must not become every
/// action's `name`, and unknown keys must not leak in either.
#[test]
fn non_action_fields_do_not_cascade() {
    let built = build(json!({
        "name": "Ext",
        "description": "top level only",
        "actions": [{ "url": "https://a.com" }]
    }));
    assert_eq!(built.extension.actions[0].title, None);
}

#[test]
fn action_type_is_chosen_by_which_key_is_present() {
    let cases = [
        (json!({ "name": "a", "url": "https://x" }), "url"),
        (json!({ "name": "a", "key combo": "command b" }), "key"),
        (json!({ "name": "a", "shell script": "echo hi" }), "shell"),
        (json!({ "name": "a", "javascript": "return 1" }), "js"),
        (json!({ "name": "a", "command": "copy" }), "builtin"),
    ];
    for (value, label) in cases {
        let built = build(value);
        let kind = &built.extension.actions[0].kind;
        let matched = matches!(
            (label, kind),
            ("url", ActionKind::Url { .. })
                | ("key", ActionKind::KeyCombo { .. })
                | ("shell", ActionKind::Shell { .. })
                | ("js", ActionKind::JavaScript { .. })
                | ("builtin", ActionKind::Builtin { .. })
        );
        assert!(matched, "{label} action typed as {kind:?}");
    }
}

#[test]
fn macos_only_actions_are_kept_and_explained() {
    let built = build(json!({ "name": "a", "applescript": "say hi" }));
    match &built.extension.actions[0].kind {
        ActionKind::Unsupported { kind, .. } => assert_eq!(*kind, "AppleScript"),
        other => panic!("expected Unsupported, got {other:?}"),
    }
    assert!(built.warnings.iter().any(|w| w.contains("AppleScript")));
}

#[test]
fn script_file_and_inline_are_distinguished() {
    let inline = build(json!({ "name": "a", "shell script": "echo" }));
    assert!(matches!(
        &inline.extension.actions[0].kind,
        ActionKind::Shell {
            source: ScriptSource::Inline(_),
            ..
        }
    ));

    let file = build(json!({ "name": "a", "shell script file": "run.ps1" }));
    assert!(matches!(
        &file.extension.actions[0].kind,
        ActionKind::Shell {
            source: ScriptSource::File(_),
            ..
        }
    ));
}

#[test]
fn key_combos_accepts_one_or_many() {
    let one = build(json!({ "name": "a", "key combo": "command b" }));
    assert!(matches!(&one.extension.actions[0].kind,
            ActionKind::KeyCombo { combos } if combos.len() == 1));

    let many = build(json!({ "name": "a", "key combos": ["command b", "command i"] }));
    assert!(matches!(&many.extension.actions[0].kind,
            ActionKind::KeyCombo { combos } if combos.len() == 2));
}

/// Older plists spell a combo as {keyCode, modifiers} with raw macOS
/// virtual key codes. Preserved verbatim so a remapping table can be
/// applied later; guessing here would silently bind the wrong key.
#[test]
fn legacy_dictionary_key_combo_is_preserved() {
    let built = build(json!({
        "name": "Delete",
        "key combo": { "key code": 51, "modifiers": 0 }
    }));
    assert!(matches!(
        &built.extension.actions[0].kind,
        ActionKind::KeyCombo { combos }
            if combos[0] == KeyCombo::MacKeyCode { key_code: 51, modifiers: 0 }
    ));
}

/// An extension whose action lives in a JS module is not broken, it just
/// needs an engine we have not built yet.
#[test]
fn module_backed_extension_records_its_dependency() {
    let built = build(json!({
        "name": "Base64", "module": "base64.js",
        "options": [{ "identifier": "variant", "type": "string" }]
    }));
    assert!(matches!(
        &built.extension.actions[0].kind,
        ActionKind::Module { source: ScriptSource::File(path) } if path == "base64.js"
    ));
}

/// Several official extensions exist only to show a computed label.
#[test]
fn title_only_action_is_a_display() {
    let built = build(json!({
        "name": "Word Count",
        "actions": [{ "title": "{popclip wordcount} Words" }]
    }));
    assert_eq!(built.extension.actions[0].kind, ActionKind::Display);
}

/// Display is the last resort, so it must not swallow a real type.
#[test]
fn display_does_not_mask_a_typed_action() {
    let built = build(json!({
        "name": "a",
        "actions": [{ "title": "Open", "url": "https://x.com" }]
    }));
    assert!(matches!(
        built.extension.actions[0].kind,
        ActionKind::Url { .. }
    ));
}

#[test]
fn requirements_default_to_text_when_omitted() {
    let built = build(json!({ "name": "a", "url": "https://x" }));
    assert_eq!(
        built.extension.actions[0].requirements,
        Requirements::default_text()
    );
}

#[test]
fn steps_are_parsed_and_validated() {
    let built = build(json!({
        "name": "a", "shell script": "x",
        "before": "paste-plain", "after": "copy-selection"
    }));
    assert_eq!(built.extension.actions[0].before, Some(Step::PastePlain));
    assert_eq!(built.extension.actions[0].after, Some(Step::CopySelection));
}

/// `copy-result` acts on output that does not exist before the action runs.
#[test]
fn result_steps_are_rejected_in_the_before_position() {
    let built = build(json!({
        "name": "a", "shell script": "x", "before": "copy-result"
    }));
    assert_eq!(built.extension.actions[0].before, None);
    assert!(built.warnings.iter().any(|w| w.contains("copy-result")));
}

#[test]
fn unknown_step_warns_rather_than_failing_the_extension() {
    let built = build(json!({ "name": "a", "shell script": "x", "after": "explode" }));
    assert_eq!(built.extension.actions[0].after, None);
    assert!(built.warnings.iter().any(|w| w.contains("explode")));
}

#[test]
fn localized_strings_prefer_english_then_anything() {
    set_preferred_language("en");
    let built = build(json!({
        "name": { "en": "Search", "zh-hans": "搜索" },
        "url": "https://x"
    }));
    assert_eq!(built.extension.name, "Search");

    set_preferred_language("zh");
    let built_zh = build(json!({
        "name": { "en": "Search", "zh cn": "搜索" },
        "description": { "en": "Translate with tool", "zh-CN": "使用工具翻译" },
        "url": "https://x"
    }));
    assert_eq!(built_zh.extension.name, "搜索");
    assert_eq!(
        built_zh.extension.description.as_deref(),
        Some("使用工具翻译")
    );

    let only_other = build(json!({ "name": { "de": "Suche" }, "url": "https://x" }));
    assert_eq!(only_other.extension.name, "Suche");
}

#[test]
fn options_are_typed() {
    let built = build(json!({
        "name": "a", "url": "https://x",
        "options": [
            { "identifier": "site", "type": "multiple",
              "values": ["a", "b"], "value labels": ["A", "B"] },
            { "identifier": "bold", "type": "boolean", "default value": true },
            { "identifier": "key", "type": "secret" },
            { "identifier": "info", "type": "heading" },
            {
                "identifier": "exe_path",
                "type": "path",
                "filters": ["exe"],
                "default value": "%LOCALAPPDATA%\\Programs\\App\\App.exe",
                "detect": {
                    "env": ["APP_EXE"],
                    "app names": ["Example App"],
                    "executable": "App.exe",
                    "candidates": ["%LOCALAPPDATA%\\Programs\\App\\App.exe"]
                }
            }
        ]
    }));

    let opts = &built.extension.options;
    assert_eq!(opts.len(), 5);
    assert!(matches!(&opts[0].kind, OptionType::Multiple { values, .. } if values.len() == 2));
    assert_eq!(opts[1].default_value.as_deref(), Some("1"));
    assert_eq!(opts[2].kind, OptionType::Secret);
    assert_eq!(opts[3].kind, OptionType::Heading);
    assert!(matches!(
        &opts[4].kind,
        OptionType::Path { detect, filters }
            if filters == &["exe"]
                && detect.env == ["APP_EXE"]
                && detect.app_names == ["Example App"]
                && detect.executable.as_deref() == Some("App.exe")
                && detect.candidates == ["%LOCALAPPDATA%\\Programs\\App\\App.exe"]
    ));
}

/// A secret with a default would end up written to the config file, which
/// is exactly what storing it in the credential manager avoids.
#[test]
fn secret_options_cannot_carry_a_default() {
    let built = build(json!({
        "name": "a", "url": "https://x",
        "options": [{ "identifier": "k", "type": "secret", "default value": "hunter2" }]
    }));
    assert_eq!(built.extension.options[0].default_value, None);
    assert!(built.warnings.iter().any(|w| w.contains("secret")));
}

#[test]
fn missing_name_is_an_error() {
    assert!(matches!(
        Extension::from_value(&json!({ "url": "https://x" })),
        Err(ModelError::MissingName)
    ));
}

#[test]
fn no_recognisable_action_is_an_error() {
    assert!(matches!(
        Extension::from_value(&json!({ "name": "a", "description": "nothing to do" })),
        Err(ModelError::NoActions)
    ));
}

#[test]
fn paste_command_defaults_to_paste_requirement() {
    use crate::requirement::Requirement;

    let built_paste = build(json!({
        "name": "Paste Test",
        "actions": [{ "title": "Paste", "command": "paste" }]
    }));
    assert_eq!(
        built_paste.extension.actions[0].requirements.specs()[0].requirement,
        Requirement::Paste
    );

    let built_copy = build(json!({
        "name": "Copy Test",
        "actions": [{ "title": "Copy", "command": "copy" }]
    }));
    assert_eq!(
        built_copy.extension.actions[0].requirements.specs()[0].requirement,
        Requirement::Text
    );
}

#[test]
fn list_option_and_from_option_action_parse_cleanly() {
    let built = build(json!({
        "name": "Snippets",
        "options": [{
            "identifier": "snippets",
            "type": "list",
            "item label": { "en": "Snippet", "zh-CN": "片段" },
            "fields": [
                { "identifier": "icon", "type": "icon", "fallback field": "content" },
                { "identifier": "content", "type": "string", "multiline": true, "required": true }
            ],
            "default value": [{ "icon": "clock", "content": "{{time}}" }]
        }],
        "actions": [{
            "from option": "snippets",
            "icon field": "icon",
            "title field": "content",
            "requirements": ["paste"],
            "after": "paste-result",
            "javascript": "return mioclip.item.content;"
        }]
    }));
    assert!(built.warnings.is_empty());
    assert_eq!(
        built.extension.actions[0].from_option.as_deref(),
        Some("snippets")
    );
    assert_eq!(
        built.extension.actions[0].icon_field.as_deref(),
        Some("icon")
    );
    assert_eq!(
        built.extension.actions[0].title_field.as_deref(),
        Some("content")
    );
    assert!(matches!(
        &built.extension.options[0].kind,
        OptionType::List { fields, .. } if fields.len() == 2
    ));
}

#[test]
fn number_and_integer_options_parse_with_bounds() {
    let built = build(json!({
        "name": "Numeric",
        "options": [
            { "identifier": "port", "type": "integer", "min": 1, "max": 65535, "step": 1, "default value": 3000 },
            { "identifier": "scale", "type": "number", "min": 0.5, "max": 3.0, "step": 0.25, "default value": 1.25 }
        ],
        "actions": [{ "title": "Go", "javascript": "return mioclip.options.port;" }]
    }));
    assert!(built.warnings.is_empty());
    assert_eq!(
        built.extension.options[0].kind,
        OptionType::Number {
            integer: true,
            min: Some(1.0),
            max: Some(65535.0),
            step: Some(1.0),
            unit: None,
        }
    );
    assert_eq!(
        built.extension.options[1].kind,
        OptionType::Number {
            integer: false,
            min: Some(0.5),
            max: Some(3.0),
            step: Some(0.25),
            unit: None,
        }
    );
    assert_eq!(
        built.extension.options[0].default_value.as_deref(),
        Some("3000")
    );
    assert_eq!(
        built.extension.options[1].default_value.as_deref(),
        Some("1.25")
    );
}

#[test]
fn range_and_slider_options_parse_with_unit_and_list_fields() {
    let built = build(json!({
        "name": "Sliders",
        "options": [
            { "identifier": "delay", "type": "range", "min": 100, "max": 2000, "step": 50, "unit": "ms", "default value": 500 },
            { "identifier": "opacity", "type": "slider", "min": 0, "max": 1, "step": 0.05, "default value": 0.75 },
            { "identifier": "whole_step", "type": "range", "min": 0, "max": 10, "integer": false },
            {
                "identifier": "presets",
                "type": "list",
                "fields": [
                    { "identifier": "delay", "type": "range", "min": 0, "max": 1000, "step": 50, "unit": "ms" },
                    { "identifier": "retries", "type": "integer", "min": 0, "max": 10, "unit": "次" }
                ]
            }
        ],
        "actions": [{ "title": "Go", "javascript": "return mioclip.options.delay;" }]
    }));
    assert!(built.warnings.is_empty());
    assert_eq!(
        built.extension.options[0].kind,
        OptionType::Range {
            integer: true,
            min: 100.0,
            max: 2000.0,
            step: Some(50.0),
            unit: Some("ms".into()),
        }
    );
    assert_eq!(
        built.extension.options[1].kind,
        OptionType::Range {
            integer: false,
            min: 0.0,
            max: 1.0,
            step: Some(0.05),
            unit: None,
        }
    );
    assert_eq!(
        built.extension.options[2].kind,
        OptionType::Range {
            integer: false,
            min: 0.0,
            max: 10.0,
            step: None,
            unit: None,
        }
    );
    let OptionType::List { fields, .. } = &built.extension.options[3].kind else {
        panic!("expected list option");
    };
    assert_eq!(
        fields[0].kind,
        ListFieldKind::Range {
            integer: true,
            min: 0.0,
            max: 1000.0,
            step: Some(50.0),
            unit: Some("ms".into()),
        }
    );
    assert_eq!(
        fields[1].kind,
        ListFieldKind::Number {
            integer: true,
            min: Some(0.0),
            max: Some(10.0),
            step: None,
            unit: Some("次".into()),
        }
    );
}

#[test]
fn string_tokens_parse_for_top_level_and_list_fields() {
    let built = build(json!({
        "name": "Tokens",
        "options": [
            {
                "identifier": "prompt",
                "type": "string",
                "multiline": true,
                "tokens": [
                    "{{text}}",
                    {
                        "token": "{{date}}",
                        "label": { "en": "Date", "zh": "当前日期" },
                        "hint": "2026-12-19",
                        "group": { "en": "Time", "zh": "时间" }
                    }
                ]
            },
            {
                "identifier": "snippets",
                "type": "list",
                "fields": [{
                    "identifier": "content",
                    "type": "string",
                    "multiline": true,
                    "tokens": [
                        { "token": "{{clipboard:trim}}", "label": "剪贴板（去首尾空白）" }
                    ]
                }]
            }
        ],
        "actions": [{ "title": "Go", "javascript": "return mioclip.options.prompt;" }]
    }));
    assert!(built.warnings.is_empty());
    let OptionType::String { tokens, .. } = &built.extension.options[0].kind else {
        panic!("expected string option");
    };
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0].token, "{{text}}");
    assert_eq!(tokens[0].label, "{{text}}");
    assert_eq!(tokens[1].token, "{{date}}");
    assert_eq!(tokens[1].hint.as_deref(), Some("2026-12-19"));
    assert!(tokens[1].group.is_some());

    let OptionType::List { fields, .. } = &built.extension.options[1].kind else {
        panic!("expected list option");
    };
    let ListFieldKind::String { tokens, .. } = &fields[0].kind else {
        panic!("expected string sub-field");
    };
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0].token, "{{clipboard:trim}}");
    assert_eq!(tokens[0].label, "剪贴板（去首尾空白）");
}

#[test]
fn parses_top_level_and_nested_submenus_with_separators_and_depth_guard() {
    let built = build(json!({
        "name": "Format Menu",
        "icon": "text:F",
        "submenu": [
            { "title": "Bold", "key combo": "ctrl b" },
            { "separator": true },
            {
                "title": "More",
                "submenu": [
                    { "title": "Italic", "key combo": "ctrl i" }
                ]
            }
        ]
    }));
    assert_eq!(built.extension.actions.len(), 1);
    assert_eq!(
        built.extension.actions[0].title.as_deref(),
        Some("Format Menu")
    );
    assert_eq!(built.extension.actions[0].icon.as_deref(), Some("text:F"));
    let ActionKind::Submenu { items } = &built.extension.actions[0].kind else {
        panic!("expected submenu action");
    };
    assert_eq!(items.len(), 3);
    assert!(matches!(items[1].kind, ActionKind::Separator));
    assert!(matches!(items[2].kind, ActionKind::Submenu { .. }));

    // Exceeding MAX_SUBMENU_DEPTH emits a warning and skips deep submenu cleanly.
    let deep = Extension::from_value(&json!({
        "name": "Too Deep",
        "submenu": [{ "title": "L1", "submenu": [{ "title": "L2", "submenu": [{ "title": "L3", "submenu": [{ "title": "L4", "submenu": [{ "title": "L5", "url": "https://x.com" }] }] }] }] }]
    }));
    assert!(matches!(deep, Err(ModelError::NoActions)));
}

#[test]
fn mioclip_version_gates_app_version_while_popclip_version_is_ignored() {
    let gated = build(json!({
        "name": "Submenu Ext",
        "mioclip version": "0.2.0",
        "url": "https://example.com/***"
    }));
    assert_eq!(
        gated.extension.min_mioclip_version.as_deref(),
        Some("0.2.0")
    );
    assert_eq!(
        gated.extension.required_app_upgrade("0.1.6").as_deref(),
        Some("0.2.0")
    );
    assert_eq!(gated.extension.required_app_upgrade("0.2.0"), None);
    assert_eq!(gated.extension.required_app_upgrade("0.3.0"), None);

    let unquoted_num = build(json!({
        "name": "Numeric Min Version",
        "mioclip version": 0.2,
        "url": "https://example.com/***"
    }));
    assert_eq!(
        unquoted_num.extension.min_mioclip_version.as_deref(),
        Some("0.2")
    );
    assert_eq!(
        unquoted_num
            .extension
            .required_app_upgrade("0.1.6")
            .as_deref(),
        Some("0.2.0")
    );
    assert_eq!(unquoted_num.extension.required_app_upgrade("0.2.0"), None);

    let popclip_only = build(json!({
        "name": "PopClip Imported",
        "popclip version": 6159,
        "url": "https://example.com/***"
    }));
    assert_eq!(popclip_only.extension.min_mioclip_version, None);
    assert_eq!(popclip_only.extension.required_app_upgrade("0.1.6"), None);
}

#[test]
fn pure_submenu_without_requirements_defaults_to_empty() {
    let open = build(json!({
        "name": "Snippets",
        "submenu": [
            { "title": "Hi", "command": "paste", "requirements": ["paste"] }
        ]
    }));
    assert!(open.extension.actions[0].requirements.is_empty());

    let gated = build(json!({
        "name": "TextMenu",
        "requirements": ["text"],
        "submenu": [
            { "title": "Copy", "command": "copy" }
        ]
    }));
    assert_eq!(
        gated.extension.actions[0].requirements,
        Requirements::default_text()
    );
}

#[test]
fn parses_option_and_action_platforms_and_gates_extension() {
    let (current_os, other_os, other_label) = if cfg!(target_os = "windows") {
        ("windows", "macos", "macOS")
    } else if cfg!(target_os = "linux") {
        ("linux", "macos", "macOS")
    } else {
        ("macos", "windows", "Windows")
    };

    assert_eq!(crate::key::normalize("platform"), "platforms");

    let ext = build(json!({
        "name": "Cross Platform",
        "options": [
            { "identifier": "shared", "type": "string" },
            { "identifier": "cur_path", "type": "path", "platforms": [current_os] },
            { "identifier": "other_path", "type": "path", "platforms": [other_os] }
        ],
        "actions": [
            { "title": "Cur", "url": "https://a.example", "platforms": [current_os] },
            { "title": "Other", "url": "https://b.example", "platforms": [other_os] }
        ]
    }))
    .extension;

    assert!(ext.is_supported_on_current_os());
    assert_eq!(ext.unsupported_platform_message(), None);
    assert!(ext.options[0].platforms.is_empty());
    assert!(ext.options[0].is_supported_on_current_os());
    assert_eq!(ext.options[1].platforms.len(), 1);
    assert!(ext.options[1].is_supported_on_current_os());
    assert!(!ext.options[2].is_supported_on_current_os());
    assert_eq!(ext.actions[0].platforms.len(), 1);
    assert!(ext.actions[0].is_supported_on_current_os());
    assert!(!ext.actions[1].is_supported_on_current_os());

    let top_gated = build(json!({
        "name": "Top Gated",
        "platforms": [other_os],
        "url": "https://b.example"
    }))
    .extension;
    assert!(!top_gated.is_supported_on_current_os());
    assert_eq!(
        top_gated.unsupported_platform_message().as_deref(),
        Some(format!("仅支持 {other_label} 平台 / Supported on {other_label} only").as_str())
    );

    let all_actions_gated = build(json!({
        "name": "All Actions Gated",
        "actions": [
            { "title": "Other", "url": "https://b.example", "platforms": [other_os] },
            {
                "title": "Other Menu",
                "submenu": [
                    { "title": "Child", "url": "https://c.example", "platforms": [other_os] }
                ]
            }
        ]
    }))
    .extension;
    assert!(!all_actions_gated.is_supported_on_current_os());
    assert_eq!(
        all_actions_gated.unsupported_platform_message().as_deref(),
        Some(format!("仅支持 {other_label} 平台 / Supported on {other_label} only").as_str())
    );
}

#[test]
fn settings_ui_manifest_flag_defaults_false_and_parses_true() {
    let default_ext = build(json!({
        "name": "No Settings UI",
        "url": "https://a.example"
    }))
    .extension;
    assert!(!default_ext.settings_ui);

    let enabled_ext = build(json!({
        "name": "With Settings UI",
        "settingsUI": true,
        "module": "main.js"
    }))
    .extension;
    assert!(enabled_ext.settings_ui);

    let spaced_ext = build(json!({
        "name": "With Spaced Flag",
        "settings ui": true,
        "module": "main.js"
    }))
    .extension;
    assert!(spaced_ext.settings_ui);
}
