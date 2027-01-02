use std::fs;

use crate::settings::Settings;
#[cfg(windows)]
use mioclip_core::AppCaptureMode;
#[cfg(windows)]
use mioclip_core::manifest::RuleSupportStatus;
use mioclip_core::manifest::{CURRENT_APP_VERSION, parse_and_validate_manifest};

use super::*;

#[test]
fn seed_official_manifest_parses_cleanly_with_zero_incompatibilities() {
    let dir = std::env::temp_dir().join("mioclip-subs-seed-test");
    let _ = fs::remove_dir_all(&dir);

    let mgr = SubscriptionManager::load_in(Some(dir.clone()));
    assert_eq!(mgr.records.len(), 1);
    assert_eq!(mgr.records[0].id, OFFICIAL_SUBSCRIPTION_ID);
    let manifest = &mgr.manifests[OFFICIAL_SUBSCRIPTION_ID];
    #[cfg(target_os = "linux")]
    {
        assert_eq!(manifest.version, "1.3.8");
        assert!(manifest.items.is_empty());
    }
    #[cfg(target_os = "macos")]
    {
        assert_eq!(manifest.version, "1.3.8");
        assert_eq!(manifest.items.len(), 9);
        assert!(manifest.items.iter().all(|i| i.status
            == mioclip_core::manifest::RuleSupportStatus::Supported
            && i.enabled));
    }
    #[cfg(windows)]
    {
        assert_eq!(manifest.items.len(), 14);
        assert!(
            manifest
                .items
                .iter()
                .all(|i| i.status == RuleSupportStatus::Supported && i.enabled)
        );

        let compiled = mgr.compile(&Settings::default());
        assert_eq!(compiled.active_rule_count(), 14);
        assert!(compiled.is_process_disabled("gameviewer.exe"));
        assert!(compiled.is_process_disabled("gameviewerserver.exe"));
        assert_eq!(
            compiled.resolve_process_mode("fork.exe"),
            Some(AppCaptureMode::PureUia)
        );
        assert!(
            compiled
                .resolve_capture_profile(
                    &mioclip_core::manifest::WindowSnapshot::from_process("fork.exe"),
                    None,
                    None,
                    None,
                    None,
                )
                .allow_deferred
        );
        assert_eq!(
            compiled.resolve_process_mode("excel.exe"),
            Some(AppCaptureMode::PureUia)
        );
        assert_eq!(
            compiled.resolve_process_mode("winword.exe"),
            Some(AppCaptureMode::PureUia)
        );
        assert_eq!(
            compiled.clipboard_policy_for_process("acrobat.exe"),
            (Some(135), true)
        );
        assert_eq!(
            compiled.clipboard_policy_for_process("herdr-app.exe"),
            (None, false)
        );
        let herdr_profile = compiled.resolve_capture_profile(
            &mioclip_core::manifest::WindowSnapshot::from_process("herdr-app.exe"),
            None,
            None,
            None,
            None,
        );
        assert_eq!(herdr_profile.auto_copy_ms, Some(700));
        let wt_profile = compiled.resolve_capture_profile(
            &mioclip_core::manifest::WindowSnapshot::from_process("windowsterminal.exe"),
            None,
            None,
            None,
            None,
        );
        assert_eq!(wt_profile.auto_copy_ms, Some(160));
        assert!(
            wt_profile
                .editable_cursors
                .contains(&mioclip_core::manifest::CursorKind::Custom)
        );
        assert!(!wt_profile.client_area_only);
        let wt_policy = compiled.action_policy_for_process("windowsterminal.exe");
        assert_eq!(
            wt_policy.copy_shortcut,
            mioclip_core::manifest::CopyShortcut::CtrlShiftC
        );
        assert_eq!(
            wt_policy.paste_shortcut,
            mioclip_core::manifest::PasteShortcut::CtrlV
        );
        let mintty_policy = compiled.action_policy_for_process("mintty.exe");
        assert_eq!(
            mintty_policy.copy_shortcut,
            mioclip_core::manifest::CopyShortcut::CtrlInsert
        );
        assert_eq!(
            mintty_policy.paste_shortcut,
            mioclip_core::manifest::PasteShortcut::ShiftInsert
        );
        let coodesker_progman = mioclip_core::manifest::WindowSnapshot {
            process: "explorer.exe".to_owned(),
            class_name: Some("Progman".to_owned()),
            root_class_name: Some("Progman".to_owned()),
            ..Default::default()
        };
        let coodesker_progman_profile =
            compiled.resolve_capture_profile(&coodesker_progman, None, None, None, None);
        assert_eq!(
            coodesker_progman_profile.editable,
            mioclip_core::manifest::EditablePolicy::ClientCursors
        );
        assert_eq!(
            coodesker_progman_profile.editable_cursors,
            vec![mioclip_core::manifest::CursorKind::Ibeam]
        );
        assert!(coodesker_progman_profile.suppress_non_ibeam);
        let coodesker_workerw = mioclip_core::manifest::WindowSnapshot {
            process: "explorer.exe".to_owned(),
            class_name: Some("WorkerW".to_owned()),
            root_class_name: Some("WorkerW".to_owned()),
            ..Default::default()
        };
        let coodesker_workerw_profile =
            compiled.resolve_capture_profile(&coodesker_workerw, None, None, None, None);
        assert_eq!(
            coodesker_workerw_profile.editable,
            mioclip_core::manifest::EditablePolicy::ClientCursors
        );
        assert_eq!(
            coodesker_workerw_profile.editable_cursors,
            vec![mioclip_core::manifest::CursorKind::Ibeam]
        );
        assert!(coodesker_workerw_profile.suppress_non_ibeam);
        let explorer_list = mioclip_core::manifest::WindowSnapshot {
            process: "explorer.exe".to_owned(),
            class_name: Some("CabinetWClass".to_owned()),
            root_class_name: Some("CabinetWClass".to_owned()),
            ..Default::default()
        };
        let explorer_profile =
            compiled.resolve_capture_profile(&explorer_list, None, None, None, None);
        assert_eq!(
            explorer_profile.editable,
            mioclip_core::manifest::EditablePolicy::Win32EditOnly
        );
        assert!(explorer_profile.suppress_non_ibeam);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn seed_official_manifest_macos_rules_compile_and_match() {
    use mioclip_core::AppCaptureMode;
    use mioclip_core::manifest::{
        CompiledRules, EditablePolicy, RulePlatform, RuleSupportStatus, WindowSnapshot,
        parse_and_validate_manifest_for_platform,
    };

    let parsed = parse_and_validate_manifest_for_platform(
        SEED_OFFICIAL_MANIFEST,
        CURRENT_APP_VERSION,
        RulePlatform::Macos,
    )
    .expect("seed_official.json should parse cleanly for macOS");
    assert_eq!(parsed.version, "1.3.8");
    assert_eq!(parsed.items.len(), 9);
    assert!(
        parsed
            .items
            .iter()
            .all(|i| i.status == RuleSupportStatus::Supported)
    );

    let compiled = CompiledRules::compile(&[], &[], &parsed.items);
    assert_eq!(compiled.active_rule_count(), 9);

    let finder = WindowSnapshot {
        process: "finder".to_owned(),
        class_name: Some("com.apple.finder".to_owned()),
        ..Default::default()
    };
    assert!(
        compiled
            .resolve_capture_profile(&finder, None, None, None, None)
            .suppress_non_ibeam
    );

    let terminal = WindowSnapshot {
        process: "terminal".to_owned(),
        class_name: Some("com.apple.terminal".to_owned()),
        ..Default::default()
    };
    let term_profile = compiled.resolve_capture_profile(&terminal, None, None, None, None);
    assert_eq!(term_profile.mode, Some(AppCaptureMode::Aggressive));
    assert_eq!(term_profile.editable, EditablePolicy::Always);
    assert_eq!(term_profile.paste_settle_ms, Some(60));

    let rustdesk = WindowSnapshot {
        process: "rustdesk".to_owned(),
        class_name: Some("com.carriez.rustdesk".to_owned()),
        ..Default::default()
    };
    assert_eq!(
        compiled
            .resolve_capture_profile(&rustdesk, None, None, None, None)
            .mode,
        Some(AppCaptureMode::Disabled)
    );

    let safari = WindowSnapshot {
        process: "safari".to_owned(),
        class_name: Some("com.apple.safari".to_owned()),
        ..Default::default()
    };
    assert!(
        compiled
            .resolve_capture_profile(&safari, None, None, None, None)
            .is_browser
    );

    let photos = WindowSnapshot {
        process: "photos".to_owned(),
        class_name: Some("com.apple.photos".to_owned()),
        ..Default::default()
    };
    assert_eq!(
        compiled
            .resolve_capture_profile(&photos, None, None, None, None)
            .editable,
        EditablePolicy::Never
    );

    let herdr = WindowSnapshot {
        process: "herdr".to_owned(),
        class_name: Some("dev.herdr.app".to_owned()),
        ..Default::default()
    };
    let herdr_profile = compiled.resolve_capture_profile(&herdr, None, None, None, None);
    assert_eq!(herdr_profile.mode, Some(AppCaptureMode::Aggressive));
    assert!(herdr_profile.uia_skip);
    assert_eq!(herdr_profile.auto_copy_ms, Some(700));
    assert!(!herdr_profile.allow_ctrl_c);
    assert!(!herdr_profile.allow_deferred);
    assert_eq!(herdr_profile.editable, EditablePolicy::ClientCursors);
    assert!(herdr_profile.client_area_only);
    assert_eq!(herdr_profile.client_insets.top, 40);
    assert_eq!(herdr_profile.paste_settle_ms, Some(60));

    let uuremote = WindowSnapshot {
        process: "uuremote".to_owned(),
        class_name: Some("com.netease.uuremote".to_owned()),
        ..Default::default()
    };
    assert_eq!(
        compiled
            .resolve_capture_profile(&uuremote, None, None, None, None)
            .mode,
        Some(AppCaptureMode::Disabled)
    );

    let numbers = WindowSnapshot {
        process: "numbers".to_owned(),
        class_name: Some("com.apple.iwork.numbers".to_owned()),
        ..Default::default()
    };
    let numbers_profile = compiled.resolve_capture_profile(&numbers, None, None, None, None);
    assert!(numbers_profile.suppress_non_ibeam);
    assert_eq!(
        numbers_profile.prefer_place,
        mioclip_core::manifest::BarPlacePolicy::Below
    );
    assert_eq!(numbers_profile.editable, EditablePolicy::ClientCursors);
    assert!(numbers_profile.client_area_only);

    let vscode = WindowSnapshot {
        process: "electron".to_owned(),
        class_name: Some("com.microsoft.vscode".to_owned()),
        ..Default::default()
    };
    let vscode_profile = compiled.resolve_capture_profile(&vscode, None, None, None, None);
    assert_eq!(vscode_profile.editable, EditablePolicy::Always);
    assert_eq!(vscode_profile.client_insets.top, 40);

    let goland = WindowSnapshot {
        process: "goland".to_owned(),
        class_name: Some("com.jetbrains.goland".to_owned()),
        ..Default::default()
    };
    let goland_profile = compiled.resolve_capture_profile(&goland, None, None, None, None);
    assert_eq!(goland_profile.editable, EditablePolicy::Always);
    assert_eq!(goland_profile.client_insets.top, 40);

    let figma = WindowSnapshot {
        process: "figma".to_owned(),
        class_name: Some("com.figma.desktop".to_owned()),
        ..Default::default()
    };
    assert!(
        compiled
            .resolve_capture_profile(&figma, None, None, None, None)
            .suppress_non_ibeam
    );

    let pixelmator = WindowSnapshot {
        process: "pixelmator pro".to_owned(),
        class_name: Some("com.pixelmatorteam.pixelmator.x".to_owned()),
        ..Default::default()
    };
    assert!(
        compiled
            .resolve_capture_profile(&pixelmator, None, None, None, None)
            .suppress_non_ibeam
    );

    let adobe_reader = WindowSnapshot {
        process: "adobe reader".to_owned(),
        class_name: Some("com.adobe.reader".to_owned()),
        ..Default::default()
    };
    assert!(
        !compiled
            .resolve_capture_profile(&adobe_reader, None, None, None, None)
            .suppress_non_ibeam
    );
}

#[test]
fn startup_sync_bypasses_ttl_while_focus_sync_respects_ttl() {
    let dir = std::env::temp_dir().join("mioclip-subs-startup-sync-test");
    let _ = fs::remove_dir_all(&dir);

    let mut mgr = SubscriptionManager::load_in(Some(dir.clone()));
    mgr.records[0].last_synced_ms = Some(now_ms());
    assert!(mgr.sync_targets("", false).is_empty());
    assert_eq!(mgr.sync_targets("@startup", false).len(), 1);
    assert_eq!(mgr.sync_targets("", true).len(), 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn deleted_official_subscription_stays_deleted_across_reloads() {
    let dir = std::env::temp_dir().join("mioclip-subs-delete-test");
    let _ = fs::remove_dir_all(&dir);

    let mut mgr = SubscriptionManager::load_in(Some(dir.clone()));
    mgr.remove(OFFICIAL_SUBSCRIPTION_ID).unwrap();

    let reloaded = SubscriptionManager::load_in(Some(dir.clone()));
    assert!(reloaded.records.is_empty());
    assert_eq!(
        reloaded.compile(&Settings::default()).active_rule_count(),
        0
    );

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn toggle_rule_and_preserve_cache_on_upgrade_required_sync_error() {
    let dir = std::env::temp_dir().join("mioclip-subs-toggle-test");
    let _ = fs::remove_dir_all(&dir);

    let mut mgr = SubscriptionManager::load_in(Some(dir.clone()));
    mgr.set_rule_enabled(OFFICIAL_SUBSCRIPTION_ID, "herdr-terminal", false)
        .unwrap();
    let compiled = mgr.compile(&Settings::default());
    assert_eq!(compiled.active_rule_count(), 13);
    assert_eq!(
        compiled.clipboard_policy_for_process("herdr-app.exe"),
        (None, true)
    );

    mgr.apply_sync_updates(vec![SyncUpdate {
        id: OFFICIAL_SUBSCRIPTION_ID.into(),
        outcome: Err(RuleFetchError {
            code: "UPGRADE_REQUIRED",
            message: "Rule format v2 requires newer MioClip".into(),
        }),
    }]);

    let reloaded = SubscriptionManager::load_in(Some(dir.clone()));
    assert_eq!(
        reloaded.records[0].last_error_code.as_deref(),
        Some("UPGRADE_REQUIRED")
    );
    // Existing healthy cached rules continue working despite remote v2 error.
    assert_eq!(
        reloaded.compile(&Settings::default()).active_rule_count(),
        13
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn deep_link_and_candidate_mirror_order() {
    let url = normalize_subscription_input(
            "mioclip://subscribe-rules?url=https%3A%2F%2Fraw.githubusercontent.com%2Fmioclip%2Fmioclip-rules%2Fmain%2Frules%2Fofficial.json",
        )
        .unwrap();
    assert_eq!(url, OFFICIAL_RULES_URL);

    let mirror_order = candidate_urls(&url, "mirror");
    assert!(mirror_order[0].starts_with("https://gh-proxy.com/"));
    assert!(mirror_order[1].starts_with("https://gh-proxy.org/"));
    assert_eq!(mirror_order[2], OFFICIAL_RULES_URL);

    let official_order = candidate_urls(&url, "official");
    assert_eq!(official_order[0], OFFICIAL_RULES_URL);
    assert!(official_order[1].starts_with("https://gh-proxy.com/"));
}

#[test]
fn seed_upgrade_replaces_older_cached_official_and_blocks_remote_downgrade() {
    let dir = std::env::temp_dir().join("mioclip-subs-seed-upgrade-test");
    let _ = fs::remove_dir_all(&dir);
    let cache_dir = dir.join("local").join("rules_cache");
    fs::create_dir_all(&cache_dir).unwrap();

    let older_json = r#"{
  "schema": "mioclip.rules/v1",
  "id": "mioclip-official",
  "name": { "zh": "MioClip 官方规则集", "en": "MioClip Official Rules" },
  "version": "1.2.0",
  "rules": [
    {
      "id": "herdr-terminal",
      "name": { "zh": "Herdr", "en": "Herdr" },
      "kind": "adapter",
      "apiVersion": 1,
      "match": { "process": ["herdr-app.exe"] },
      "adapter": { "allowCtrlC": false }
    }
  ]
}"#;
    fs::write(
        cache_dir.join(format!("{OFFICIAL_SUBSCRIPTION_ID}.json")),
        older_json,
    )
    .unwrap();
    let index_json = serde_json::json!({
        "initialized": true,
        "subscriptions": [{
            "id": OFFICIAL_SUBSCRIPTION_ID,
            "url": OFFICIAL_RULES_URL,
            "enabled": true,
            "disabledRuleIds": ["herdr-terminal"],
            "etag": "\"old-etag\""
        }]
    });
    fs::write(
        dir.join("rule_subscriptions.json"),
        serde_json::to_vec_pretty(&index_json).unwrap(),
    )
    .unwrap();

    let mut mgr = SubscriptionManager::load_in(Some(dir.clone()));
    let manifest = &mgr.manifests[OFFICIAL_SUBSCRIPTION_ID];
    assert_eq!(manifest.version, "1.3.8");
    #[cfg(windows)]
    {
        assert!(manifest.items.iter().any(|i| i.id == "fork-git-client"));
        assert!(
            !manifest
                .items
                .iter()
                .find(|i| i.id == "herdr-terminal")
                .unwrap()
                .enabled
        );
    }
    assert!(mgr.records[0].etag.is_none());

    let older_remote = parse_and_validate_manifest(older_json, CURRENT_APP_VERSION).unwrap();
    mgr.apply_sync_updates(vec![SyncUpdate {
        id: OFFICIAL_SUBSCRIPTION_ID.into(),
        outcome: Ok(FetchOutcome::Updated {
            raw_json: older_json.into(),
            manifest: Box::new(older_remote),
            etag: Some("\"remote-old\"".into()),
        }),
    }]);

    let after = SubscriptionManager::load_in(Some(dir.clone()));
    assert_eq!(after.manifests[OFFICIAL_SUBSCRIPTION_ID].version, "1.3.8");
    #[cfg(windows)]
    assert!(
        after.manifests[OFFICIAL_SUBSCRIPTION_ID]
            .items
            .iter()
            .any(|i| i.id == "fork-git-client")
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_cache_ignores_etag_and_local_rules_live_in_rules_dir() {
    let dir = std::env::temp_dir().join("mioclip-subs-missing-cache-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    // 1. Online sub with fresh timestamp & etag but missing cache file -> must bypass TTL and omit etag
    let index_json = serde_json::json!({
        "initialized": true,
        "subscriptions": [
            {
                "id": "third-party",
                "url": "https://example.com/rules.json",
                "enabled": true,
                "disabledRuleIds": [],
                "etag": "\"stale-etag\"",
                "lastSyncedMs": 4_102_444_800_000u64
            },
            {
                "id": OFFICIAL_SUBSCRIPTION_ID,
                "url": OFFICIAL_RULES_URL,
                "enabled": true,
                "disabledRuleIds": ["image-viewers"]
            }
        ]
    });
    fs::write(
        dir.join("rule_subscriptions.json"),
        serde_json::to_vec_pretty(&index_json).unwrap(),
    )
    .unwrap();

    let mut mgr = SubscriptionManager::load_in(Some(dir.clone()));
    let targets = mgr.sync_targets("third-party", false);
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].0, "third-party");
    assert!(targets[0].2.is_none(), "missing cache must drop etag");

    // Missing official cache re-seeds while keeping disabled_rule_ids
    #[cfg(windows)]
    {
        let official = &mgr.manifests[OFFICIAL_SUBSCRIPTION_ID];
        assert!(
            !official
                .items
                .iter()
                .find(|i| i.id == "image-viewers")
                .unwrap()
                .enabled
        );
    }

    // 2. Local-imported pack (url: None) persists under rules/<id>.json, not local/rules_cache/
    let local_raw = r#"{
      "schema": "mioclip.rules/v1",
      "id": "my-local-pack",
      "name": "Local Pack",
      "version": "1.0.0",
      "rules": [
        { "id": "local-site", "name": "Site", "kind": "website", "patterns": ["local.example"] }
      ]
    }"#;
    let manifest = parse_and_validate_manifest(local_raw, CURRENT_APP_VERSION).unwrap();
    mgr.install_probe(
        PendingProbe {
            ticket: "t1".into(),
            raw_json: local_raw.into(),
            manifest,
            source_url: None,
            etag: None,
        },
        None,
    )
    .unwrap();
    assert!(dir.join("rules").join("my-local-pack.json").is_file());
    assert!(
        !dir.join("local")
            .join("rules_cache")
            .join("my-local-pack.json")
            .exists()
    );

    let _ = fs::remove_dir_all(&dir);
}
