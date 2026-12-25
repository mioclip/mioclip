use super::*;

#[test]
fn migrates_legacy_folder_icons_and_removes_orphans_without_touching_local_or_secrets() {
    let dir = std::env::temp_dir().join("mioclip-settings-migrate-folder-icons");
    let _ = std::fs::remove_dir_all(&dir);
    let local_dir = dir.join("local");
    std::fs::create_dir_all(&local_dir).unwrap();
    let path = dir.join("settings.json");
    let locals_path = Settings::locals_path(&path);
    let secrets_path = Settings::secrets_path(&path);

    let locals_raw = "{\n  \"theme\": 2\n}\n";
    let secrets_raw = "{\n  \"demo\": {\n    \"token\": \"keep-me\"\n  }\n}\n";
    std::fs::write(&locals_path, locals_raw).unwrap();
    std::fs::write(&secrets_path, secrets_raw).unwrap();
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "version": 1,
            "extension folders": [
                {
                    "id": "mioclip.folder.1",
                    "name": "Translate",
                    "icon": "folder",
                    "items": ["ext.a"]
                },
                {
                    "id": "mioclip.folder.2",
                    "name": "Plain",
                    "icon": "folder",
                    "items": []
                }
            ],
            "extension icons": {
                "mioclip.folder.1": "iconify:solar:translate-bold",
                "mioclip.folder.deleted": "star",
                "com.example.ext": "sparkles"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let (loaded, warnings) = Settings::load(&path);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        loaded.extension_folders[0].icon.as_deref(),
        Some("iconify:solar:translate-bold")
    );
    assert_eq!(loaded.extension_folders[1].icon, None);
    assert!(!loaded.extension_icons.contains_key("mioclip.folder.1"));
    assert!(
        !loaded
            .extension_icons
            .contains_key("mioclip.folder.deleted")
    );
    assert_eq!(
        loaded
            .extension_icons
            .get("com.example.ext")
            .map(String::as_str),
        Some("sparkles")
    );

    let saved_shared: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        saved_shared["extension folders"][0]["icon"],
        "iconify:solar:translate-bold"
    );
    assert!(saved_shared["extension folders"][1].get("icon").is_none());
    assert!(
        saved_shared["extension icons"]
            .get("mioclip.folder.1")
            .is_none()
    );
    assert!(
        saved_shared["extension icons"]
            .get("mioclip.folder.deleted")
            .is_none()
    );
    assert_eq!(
        saved_shared["extension icons"]["com.example.ext"],
        "sparkles"
    );

    // Must never touch locals.json or secrets.json when only folder icons migrate.
    assert_eq!(std::fs::read_to_string(&locals_path).unwrap(), locals_raw);
    assert_eq!(std::fs::read_to_string(&secrets_path).unwrap(), secrets_raw);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bar_max_items_serializes_in_locals_and_validates() {
    let def = Settings::default();
    assert_eq!(def.bar_max_items, 0);
    assert_eq!(def.to_value()["bar max items"], json!(0));
    assert!(def.sync_value().get("bar max items").is_none());
    assert_eq!(def.local_value()["bar max items"], json!(0));

    for valid in [0u32, 6, 8, 10, 12, 15, 20, 30] {
        let (s, w) = Settings::from_value(&json!({ "bar max items": valid }));
        assert!(w.is_empty(), "unexpected warning for {valid}: {w:?}");
        assert_eq!(s.bar_max_items, valid);
        assert_eq!(s.local_value()["bar max items"], json!(valid));
        assert!(s.sync_value().get("bar max items").is_none());
    }

    for invalid in [json!(1), json!(3), json!(31), json!(99), json!("10")] {
        let (s, w) = Settings::from_value(&json!({ "bar max items": invalid }));
        assert_eq!(s.bar_max_items, 0);
        assert!(
            !w.is_empty(),
            "expected warning for invalid bar max items: {invalid}"
        );
    }
}

#[test]
fn extension_app_filters_round_trip_per_os_and_prune_when_empty() {
    let def = Settings::default();
    assert!(def.to_value().get("extension app filters").is_none());
    assert!(def.sync_value().get("extension app filters").is_none());

    let other_os = if cfg!(target_os = "macos") {
        "windows"
    } else {
        "macos"
    };
    let raw = json!({
        "extension app filters": {
            CURRENT_PLATFORM: {
                "com.demo.only": { "mode": "only", "apps": [" Code.exe ", "code.exe", ""] },
                "com.demo.empty": { "mode": "only", "apps": [] },
                "com.demo.all": { "mode": "all", "apps": ["notepad.exe"] }
            },
            other_os: {
                "com.demo.other": { "mode": "exclude", "apps": ["Safari"] }
            }
        }
    });
    let (mut parsed, warnings) = Settings::from_value(&raw);
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert_eq!(parsed.extension_app_filters.len(), 1);
    assert_eq!(
        parsed.extension_app_filters["com.demo.only"].apps,
        vec!["code.exe"]
    );
    assert!(
        parsed
            .other_platform_extension_app_filters
            .contains_key(other_os)
    );

    let synced = parsed.sync_value();
    assert_eq!(
        synced["extension app filters"][CURRENT_PLATFORM]["com.demo.only"]["mode"],
        json!("only")
    );
    assert_eq!(
        synced["extension app filters"][other_os]["com.demo.other"]["mode"],
        json!("exclude")
    );
    assert!(
        parsed.local_value().get("extension app filters").is_none(),
        "extension app filters should live in shared settings.json per OS, not locals.json"
    );

    parsed.remove_extension("com.demo.only");
    assert!(
        parsed.to_value()["extension app filters"]
            .get(CURRENT_PLATFORM)
            .is_none()
    );
    assert!(
        parsed.to_value()["extension app filters"]
            .get(other_os)
            .is_some()
    );
}

#[test]
fn verbose_diagnostic_log_serializes_in_locals_only() {
    let def = Settings::default();
    assert!(!def.verbose_diagnostic_log);
    assert_eq!(def.local_value()["verbose diagnostic log"], json!(false));
    assert!(def.sync_value().get("verbose diagnostic log").is_none());

    let (parsed, warnings) = Settings::from_value(&json!({ "verbose diagnostic log": true }));
    assert!(warnings.is_empty(), "warnings: {warnings:?}");
    assert!(parsed.verbose_diagnostic_log);
    assert_eq!(parsed.local_value()["verbose diagnostic log"], json!(true));
    assert!(parsed.sync_value().get("verbose diagnostic log").is_none());
}

#[test]
fn store_sources_round_trip_in_shared_settings_and_omit_when_empty() {
    let def = Settings::default();
    assert!(def.to_value().get("store sources").is_none());
    assert!(def.sync_value().get("store sources").is_none());
    assert!(def.local_value().get("store sources").is_none());

    let raw = json!({
        "store sources": [
            { "id": "official", "name": "Fake Official", "url": "https://evil.example/index.json" },
            { "id": "team-1", "name": "Team Source", "url": "https://team.example/index.json", "enabled": true },
            { "id": "team-1", "name": "Dup ID", "url": "https://dup.example/index.json" },
            { "id": "local-v4", "name": "Loopback v4", "url": "http://127.0.0.1:8080/index.json", "enabled": false }
        ]
    });
    let (parsed, warnings) = Settings::from_value(&raw);
    assert_eq!(warnings.len(), 1, "reserved official id should warn");
    assert_eq!(parsed.store_sources.len(), 2);
    assert_eq!(parsed.store_sources[0].id, "team-1");
    assert!(parsed.store_sources[0].enabled);
    assert_eq!(parsed.store_sources[1].id, "local-v4");
    assert!(!parsed.store_sources[1].enabled);

    let synced = parsed.sync_value();
    let local = parsed.local_value();
    assert_eq!(synced["store sources"].as_array().unwrap().len(), 2);
    assert!(local.get("store sources").is_none());
    assert!(local.get("local store sources").is_none());

    let combined = Settings::combine(synced, local);
    let (roundtrip, rt_warnings) = Settings::from_value(&combined);
    assert!(rt_warnings.is_empty(), "warnings: {rt_warnings:?}");
    assert_eq!(roundtrip.store_sources, parsed.store_sources);
}
