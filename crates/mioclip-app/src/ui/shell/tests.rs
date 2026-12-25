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
