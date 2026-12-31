use super::parse_filter_extensions;

#[test]
fn parse_filter_extensions_handles_json_and_csv() {
    assert_eq!(parse_filter_extensions("[\"exe\"]"), vec!["exe"]);
    assert_eq!(
        parse_filter_extensions(".mioclipextz, zip"),
        vec!["mioclipextz", "zip"]
    );
    assert_eq!(
        parse_filter_extensions("[\".json\", \"*.miocliprules\"]"),
        vec!["json", "miocliprules"]
    );
}

#[test]
fn preview_resolve_offer_unwraps_single_enabled_submenu_child() {
    let mk_offers = |round: &str, square: &str| {
        let built = mioclip_ext::Extension::from_value(&serde_json::json!({
                "name": "Brackets",
                "identifier": "ext.brackets",
                "options": [
                    { "identifier": "round", "type": "boolean" },
                    { "identifier": "square", "type": "boolean" }
                ],
                "submenu": [
                    { "title": "(round)", "command": "copy", "requirements": ["text", "option-round=1"] },
                    { "title": "[square]", "command": "copy", "requirements": ["text", "option-square=1"] }
                ]
            }))
            .unwrap();
        let entry = mioclip_ext::registry::ExtensionEntry {
            path: std::path::PathBuf::from("Brackets.mioclipext"),
            identifier: Some("ext.brackets".into()),
            state: mioclip_ext::registry::ExtensionState::Enabled,
            warnings: Vec::new(),
            error: None,
            name: built.extension.name.clone(),
            action_count: built.extension.actions.len(),
            extension: Some(built.extension),
        };
        let mut stored = std::collections::HashMap::new();
        stored.insert(
            "ext.brackets".to_owned(),
            std::collections::HashMap::from([
                ("round".to_owned(), round.to_owned()),
                ("square".to_owned(), square.to_owned()),
            ]),
        );
        super::catalog::compose(&[entry], &std::collections::HashMap::new(), &stored)
    };

    let mut next_id = 1_u32;
    let one = super::preview_resolve_offers(&mk_offers("1", "0")[0], &mut next_id, 0);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].0.action.title, "(round)");
    assert!(one[0].1.is_empty());

    let two = super::preview_resolve_offers(&mk_offers("1", "1")[0], &mut next_id, 0);
    assert_eq!(two.len(), 1);
    assert_eq!(two[0].0.action.title, "Brackets");
    assert_eq!(two[0].1.len(), 2);

    let zero = super::preview_resolve_offers(&mk_offers("0", "0")[0], &mut next_id, 0);
    assert!(zero.is_empty());

    // With `submenu option: use_submenu` turned off -> flattens both items.
    let built_opt = mioclip_ext::Extension::from_value(&serde_json::json!({
        "name": "OptMenu",
        "identifier": "ext.optmenu",
        "options": [
            { "identifier": "use_submenu", "type": "boolean", "default value": false }
        ],
        "submenu option": "use_submenu",
        "submenu": [
            { "title": "A", "command": "copy" },
            { "title": "B", "command": "copy" }
        ]
    }))
    .unwrap();
    let entry_opt = mioclip_ext::registry::ExtensionEntry {
        path: std::path::PathBuf::from("OptMenu.mioclipext"),
        identifier: Some("ext.optmenu".into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: built_opt.extension.name.clone(),
        action_count: 1,
        extension: Some(built_opt.extension),
    };
    let flat = super::preview_resolve_offers(
        &super::catalog::compose(
            &[entry_opt],
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
        )[0],
        &mut next_id,
        0,
    );
    assert_eq!(flat.len(), 2);
    assert_eq!(flat[0].0.action.title, "A");
    assert_eq!(flat[1].0.action.title, "B");

    // With `auto unwrap: false` -> keeps 1 item wrapped inside the submenu.
    let built_lock = mioclip_ext::Extension::from_value(&serde_json::json!({
        "name": "Locked",
        "identifier": "ext.locked",
        "auto unwrap": false,
        "submenu": [
            { "title": "Only", "command": "copy" }
        ]
    }))
    .unwrap();
    let entry_lock = mioclip_ext::registry::ExtensionEntry {
        path: std::path::PathBuf::from("Locked.mioclipext"),
        identifier: Some("ext.locked".into()),
        state: mioclip_ext::registry::ExtensionState::Enabled,
        warnings: Vec::new(),
        error: None,
        name: built_lock.extension.name.clone(),
        action_count: 1,
        extension: Some(built_lock.extension),
    };
    let locked = super::preview_resolve_offers(
        &super::catalog::compose(
            &[entry_lock],
            &std::collections::HashMap::new(),
            &std::collections::HashMap::new(),
        )[0],
        &mut next_id,
        0,
    );
    assert_eq!(locked.len(), 1);
    assert_eq!(locked[0].0.action.title, "Locked");
    assert_eq!(locked[0].1.len(), 1);
}

#[test]
fn rasterizes_svg_and_png_data_uri_for_clipboard() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#FFFFFF"/><rect x="2" y="2" width="6" height="6" fill="#000000"/></svg>"##;
    let (rgba, w, h, png) =
        super::rasterize_image_for_clipboard(Some(svg), None, None, Some((220.0, 220.0)))
            .expect("svg rasterize");
    assert_eq!((w, h), (440, 440));
    assert_eq!(rgba.len(), 440 * 440 * 4);
    assert!(png.as_ref().is_some_and(|b| b.starts_with(b"\x89PNG")));
    let png_bytes = png.unwrap();

    use base64::Engine as _;
    let uri = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png_bytes)
    );
    let (rgba2, w2, h2, png2) =
        super::rasterize_image_for_clipboard(None, Some(&uri), None, None).expect("png decode");
    assert_eq!((w2, h2), (440, 440));
    assert_eq!(rgba2.len(), 440 * 440 * 4);
    assert!(png2.is_some());

    let dir = std::env::temp_dir().join(format!("mioclip_clip_img_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let png_path = dir.join("sample.png");
    std::fs::write(&png_path, &png_bytes).unwrap();
    let (_, wp, hp, png_from_file) =
        super::rasterize_image_for_clipboard(None, None, Some(&png_path.to_string_lossy()), None)
            .expect("png file decode");
    assert_eq!((wp, hp), (440, 440));
    assert_eq!(png_from_file.as_deref(), Some(png_bytes.as_slice()));

    let jpg_path = dir.join("sample.jpg");
    let rgb = image::RgbImage::from_pixel(4, 4, image::Rgb([10, 20, 30]));
    rgb.save_with_format(&jpg_path, image::ImageFormat::Jpeg)
        .unwrap();
    let (jpg_rgba, wj, hj, jpg_png) =
        super::rasterize_image_for_clipboard(None, None, Some(&jpg_path.to_string_lossy()), None)
            .expect("jpeg file decode and png re-encode");
    assert_eq!((wj, hj), (4, 4));
    assert_eq!(jpg_rgba.len(), 4 * 4 * 4);
    assert!(jpg_png.as_ref().is_some_and(|b| b.starts_with(b"\x89PNG")));

    let big_png_path = dir.join("too_big.png");
    let mut hdr = Vec::with_capacity(24);
    hdr.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    hdr.extend_from_slice(&13u32.to_be_bytes());
    hdr.extend_from_slice(b"IHDR");
    hdr.extend_from_slice(&4097u32.to_be_bytes());
    hdr.extend_from_slice(&16u32.to_be_bytes());
    std::fs::write(&big_png_path, &hdr).unwrap();
    assert!(
        super::rasterize_image_for_clipboard(
            None,
            None,
            Some(&big_png_path.to_string_lossy()),
            None,
        )
        .is_none()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn decodes_and_stages_gif_data_uri_for_clipboard() {
    use base64::Engine as _;
    let gif: &[u8] = &[
        b'G', b'I', b'F', b'8', b'9', b'a', 1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255, 0x2C,
        0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3B,
    ];
    let b64 = base64::engine::general_purpose::STANDARD.encode(gif);
    let gif_uri = format!("data:image/gif;base64,{b64}");
    assert_eq!(super::decode_gif_data_uri(&gif_uri).as_deref(), Some(gif));
    assert!(super::decode_gif_data_uri(&format!("data:image/png;base64,{b64}")).is_none());
    let bad_b64 = base64::engine::general_purpose::STANDARD.encode(b"not-a-gif");
    assert!(super::decode_gif_data_uri(&format!("data:image/gif;base64,{bad_b64}")).is_none());

    let path1 = super::stage_gif_for_clipboard(gif).expect("stage gif 1");
    let path2 = super::stage_gif_for_clipboard(gif).expect("stage gif 2");
    assert_eq!(path1, path2);
    assert_eq!(path1.extension().and_then(|s| s.to_str()), Some("gif"));
    assert_eq!(std::fs::read(&path1).expect("read staged gif"), gif);
    let _ = std::fs::remove_file(&path1);
}

#[test]
fn dismiss_cancels_active_stream_flag() {
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut slot = Some(std::sync::Arc::clone(&cancel));
    super::clear_and_cancel(&mut slot);
    assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
    assert!(slot.is_none());
}

#[cfg(windows)]
#[test]
#[ignore = "mutates live Windows clipboard"]
fn live_copy_image_async_jpeg_and_local_gif_clipboard_round_trip() {
    use super::AppBackend as _;
    use std::time::{Duration, Instant};

    struct ClipboardGuard(Option<String>);
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            if let Some(txt) = &self.0 {
                let _ = mioclip_core::capture::clipboard::write_text(txt);
            }
        }
    }

    fn inspect_clipboard() -> serde_json::Value {
        let script = r#"
Add-Type -AssemblyName System.Windows.Forms
$hasImg = [System.Windows.Forms.Clipboard]::ContainsImage()
$hasPng = [System.Windows.Forms.Clipboard]::ContainsData('PNG')
$w = 0; $h = 0
if ($hasImg) {
    $img = [System.Windows.Forms.Clipboard]::GetImage()
    if ($null -ne $img) {
        $w = $img.Width
        $h = $img.Height
        $img.Dispose()
    }
}
$files = @()
if ([System.Windows.Forms.Clipboard]::ContainsFileDropList()) {
    $files = @([System.Windows.Forms.Clipboard]::GetFileDropList() | ForEach-Object { [string]$_ })
}
@{ hasImg = $hasImg; hasPng = $hasPng; w = $w; h = $h; files = $files } | ConvertTo-Json -Compress
"#;
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Sta", "-Command", script])
            .output()
            .expect("run powershell clipboard probe");
        assert!(
            out.status.success(),
            "clipboard probe failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        serde_json::from_str(stdout.trim())
            .unwrap_or_else(|e| panic!("invalid probe json {stdout:?}: {e}"))
    }

    let _guard = ClipboardGuard(mioclip_core::capture::clipboard::read_text());
    let dir = std::env::temp_dir().join(format!("mioclip_live_clip_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let jpg_path = dir.join("test_2048x1536.jpg");
    let jpg_img = image::RgbImage::from_fn(2048, 1536, |x, y| {
        image::Rgb([((x * 2) & 0xFF) as u8, ((y * 3) & 0xFF) as u8, 160])
    });
    jpg_img
        .save_with_format(&jpg_path, image::ImageFormat::Jpeg)
        .expect("save test jpeg");
    let jpg_str = jpg_path.to_string_lossy().into_owned();

    let gif_path = dir.join("test_anim.gif");
    let gif_bytes: &[u8] = &[
        b'G', b'I', b'F', b'8', b'9', b'a', 16, 0, 16, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255, 0x2C,
        0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3B,
    ];
    std::fs::write(&gif_path, gif_bytes).expect("write test gif");
    let gif_str = gif_path.to_string_lossy().into_owned();

    let backend = super::LiveBackend;

    // 1. 2048x1536 local JPEG: async return must be fast (<50ms) and clipboard must receive CF_DIB + PNG
    let t0 = Instant::now();
    assert!(backend.copy_image(None, None, Some(&jpg_str), None));
    let sync_ms = t0.elapsed().as_secs_f64() * 1000.0;
    eprintln!("LIVE_CLIP_TEST jpg_sync_return_ms={sync_ms:.2}");
    assert!(
        sync_ms < 50.0,
        "copy_image blocked UI thread for {sync_ms:.2}ms"
    );

    let mut jpg_ok = false;
    while t0.elapsed() < Duration::from_secs(3) {
        let info = inspect_clipboard();
        if info["hasImg"] == true
            && info["hasPng"] == true
            && info["w"] == 2048
            && info["h"] == 1536
        {
            eprintln!(
                "LIVE_CLIP_TEST jpg_async_done_ms={:.2} info={info}",
                t0.elapsed().as_secs_f64() * 1000.0
            );
            jpg_ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    assert!(jpg_ok, "expected 2048x1536 JPEG + PNG on clipboard");

    // 2. Local GIF: async return <50ms, pure CF_HDROP referencing the exact original path
    let t1 = Instant::now();
    assert!(backend.copy_image(None, None, Some(&gif_str), None));
    let gif_sync_ms = t1.elapsed().as_secs_f64() * 1000.0;
    eprintln!("LIVE_CLIP_TEST gif_sync_return_ms={gif_sync_ms:.2}");
    assert!(
        gif_sync_ms < 50.0,
        "GIF copy_image blocked UI thread for {gif_sync_ms:.2}ms"
    );

    let expected_gif = std::path::Path::new(&gif_str)
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut gif_ok = false;
    while t1.elapsed() < Duration::from_secs(2) {
        let info = inspect_clipboard();
        let has_exact_file = info["files"].as_array().is_some_and(|arr| {
            arr.iter().any(|v| {
                v.as_str()
                    .is_some_and(|s| s.to_ascii_lowercase() == expected_gif)
            })
        });
        if has_exact_file && info["hasImg"] == false {
            eprintln!(
                "LIVE_CLIP_TEST gif_async_done_ms={:.2} info={info}",
                t1.elapsed().as_secs_f64() * 1000.0
            );
            gif_ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    assert!(
        gif_ok,
        "expected pure CF_HDROP referencing original local GIF path (no CF_DIB)"
    );

    // 3. Inline SVG (240x240): 2x rasterized to 480x480 image + PNG
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#FFFFFF"/><rect x="2" y="2" width="6" height="6" fill="#000000"/></svg>"##;
    let t2 = Instant::now();
    assert!(backend.copy_image(Some(svg), None, None, Some((240.0, 240.0))));
    let svg_sync_ms = t2.elapsed().as_secs_f64() * 1000.0;
    eprintln!("LIVE_CLIP_TEST svg_sync_return_ms={svg_sync_ms:.2}");
    assert!(
        svg_sync_ms < 50.0,
        "SVG copy_image blocked UI thread for {svg_sync_ms:.2}ms"
    );

    let mut svg_ok = false;
    while t2.elapsed() < Duration::from_secs(2) {
        let info = inspect_clipboard();
        if info["hasImg"] == true && info["hasPng"] == true && info["w"] == 480 && info["h"] == 480
        {
            eprintln!(
                "LIVE_CLIP_TEST svg_async_done_ms={:.2} info={info}",
                t2.elapsed().as_secs_f64() * 1000.0
            );
            svg_ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    assert!(svg_ok, "expected 480x480 rasterized SVG + PNG on clipboard");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn macos_choose_file_script_filters_safely() {
    assert_eq!(
        super::macos_choose_file_script(""),
        "POSIX path of (choose file)"
    );
    assert_eq!(
        super::macos_choose_file_script("exe"),
        "POSIX path of (choose file)"
    );
    assert_eq!(
        super::macos_choose_file_script("json,yaml,exe"),
        r#"POSIX path of (choose file of type {"json", "yaml"})"#
    );
    assert_eq!(
        super::macos_choose_file_script(r#"["png", "bad\"inject"]"#),
        r#"POSIX path of (choose file of type {"png"})"#
    );
    assert_eq!(
        super::macos_choose_file_script(r#"["app"]"#),
        r#"POSIX path of (choose file of type {"com.apple.application-bundle"} default location (POSIX file "/Applications"))"#
    );
}

pub(super) static MODEL_TEST_GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn dismiss_bar_keep_stream_preserves_cancel_and_queues_card_patches() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let _guard = MODEL_TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());

    let cancel = Arc::new(AtomicBool::new(false));
    let (prev_source, prev_cancel, prev_card_cancels, prev_event, prev_envs, prev_bytes) = {
        let mut m = super::MODEL.lock().unwrap();
        let prev = (
            m.source,
            m.active_cancel.take(),
            std::mem::take(&mut m.ui_cancels),
            std::mem::take(&mut m.event),
            std::mem::take(&mut m.pending_ui_envelopes),
            m.pending_ui_bytes,
        );
        m.pending_ui_bytes = 0;
        m.source = 12345;
        m.active_cancel = Some(Arc::clone(&cancel));
        m.event = "result-init".into();
        prev
    };

    let make_env = |seq: u64, id: &str, text: &str| mioclip_exec::ui::UiEnvelope {
        window_id: mioclip_exec::ui::WindowId(7),
        view_id: mioclip_exec::ui::ViewId(1),
        generation: 1,
        execution_id: mioclip_exec::ui::ExecutionId(1),
        sequence: seq,
        update: mioclip_exec::ui::UiUpdate::single_op(mioclip_exec::ui::UiOp::PatchNode {
            id: id.into(),
            patch: Box::new(mioclip_exec::ui::NodePropsPatch {
                text: Some(text.into()),
                ..Default::default()
            }),
        }),
        single_entry_ignore_missing: true,
    };
    assert!(super::deliver_ui_envelope(
        7,
        make_env(1, "eng-a", "first"),
        &cancel
    ));
    assert!(super::deliver_ui_envelope(
        7,
        make_env(2, "eng-b", "second"),
        &cancel
    ));

    let (
        e0,
        env1,
        env2,
        still_cancelled_after_keep,
        cancelled_after_dismiss,
        envs_after_dismiss,
        cancelled_after_stream_cancel,
        envs_after_stream_cancel,
    ) = {
        let mut m = super::MODEL.lock().unwrap();
        m.dismiss_bar_keep_stream(7);
        assert_eq!(m.source, 0);
        assert!(m.active_cancel.is_none());
        assert!(m.ui_cancels.contains_key(&7));
        assert_eq!(m.event, "result-init");
        assert_eq!(m.pending_ui_envelopes.len(), 2);
        let still_cancelled = cancel.load(Ordering::Acquire);

        // A stray background MouseHook dismiss() must not kill bubble 7's stream
        // or drop its queued envelopes, while dropping unrelated transient envelopes.
        m.pending_ui_envelopes
            .push_back((99, 64, make_env(99, "tr", "transient")));
        m.dismiss();
        let cancelled_after_dim = cancel.load(Ordering::Acquire);
        let envs_after_dim = m.pending_ui_envelopes.len();
        m.event = "result-init".into();

        let e0 = m.take_next_event();
        let env1 = m.pop_next_ui_envelope().expect("env1");
        let env2 = m.pop_next_ui_envelope().expect("env2");
        assert!(m.pop_next_ui_envelope().is_none());

        // Explicit cancel_ui_stream(7) cancels the stream and clears bubble 7's envelopes.
        m.pending_ui_envelopes
            .push_back((7, 64, make_env(3, "eng-a", "stale-7")));
        m.cancel_ui_stream(7);
        let cancelled_after_stream = cancel.load(Ordering::Acquire);
        let envs_after_stream = m.pending_ui_envelopes.len();

        // Restore global MODEL state.
        m.source = prev_source;
        m.active_cancel = prev_cancel;
        m.ui_cancels = prev_card_cancels;
        m.event = prev_event;
        m.pending_ui_envelopes = prev_envs;
        m.pending_ui_bytes = prev_bytes;

        (
            e0,
            env1,
            env2,
            still_cancelled,
            cancelled_after_dim,
            envs_after_dim,
            cancelled_after_stream,
            envs_after_stream,
        )
    };

    assert!(!still_cancelled_after_keep);
    assert!(!cancelled_after_dismiss);
    assert_eq!(envs_after_dismiss, 2);
    assert!(cancelled_after_stream_cancel);
    assert_eq!(envs_after_stream_cancel, 0);
    assert_eq!(e0, "result-init");
    assert_eq!(env1.window_id, mioclip_exec::ui::WindowId(7));
    assert_eq!(env1.sequence, 1);
    assert_eq!(env2.sequence, 2);
}

#[test]
fn window_positions_file_round_trips_and_filters_invalid_coords() {
    let dir = std::env::temp_dir().join(format!("mioclip_winpos_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("window_positions.json");

    let mut map = std::collections::HashMap::new();
    map.insert(
        "com.demo.translate::default".into(),
        super::RememberedWindowBounds {
            x: 320.5,
            y: 180.25,
            w: Some(480.0),
            h: Some(360.0),
        },
    );
    map.insert(
        "com.demo.notes::side".into(),
        super::RememberedWindowBounds {
            x: 1200.0,
            y: 90.0,
            w: None,
            h: None,
        },
    );
    super::save_window_positions(&path, &map);

    let loaded = super::load_window_positions(&path);
    assert_eq!(
        loaded.get("com.demo.translate::default").copied(),
        Some(super::RememberedWindowBounds {
            x: 320.5,
            y: 180.25,
            w: Some(480.0),
            h: Some(360.0),
        })
    );
    assert_eq!(
        loaded.get("com.demo.notes::side").copied(),
        Some(super::RememberedWindowBounds {
            x: 1200.0,
            y: 90.0,
            w: None,
            h: None,
        })
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn revoke_extension_cards_cancels_settings_sessions_and_cancel_cleans_map() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let _guard = MODEL_TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = super::MODEL.lock().unwrap();
    let prev_cancels = std::mem::take(&mut m.ui_cancels);
    let prev_sessions = std::mem::take(&mut m.settings_sessions);
    let prev_active = m.active_cancel.take();

    let c_target = Arc::new(AtomicBool::new(false));
    let c_other = Arc::new(AtomicBool::new(false));
    m.ui_cancels.insert(900_001, Arc::clone(&c_target));
    m.settings_sessions.insert(900_001, "ext.target".into());
    m.ui_cancels.insert(900_002, Arc::clone(&c_other));
    m.settings_sessions.insert(900_002, "ext.other".into());

    super::revoke_extension_uis(&mut m, "ext.target");
    assert!(c_target.load(Ordering::Acquire));
    assert!(!m.ui_cancels.contains_key(&900_001));
    assert!(!m.settings_sessions.contains_key(&900_001));
    assert!(!c_other.load(Ordering::Acquire));
    assert!(m.settings_sessions.contains_key(&900_002));

    // Explicit cancel_ui_stream removes both cancel token and settings session owner.
    m.cancel_ui_stream(900_002);
    assert!(c_other.load(Ordering::Acquire));
    assert!(!m.ui_cancels.contains_key(&900_002));
    assert!(!m.settings_sessions.contains_key(&900_002));

    // Simulate stale worker completion check (Arc::ptr_eq) must not remove a newer token.
    let c_old = Arc::new(AtomicBool::new(false));
    let c_new = Arc::new(AtomicBool::new(false));
    m.ui_cancels.insert(900_003, Arc::clone(&c_new));
    m.settings_sessions.insert(900_003, "ext.other".into());
    if m.ui_cancels
        .get(&900_003)
        .is_some_and(|cur| Arc::ptr_eq(cur, &c_old))
    {
        m.ui_cancels.remove(&900_003);
        m.settings_sessions.remove(&900_003);
    }
    assert!(m.ui_cancels.contains_key(&900_003));
    assert!(m.settings_sessions.contains_key(&900_003));

    m.ui_cancels = prev_cancels;
    m.settings_sessions = prev_sessions;
    m.active_cancel = prev_active;
}

#[test]
fn tools_bar_builds_direct_button_for_single_command_and_submenu_for_multi_command() {
    let dir = std::env::temp_dir().join(format!("mioclip_tools_bar_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p_single = dir.join("single.mioclipext");
    let p_multi = dir.join("multi.mioclipext");
    std::fs::create_dir_all(&p_single).unwrap();
    std::fs::create_dir_all(&p_multi).unwrap();
    std::fs::write(
        p_single.join("Config.yaml"),
        "name: Single\nidentifier: ext.single\nicon: clipboard\ncommands:\n  - id: open\n    title: Open Single\nmodule: main.js\n",
    )
    .unwrap();
    std::fs::write(p_single.join("main.js"), "module.exports = {};").unwrap();
    std::fs::write(
        p_multi.join("Config.yaml"),
        "name: Multi\nidentifier: ext.multi\nicon: zap\ncommands:\n  - id: a\n    title: Cmd A\n  - id: b\n    title: Cmd B\nmodule: main.js\n",
    )
    .unwrap();
    std::fs::write(p_multi.join("main.js"), "module.exports = {};").unwrap();

    let scanned = mioclip_ext::registry::scan_directory(&dir).unwrap();
    assert_eq!(scanned.len(), 2);

    let _guard = MODEL_TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = super::MODEL.lock().unwrap_or_else(|e| e.into_inner());
    let prev_entries = std::mem::replace(&mut m.entries, scanned);
    let prev_order = std::mem::replace(
        &mut m.prefs.extension_order,
        vec!["ext.single".into(), "ext.multi".into()],
    );
    let prev_disabled_cmds = std::mem::take(&mut m.prefs.disabled_commands);
    let prev_disabled_exts = std::mem::take(&mut m.prefs.disabled_extensions);

    let prev_tools_order = std::mem::take(&mut m.prefs.tools_order);
    let prev_tools_folders = std::mem::take(&mut m.prefs.tools_folders);

    // 1. Option A: all enabled commands render flat by default.
    let (btns, roots, labels, _place) = m
        .build_tools_bar_payload(200.0, 200.0, Some([0.0, 0.0, 1920.0, 1080.0]))
        .expect("tools bar payload");
    assert_eq!(labels.len(), 3);
    assert_eq!(labels[0]["title"], "Single");
    assert_eq!(labels[0]["hasSubmenu"], false);
    assert_eq!(labels[1]["title"], "Cmd A");
    assert_eq!(labels[1]["hasSubmenu"], false);
    assert_eq!(labels[2]["title"], "Cmd B");
    assert_eq!(labels[2]["hasSubmenu"], false);
    assert_eq!(btns.len(), 3);
    assert_eq!(roots, vec![0, 1, 2]);
    assert!(matches!(
        &btns[0].target,
        mioclip_runtime::types::LiveAction::ExtensionCommand { extension_id, command_id, item_id }
            if extension_id == "ext.single" && command_id == "open" && item_id.is_none()
    ));

    // 2. Grouping multi-extension commands into a tools folder folds them into a submenu.
    m.prefs
        .tools_folders
        .push(mioclip_runtime::settings::ExtensionFolder {
            id: "mioclip.tools.folder.1".into(),
            name: "Multi".into(),
            items: vec!["ext.multi#a".into(), "ext.multi#b".into()],
            icon: None,
        });
    m.prefs.tools_order = vec!["ext.single#open".into(), "mioclip.tools.folder.1".into()];
    let (btns_f, roots_f, labels_f, _) = m
        .build_tools_bar_payload(200.0, 200.0, Some([0.0, 0.0, 1920.0, 1080.0]))
        .expect("tools bar payload with folder");
    assert_eq!(labels_f.len(), 2);
    assert_eq!(labels_f[1]["title"], "Multi");
    assert_eq!(labels_f[1]["hasSubmenu"], true);
    assert_eq!(labels_f[1]["submenu"].as_array().unwrap().len(), 2);
    assert_eq!(btns_f.len(), 4);
    assert_eq!(roots_f, vec![0, 1, 1, 1]);

    // 3. Disabling 1 command hides it from the folder submenu.
    m.prefs.disabled_commands.push("ext.multi#a".into());
    let (btns2, _roots2, labels2, _) = m
        .build_tools_bar_payload(200.0, 200.0, Some([0.0, 0.0, 1920.0, 1080.0]))
        .expect("tools bar after disabling cmd a");
    assert_eq!(labels2[1]["submenu"].as_array().unwrap().len(), 1);
    assert_eq!(btns2.len(), 3);
    assert!(matches!(
        &btns2[2].target,
        mioclip_runtime::types::LiveAction::ExtensionCommand { extension_id, command_id, item_id }
            if extension_id == "ext.multi" && command_id == "b" && item_id.is_none()
    ));

    // 4. Disabling all commands hides all items (returns None).
    m.prefs.disabled_commands.push("ext.multi#b".into());
    m.prefs.disabled_commands.push("ext.single#open".into());
    assert!(
        m.build_tools_bar_payload(200.0, 200.0, Some([0.0, 0.0, 1920.0, 1080.0]))
            .is_none()
    );

    m.entries = prev_entries;
    m.prefs.extension_order = prev_order;
    m.prefs.disabled_commands = prev_disabled_cmds;
    m.prefs.disabled_extensions = prev_disabled_exts;
    m.prefs.tools_order = prev_tools_order;
    m.prefs.tools_folders = prev_tools_folders;
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clipboard_shortcut_deliver_hides_copy_and_cut_and_keeps_text_actions() {
    let _guard = MODEL_TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
    let entries = mioclip_runtime::catalog::builtin_entries();
    let prefs = mioclip_runtime::settings::Settings {
        auto_trigger: true,
        disabled_extensions: Vec::new(),
        ..Default::default()
    };
    let actions = mioclip_runtime::catalog::compose(
        &entries,
        &std::collections::HashMap::new(),
        &std::collections::HashMap::new(),
    );
    let sel = mioclip_core::Selection {
        text: "https://example.com".into(),
        html: None,
        deferred: false,
        method: mioclip_core::CaptureMethod::Clipboard,
        pos_level: mioclip_core::PosLevel::MouseSingle,
        mouse_start: mioclip_core::Point::new(200, 200),
        mouse_end: mioclip_core::Point::new(200, 200),
        process: "notepad.exe".into(),
        hwnd: 0,
        trigger_kind: Some(mioclip_core::TriggerKind::Drag),
        is_editable: false,
        from_clipboard_fallback: true,
        ..Default::default()
    };

    let (prev_entries, prev_actions, prev_prefs, prev_event, prev_buttons, prev_source) = {
        let mut m = super::MODEL.lock().unwrap_or_else(|e| e.into_inner());
        let pe = std::mem::replace(&mut m.entries, entries);
        let pa = std::mem::replace(&mut m.actions, std::sync::Arc::new(actions));
        let pp = std::mem::replace(&mut m.prefs, prefs);
        let pev = std::mem::take(&mut m.event);
        let pb = std::mem::take(&mut m.buttons);
        let ps = std::mem::replace(&mut m.source, 0);
        (pe, pa, pp, pev, pb, ps)
    };

    super::preview_deliver::deliver(mioclip_runtime::capture::Message::Show(Box::new(sel), true));

    let (event_json, btn_count) = {
        let mut m = super::MODEL.lock().unwrap_or_else(|e| e.into_inner());
        let ev = std::mem::replace(&mut m.event, prev_event);
        let count = m.buttons.len();
        m.entries = prev_entries;
        m.actions = prev_actions;
        m.prefs = prev_prefs;
        m.buttons = prev_buttons;
        m.source = prev_source;
        (ev, count)
    };

    assert!(btn_count > 0);
    let parsed: serde_json::Value = serde_json::from_str(&event_json).expect("valid bar JSON");
    let titles: Vec<&str> = parsed["labels"]
        .as_array()
        .expect("labels array")
        .iter()
        .filter_map(|v| v["title"].as_str())
        .collect();
    assert!(
        titles.iter().any(|t| *t == "Open Link" || *t == "打开链接"),
        "expected Open Link in {titles:?}"
    );
    assert!(
        titles.iter().any(|t| *t == "Search" || *t == "搜索"),
        "expected Search in {titles:?}"
    );
    assert!(
        !titles.iter().any(|t| *t == "Copy" || *t == "复制"),
        "unexpected Copy in {titles:?}"
    );
    assert!(
        !titles.iter().any(|t| *t == "Cut" || *t == "剪切"),
        "unexpected Cut in {titles:?}"
    );
}

#[test]
fn tools_extra_trigger_and_tools_rules_update_model_and_suppress_triggers() {
    let _guard = MODEL_TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("mioclip_tools_rules_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cfg_path = dir.join("settings.json");

    let mut m = super::MODEL.lock().unwrap_or_else(|e| e.into_inner());
    let prev_prefs = m.prefs.clone();
    let prev_rules = std::sync::Arc::clone(&m.compiled_rules);
    m.prefs = mioclip_runtime::settings::Settings::default();
    assert_eq!(
        m.prefs.tools_extra_trigger,
        mioclip_runtime::settings::ToolsExtraTrigger::MiddleButtonHold
    );
    assert_eq!(
        m.prefs.tools_middle_hold_sensitivity,
        mioclip_runtime::settings::ToolsMiddleHoldSensitivity::Normal
    );

    // Note: change() writes to config_path(), so exercise compiled rules & snapshot mapping directly.
    m.prefs.tools_extra_trigger = mioclip_runtime::settings::ToolsExtraTrigger::Off;
    m.prefs.tools_middle_hold_sensitivity =
        mioclip_runtime::settings::ToolsMiddleHoldSensitivity::Relaxed;
    m.prefs.tools_rules = vec![
        mioclip_core::ToolsBarRule::disable_extra("blender.exe"),
        mioclip_core::ToolsBarRule::disable_all("unity.exe"),
    ];
    let compiled = m.subs.compile(&m.prefs);
    m.compiled_rules = std::sync::Arc::new(compiled);

    let snap = m.snapshot();
    assert_eq!(snap.tools_extra_trigger, 0);
    assert_eq!(snap.tools_middle_hold_sensitivity, 2);
    assert_eq!(snap.tools_rules.len(), 2);
    assert_eq!(snap.tools_rules[0].pattern, "blender.exe");
    assert_eq!(snap.tools_rules[0].policy, 1);

    let blender = mioclip_core::manifest::WindowSnapshot::from_process("blender.exe");
    assert!(m.compiled_rules.is_tools_bar_trigger_disabled(
        &blender,
        mioclip_core::manifest::ToolsBarTriggerSource::Extra
    ));
    assert!(!m.compiled_rules.is_tools_bar_trigger_disabled(
        &blender,
        mioclip_core::manifest::ToolsBarTriggerSource::Hotkey
    ));

    let unity = mioclip_core::manifest::WindowSnapshot::from_process("unity.exe");
    assert!(m.compiled_rules.is_tools_bar_trigger_disabled(
        &unity,
        mioclip_core::manifest::ToolsBarTriggerSource::Hotkey
    ));

    m.prefs = prev_prefs;
    m.compiled_rules = prev_rules;
    let _ = std::fs::remove_file(&cfg_path);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tools_and_clipboard_shortcut_enabled_flags_default_and_preserve_hotkey() {
    let mut m = crate::backend::MODEL
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let prev_prefs = m.prefs.clone();

    // Missing enabled flags default to false (matching shortcut_enabled).
    let mut prefs = mioclip_runtime::settings::Settings {
        tools_hotkey: "Alt+Space".into(),
        clipboard_hotkey: "Ctrl+Alt+V".into(),
        ..Default::default()
    };
    prefs.extra.remove("tools shortcut enabled");
    prefs.extra.remove("clipboard shortcut enabled");
    m.prefs = prefs;

    let snap = m.snapshot();
    assert!(!snap.tools_shortcut_enabled);
    assert!(!snap.clipboard_shortcut_enabled);

    // Explicit true enables when hotkey is non-empty.
    m.prefs
        .extra
        .insert("tools shortcut enabled".into(), serde_json::json!(true));
    m.prefs
        .extra
        .insert("clipboard shortcut enabled".into(), serde_json::json!(true));
    let snap_on = m.snapshot();
    assert!(snap_on.tools_shortcut_enabled);
    assert!(snap_on.clipboard_shortcut_enabled);

    // Explicit false disables while preserving the hotkey string.
    m.prefs
        .extra
        .insert("tools shortcut enabled".into(), serde_json::json!(false));
    m.prefs.extra.insert(
        "clipboard shortcut enabled".into(),
        serde_json::json!(false),
    );
    let snap_off = m.snapshot();
    assert_eq!(snap_off.tools_hotkey, "Alt+Space");
    assert!(!snap_off.tools_shortcut_enabled);
    assert_eq!(snap_off.clipboard_hotkey, "Ctrl+Alt+V");
    assert!(!snap_off.clipboard_shortcut_enabled);

    // Empty hotkey always reports disabled even if flag is true.
    m.prefs.tools_hotkey.clear();
    m.prefs
        .extra
        .insert("tools shortcut enabled".into(), serde_json::json!(true));
    assert!(!m.snapshot().tools_shortcut_enabled);

    m.prefs = prev_prefs;
}

#[test]
fn dismiss_overlay_card_preserves_pending_show_event() {
    let mut m = super::MODEL.lock().unwrap_or_else(|e| e.into_inner());
    let prev_event = std::mem::take(&mut m.event);
    let prev_buttons = std::mem::take(&mut m.buttons);
    let prev_source = std::mem::replace(&mut m.source, 0);

    let dummy_btn = mioclip_runtime::types::LiveButton {
        target: mioclip_runtime::types::LiveAction::InstallSnippet {
            raw: "test".into(),
            name: "test".into(),
        },
        text: "test".into(),
        full_text: "test".into(),
        html: None,
        process: String::new(),
        deferred: None,
        can_paste: false,
        can_cut: false,
    };

    // Pending action bar Show event must not be clobbered by overlay card close.
    m.buttons.push(dummy_btn.clone());
    m.event = r#"{"labels":[{"title":"Copy"}]}"#.into();
    assert!(!m.dismiss_overlay_card());
    assert_eq!(m.buttons.len(), 1);
    assert_eq!(m.event, r#"{"labels":[{"title":"Copy"}]}"#);

    // Empty event -> dismiss proceeds and returns true.
    m.event.clear();
    assert!(m.dismiss_overlay_card());
    assert!(m.buttons.is_empty());

    // Hide event -> dismiss proceeds and returns true.
    m.buttons.push(dummy_btn);
    m.event = "hide".into();
    assert!(m.dismiss_overlay_card());
    assert!(m.buttons.is_empty());

    m.event = prev_event;
    m.buttons = prev_buttons;
    m.source = prev_source;
}

#[test]
fn silent_start_mode_parses_legacy_bool_and_three_mode_values() {
    use super::parse_silent_start_mode;
    use serde_json::json;

    assert_eq!(parse_silent_start_mode(None), 0);
    assert_eq!(parse_silent_start_mode(Some(&json!(false))), 0);
    assert_eq!(parse_silent_start_mode(Some(&json!(true))), 1);
    assert_eq!(parse_silent_start_mode(Some(&json!(0))), 0);
    assert_eq!(parse_silent_start_mode(Some(&json!(1))), 1);
    assert_eq!(parse_silent_start_mode(Some(&json!(2))), 2);
    assert_eq!(parse_silent_start_mode(Some(&json!(3))), 0);
    assert_eq!(parse_silent_start_mode(Some(&json!(-1))), 0);
    assert_eq!(parse_silent_start_mode(Some(&json!("1"))), 1);
    assert_eq!(parse_silent_start_mode(Some(&json!("hud"))), 1);
    assert_eq!(parse_silent_start_mode(Some(&json!("2"))), 2);
    assert_eq!(parse_silent_start_mode(Some(&json!("full"))), 2);
    assert_eq!(parse_silent_start_mode(Some(&json!("invalid"))), 0);
}
