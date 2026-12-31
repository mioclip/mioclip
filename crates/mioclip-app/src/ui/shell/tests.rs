use super::*;

#[test]
fn parse_toolbar_event_handles_empty_and_hide() {
    assert_eq!(parse_toolbar_event(""), ToolbarEvent::Empty);
    assert_eq!(parse_toolbar_event("   \n"), ToolbarEvent::Empty);
    assert_eq!(parse_toolbar_event("not json"), ToolbarEvent::Empty);
    assert_eq!(parse_toolbar_event("hide"), ToolbarEvent::Hide);
    assert_eq!(parse_toolbar_event("null"), ToolbarEvent::Hide);
    assert_eq!(parse_toolbar_event("\"hide\""), ToolbarEvent::Hide);
}

#[test]
fn parse_toolbar_event_parses_show_payload_and_frame() {
    let raw = r#"{"x":320.0,"y":180.0,"place":"above","rev":7,"labels":[{"title":"Copy","icon":"copy","separator":false}]}"#;
    let ToolbarEvent::Show(state) = parse_toolbar_event(raw) else {
        panic!("expected ToolbarEvent::Show");
    };
    assert_eq!(state.x, 320.0);
    assert_eq!(state.y, 180.0);
    assert_eq!(state.rev, 7);
    assert_eq!(state.place, BarPlace::Above);
    assert_eq!(state.labels.len(), 1);
    assert_eq!(state.labels[0].title, "Copy");

    let (win_x, win_y, total_w, total_h) = selection_bar_frame(&state);
    assert!(total_w >= CONFIRM_PILL_MIN_WIDTH + BAR_PAD_X * 2.0);
    assert_eq!(
        total_h,
        crate::ui::action_bar::BAR_HEIGHT + BAR_PAD_TOP + BAR_PAD_BOTTOM
    );
    assert_eq!(win_x, (320.0 - f64::from(total_w) / 2.0).round() as f32);
    assert_eq!(win_y, (180.0 - f64::from(BAR_PAD_TOP)).round() as f32);
}

#[test]
fn parse_toolbar_event_parses_result_payload() {
    let raw = r#"{"kind":"result","x":300.0,"y":120.0,"place":"above","rev":9,"text":"wén běn","ok":true,"pastable":false}"#;
    let ToolbarEvent::Result(res) = parse_toolbar_event(raw) else {
        panic!("expected ToolbarEvent::Result");
    };
    assert_eq!(res.rev, 9);
    assert_eq!(res.text, "wén běn");
    assert!(res.ok);
    assert_eq!(res.place, BarPlace::Above);
}

#[test]
fn parse_toolbar_event_handles_install_snippet_and_centers_large_type() {
    let raw_snip =
        r##"{"kind":"installSnippet","snippet":"# popclip\nname: X\nurl: https://a.com"}"##;
    let ToolbarEvent::InstallSnippet(snip) = parse_toolbar_event(raw_snip) else {
        panic!("expected InstallSnippet");
    };
    assert!(snip.contains("name: X"));

    let raw_large = r#"{"kind":"result","x":100.0,"y":100.0,"place":"below","rev":11,"text":"408","ok":true,"pastable":false,"large":true,"preview":true,"workArea":[0.0,0.0,1920.0,1080.0]}"#;
    let ToolbarEvent::Result(res) = parse_toolbar_event(raw_large) else {
        panic!("expected Result");
    };
    assert!(res.large);
    assert!(res.preview);
    assert_eq!(res.work_area, Some([0.0, 0.0, 1920.0, 1080.0]));

    let (wx, wy, tw, th) = result_bubble_frame(&res);
    assert_eq!((wx + tw / 2.0).round(), 960.0);
    assert_eq!((wy + th / 2.0).round(), 540.0);

    let raw_settings = r#"{"kind":"open-settings","extensionId":"com.demo.ext"}"#;
    assert_eq!(
        parse_toolbar_event(raw_settings),
        ToolbarEvent::OpenSettings("com.demo.ext".into())
    );
}

#[test]
fn clamp_bubble_origin_keeps_window_inside_work_area() {
    let wa = Some([0.0, 0.0, 1920.0, 1080.0]);
    let (ix, iy) = clamp_bubble_origin(400.0 - BAR_PAD_X, 300.0 - BAR_PAD_TOP, 440.0, 320.0, wa);
    assert_eq!((ix + BAR_PAD_X).round(), 400.0);
    assert_eq!((iy + BAR_PAD_TOP).round(), 300.0);

    let (ox, oy) = clamp_bubble_origin(5000.0, -500.0, 440.0, 320.0, wa);
    assert!(ox + 440.0 - BAR_PAD_X <= 1920.0);
    assert!(oy + BAR_PAD_TOP >= 0.0);
}

#[test]
fn parse_toolbar_event_deserializes_ui_doc_field() {
    let raw = serde_json::json!({
        "kind": "result",
        "x": 320.0,
        "y": 240.0,
        "rev": 7,
        "place": "below",
        "text": "",
        "ok": true,
        "preview": true,
        "uiDoc": {
            "title": "Clipboard History",
            "width": 500.0,
            "maxHeight": 620.0,
            "blocks": []
        }
    })
    .to_string();
    let ToolbarEvent::Result(res) = parse_toolbar_event(&raw) else {
        panic!("expected ToolbarEvent::Result");
    };
    let doc = res.ui_doc.expect("uiDoc should deserialize");
    assert_eq!(doc.title.as_deref(), Some("Clipboard History"));
    assert_eq!(doc.width, Some(500.0));
    assert_eq!(doc.max_height, Some(620.0));

    let raw_legacy = serde_json::json!({
        "kind": "result",
        "x": 100.0,
        "y": 100.0,
        "rev": 8,
        "text": "",
        "ok": true,
        "card": {
            "title": "Legacy",
            "blocks": []
        }
    })
    .to_string();
    let ToolbarEvent::Result(res_legacy) = parse_toolbar_event(&raw_legacy) else {
        panic!("expected ToolbarEvent::Result for legacy card alias");
    };
    assert_eq!(
        res_legacy.ui_doc.and_then(|d| d.title).as_deref(),
        Some("Legacy")
    );
}

#[test]
fn result_bubble_frame_clamps_resizable_panel_on_negative_x_secondary_monitor() {
    let wa = [-2048.0, 0.0, 0.0, 1104.0];
    let state = ResultBubbleState {
        x: -20.0,
        y: 1090.0,
        rev: 1,
        place: BarPlace::Below,
        text: String::new(),
        ok: true,
        pastable: false,
        large: false,
        preview: true,
        image_svg: None,
        image_data_uri: None,
        image_file_path: None,
        image_size: None,
        bubble_id: 1,
        window: mioclip_exec::BubbleWindowOpts {
            resizable: Some(true),
            min_width: Some(420),
            min_height: Some(420),
            ..Default::default()
        },
        ui_doc: Some(mioclip_exec::ui::UiDoc {
            width: Some(500.0),
            max_height: Some(620.0),
            ..Default::default()
        }),
        work_area: Some(wa),
    };
    let (wx, wy, tw, th) = result_bubble_frame_scaled_for(&state, 1, 1.0, true);
    let visible_left = wx + BAR_PAD_X;
    let visible_right = wx + tw - BAR_PAD_X;
    let visible_top = wy + BAR_PAD_TOP;
    let visible_bottom = wy + th - BAR_PAD_BOTTOM;
    assert!(
        visible_left >= wa[0],
        "left {visible_left} < work_left {}",
        wa[0]
    );
    assert!(
        visible_right <= wa[2],
        "right {visible_right} > work_right {}",
        wa[2]
    );
    assert!(
        visible_top >= wa[1],
        "top {visible_top} < work_top {}",
        wa[1]
    );
    assert!(
        visible_bottom <= wa[3],
        "bottom {visible_bottom} > work_bottom {}",
        wa[3]
    );
}

#[test]
fn build_nsh_file_dialog_maps_options_and_omits_folder_filters() {
    use mioclip_exec::dialog::{DialogFileFilter, FileDialogKind, FileDialogRequest};

    let save_req = FileDialogRequest {
        kind: FileDialogKind::SaveFile,
        title: Some("Export".into()),
        button_label: Some("Save".into()),
        directory: Some("C:\\tmp".into()),
        file_name: Some("report.md".into()),
        filters: vec![DialogFileFilter {
            name: "Markdown".into(),
            extensions: vec!["md".into(), "markdown".into()],
        }],
        multiple: false,
    };
    let save_dlg = super::build_nsh_file_dialog(&save_req);
    assert_eq!(save_dlg.title.as_deref(), Some("Export"));
    assert_eq!(save_dlg.button_label.as_deref(), Some("Save"));
    assert_eq!(
        save_dlg.directory.as_deref(),
        Some(std::path::Path::new("C:\\tmp"))
    );
    assert_eq!(save_dlg.file_name.as_deref(), Some("report.md"));
    assert_eq!(save_dlg.filters.len(), 1);
    assert_eq!(save_dlg.filters[0].extensions, ["md", "markdown"]);

    let folder_req = FileDialogRequest {
        kind: FileDialogKind::OpenFolder,
        title: Some("Pick Dir".into()),
        button_label: None,
        directory: None,
        file_name: Some("ignored.txt".into()),
        filters: vec![DialogFileFilter {
            name: "Images".into(),
            extensions: vec!["png".into()],
        }],
        multiple: false,
    };
    let folder_dlg = super::build_nsh_file_dialog(&folder_req);
    assert_eq!(folder_dlg.title.as_deref(), Some("Pick Dir"));
    assert_eq!(folder_dlg.file_name, None);
    assert!(folder_dlg.filters.is_empty());
}

#[test]
fn parse_toolbar_event_parses_pill_loading_and_confirm() {
    let loading_raw = r#"{"kind":"pill","x":400.0,"y":250.0,"place":"below","rev":12,"text":"正在识别…","loading":true,"workArea":[0.0,0.0,1920.0,1080.0]}"#;
    let ToolbarEvent::Pill(pill) = parse_toolbar_event(loading_raw) else {
        panic!("expected ToolbarEvent::Pill");
    };
    assert_eq!(pill.rev, 12);
    assert_eq!(pill.text, "正在识别…");
    assert!(pill.loading);
    assert_eq!(pill.duration_ms, None);
    assert_eq!(pill.work_area, Some([0.0, 0.0, 1920.0, 1080.0]));

    let confirm_raw = r#"{"kind":"pill","x":410.0,"y":260.0,"place":"above","rev":13,"text":"已复制","loading":false,"durationMs":1600}"#;
    let ToolbarEvent::Pill(pill_done) = parse_toolbar_event(confirm_raw) else {
        panic!("expected ToolbarEvent::Pill");
    };
    assert_eq!(pill_done.rev, 13);
    assert_eq!(pill_done.text, "已复制");
    assert!(!pill_done.loading);
    assert_eq!(pill_done.place, BarPlace::Above);
    assert_eq!(pill_done.duration_ms, Some(1600));
    assert_eq!(
        parse_toolbar_event(r#"{"kind":"pill","text":"   "}"#),
        ToolbarEvent::Empty
    );
}

#[test]
fn resolve_startup_presentation_covers_all_silent_modes_and_onboarding() {
    use super::{StartupPresentation, resolve_startup_presentation};

    assert_eq!(
        resolve_startup_presentation(false, false, 0, false),
        StartupPresentation {
            open_main: true,
            open_onboarding: false,
            show_boot_hud: false,
            pending_silent_mode_after_onboarding: 0,
        }
    );
    assert_eq!(
        resolve_startup_presentation(false, false, 1, false),
        StartupPresentation {
            open_main: false,
            open_onboarding: false,
            show_boot_hud: true,
            pending_silent_mode_after_onboarding: 0,
        }
    );
    assert_eq!(
        resolve_startup_presentation(false, false, 2, false),
        StartupPresentation {
            open_main: false,
            open_onboarding: false,
            show_boot_hud: false,
            pending_silent_mode_after_onboarding: 0,
        }
    );
    assert_eq!(
        resolve_startup_presentation(false, false, 0, true),
        StartupPresentation {
            open_main: false,
            open_onboarding: true,
            show_boot_hud: false,
            pending_silent_mode_after_onboarding: 0,
        }
    );
    assert_eq!(
        resolve_startup_presentation(false, false, 1, true),
        StartupPresentation {
            open_main: false,
            open_onboarding: true,
            show_boot_hud: false,
            pending_silent_mode_after_onboarding: 1,
        }
    );
    assert_eq!(
        resolve_startup_presentation(false, false, 2, true),
        StartupPresentation {
            open_main: false,
            open_onboarding: true,
            show_boot_hud: false,
            pending_silent_mode_after_onboarding: 2,
        }
    );
    assert_eq!(
        resolve_startup_presentation(false, true, 2, false),
        StartupPresentation {
            open_main: true,
            open_onboarding: false,
            show_boot_hud: false,
            pending_silent_mode_after_onboarding: 0,
        }
    );
    assert_eq!(
        resolve_startup_presentation(true, false, 2, false),
        StartupPresentation {
            open_main: true,
            open_onboarding: false,
            show_boot_hud: false,
            pending_silent_mode_after_onboarding: 0,
        }
    );
}
