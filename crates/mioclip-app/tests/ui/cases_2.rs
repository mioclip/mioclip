#![allow(unused_imports)]

use std::{
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use crate::mock::*;
use mioclip_app::{
    AboutFixture, SelectionBarOverlayFixture, StartupHudFixture, TestHost, TestHostProps,
    ToolbarFixture, TooltipFixture,
    backend::{
        ActionOffer, AppBackend, AppRuleItem, AppSnapshot, BackupPreview, BackupRestoreReport,
        BackupSummary, BatchUpdateItem, BatchUpdatePreview, BatchUpdateResult, ChoiceItem,
        CloudSyncPublicConfig, CloudTestReport, CloudUploadReport, ExtensionAppFilterView,
        ExtensionField, ExtensionItem, ExtensionSourceFile, ExtensionSourceView, InstallPreview,
        ListSubField, LocalBoxFuture, RuleItemView, RuleSubscriptionView, S3PublicConfig,
        SaveCloudSyncInput, StoreCatalog, StoreExtensionItem, StoreInstallResult,
        StoreSourceProbeResult, SubProbePreview, SyncResult, TodayStats, UsageBucket, UsageReport,
        UsageTriggers, WebDavPublicConfig,
    },
    build_app_with_backend, register_test_fixture,
    updater::{AppUpdateInfo, ShellInfo, UpdateDriver, UpdateFuture, UpdateProgress},
};
use nsh_core::{
    geometry::{Points, Size},
    platform::Os,
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root, windowed_root_with};

#[test]
fn show_image_e2e_local_file_data_uri_svg_4096_limit_and_async_copy() -> Result<(), String> {
    use base64::Engine as _;
    use mioclip_app::ui::action_bar::{
        ActionBarState, BarPlace, ResultBubbleState, ResultCopyPayload, SelectionBarController,
        selection_bar_overlay,
    };
    use nsh_core::prelude::*;

    fn run_js_image(script: String) -> mioclip_exec::Effect {
        let opts = std::collections::HashMap::new();
        let inv = mioclip_exec::Invocation {
            full_text: "img",
            matched: "img",
            html: None,
            markdown: None,
            options: &opts,
            boolean_options: None,
            number_options: None,
            item: None,
            modifiers: mioclip_ext::keycombo::Modifiers::default(),
            can_paste: false,
            can_cut: false,
            app_name: "test",
            process: "test.exe",
            copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
            paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
            paste_settle_ms: None,
        };
        let action = mioclip_ext::CompiledAction {
            title: "Show Image".into(),
            identifier: None,
            icon: None,
            matcher: mioclip_ext::Matcher::default(),
            kind: mioclip_ext::runtime::CompiledKind::JavaScript {
                source: mioclip_ext::ScriptSource::Inline(script),
            },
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
        mioclip_exec::run(&action, &inv).expect("run showImage JS action")
    }

    let dir = std::env::temp_dir().join(format!("mioclip_show_img_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    // 1. Real 2048x1536 JPEG
    let jpg_path = dir.join("large.jpg");
    let jpg_img = image::RgbImage::from_fn(2048, 1536, |x, y| {
        image::Rgb([((x * 3) & 0xFF) as u8, ((y * 5) & 0xFF) as u8, 120])
    });
    jpg_img
        .save_with_format(&jpg_path, image::ImageFormat::Jpeg)
        .expect("save 2048x1536 jpeg");
    let jpg_bytes = std::fs::read(&jpg_path).expect("read jpeg bytes");

    // 2. Real 120x90 PNG for base64 data URI
    let png_path = dir.join("sample.png");
    let png_img = image::RgbaImage::from_fn(120, 90, |x, y| {
        image::Rgba([(x & 0xFF) as u8, (y & 0xFF) as u8, 200, 255])
    });
    png_img
        .save_with_format(&png_path, image::ImageFormat::Png)
        .expect("save png");
    let png_bytes = std::fs::read(&png_path).expect("read png bytes");
    let png_uri = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png_bytes)
    );

    // 3. Valid 16x16 GIF89a
    let gif_path = dir.join("anim.gif");
    let gif_bytes: Vec<u8> = vec![
        b'G', b'I', b'F', b'8', b'9', b'a', 16, 0, 16, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255, 0x2C,
        0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x3B,
    ];
    std::fs::write(&gif_path, &gif_bytes).expect("write gif");

    // 4. Oversized 4097x16 PNG header (both local file & data URI)
    let oversized_path = dir.join("oversized.png");
    let mut oversized_hdr = Vec::with_capacity(24);
    oversized_hdr.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    oversized_hdr.extend_from_slice(&13u32.to_be_bytes());
    oversized_hdr.extend_from_slice(b"IHDR");
    oversized_hdr.extend_from_slice(&4097u32.to_be_bytes());
    oversized_hdr.extend_from_slice(&16u32.to_be_bytes());
    std::fs::write(&oversized_path, &oversized_hdr).expect("write oversized png");
    let oversized_uri = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&oversized_hdr)
    );

    // 5. Inline SVG
    let svg_markup = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><rect width="20" height="20" fill="#000"/></svg>"##;

    // Verify QuickJS -> media.rs returns the optimal variant without base64 for local rasters
    let jpg_eff = run_js_image(format!(
        "mioclip.showImage({}, {{ caption: 'JPG-FILE', width: 320, height: 240 }});",
        serde_json::to_string(&jpg_path.to_string_lossy()).unwrap()
    ));
    let jpg_resolved_path = match jpg_eff {
        mioclip_exec::Effect::ShowImage {
            svg: None,
            data_uri: None,
            file_path: Some(p),
            caption,
            width: 320,
            height: 240,
            ..
        } => {
            assert_eq!(caption, "JPG-FILE");
            p
        }
        other => panic!("expected local JPG FilePath effect, got {other:?}"),
    };
    let jpg_loc = nsh_core::image::loader::resolve(&jpg_resolved_path, None)
        .expect("nsh loader should resolve local JPG path");
    let jpg_loaded = nsh_core::image::loader::read_now(&jpg_loc, &Default::default())
        .expect("nsh loader should read local JPG bytes");
    assert_eq!(jpg_loaded.bytes(), jpg_bytes.as_slice());

    let gif_eff = run_js_image(format!(
        "mioclip.showImage({}, {{ caption: 'GIF-FILE', width: 160, height: 160 }});",
        serde_json::to_string(&gif_path.to_string_lossy()).unwrap()
    ));
    let gif_resolved_path = match gif_eff {
        mioclip_exec::Effect::ShowImage {
            svg: None,
            data_uri: None,
            file_path: Some(p),
            caption,
            ..
        } => {
            assert_eq!(caption, "GIF-FILE");
            p
        }
        other => panic!("expected local GIF FilePath effect, got {other:?}"),
    };
    let gif_loc = nsh_core::image::loader::resolve(&gif_resolved_path, None)
        .expect("nsh loader should resolve local GIF path");
    let gif_loaded = nsh_core::image::loader::read_now(&gif_loc, &Default::default())
        .expect("nsh loader should read local GIF bytes");
    assert_eq!(gif_loaded.bytes(), gif_bytes.as_slice());

    let uri_eff = run_js_image(format!(
        "mioclip.showImage({}, {{ caption: 'PNG-URI', width: 200, height: 150 }});",
        serde_json::to_string(&png_uri).unwrap()
    ));
    let uri_resolved = match uri_eff {
        mioclip_exec::Effect::ShowImage {
            svg: None,
            data_uri: Some(u),
            file_path: None,
            caption,
            ..
        } => {
            assert_eq!(caption, "PNG-URI");
            u
        }
        other => panic!("expected PNG DataUri effect, got {other:?}"),
    };

    let svg_eff = run_js_image(format!(
        "mioclip.showImage({}, {{ caption: 'SVG-INLINE', width: 220, height: 220 }});",
        serde_json::to_string(svg_markup).unwrap()
    ));
    let svg_resolved = match svg_eff {
        mioclip_exec::Effect::ShowImage {
            svg: Some(s),
            data_uri: None,
            file_path: None,
            caption,
            ..
        } => {
            assert_eq!(caption, "SVG-INLINE");
            s
        }
        other => panic!("expected inline SVG effect, got {other:?}"),
    };

    // Oversized 4097x16 must be rejected for BOTH local file and data URI
    let over_file_eff = run_js_image(format!(
        "if (mioclip.showImage({})) throw new Error('expected false for oversized file');",
        serde_json::to_string(&oversized_path.to_string_lossy()).unwrap()
    ));
    assert!(!matches!(
        over_file_eff,
        mioclip_exec::Effect::ShowImage { .. }
    ));
    let over_uri_eff = run_js_image(format!(
        "if (mioclip.showImage({})) throw new Error('expected false for oversized uri');",
        serde_json::to_string(&oversized_uri).unwrap()
    ));
    assert!(!matches!(
        over_uri_eff,
        mioclip_exec::Effect::ShowImage { .. }
    ));

    // Mount selection_bar_overlay in Headless and verify rendering + copy payload for all 4 cases
    let captured_copies: Arc<std::sync::Mutex<Vec<ResultCopyPayload>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    let copies_ui = Arc::clone(&captured_copies);
    let states = vec![
        ResultBubbleState {
            x: 200.0,
            y: 120.0,
            rev: 1,
            place: BarPlace::Below,
            text: "JPG-FILE".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: false,
            image_svg: None,
            image_data_uri: None,
            image_file_path: Some(jpg_resolved_path.clone()),
            image_size: Some((320.0, 240.0)),
            bubble_id: 0,
            window: Default::default(),
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        },
        ResultBubbleState {
            x: 200.0,
            y: 120.0,
            rev: 2,
            place: BarPlace::Below,
            text: "GIF-FILE".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: false,
            image_svg: None,
            image_data_uri: None,
            image_file_path: Some(gif_resolved_path.clone()),
            image_size: Some((160.0, 160.0)),
            bubble_id: 0,
            window: Default::default(),
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        },
        ResultBubbleState {
            x: 200.0,
            y: 120.0,
            rev: 3,
            place: BarPlace::Below,
            text: "PNG-URI".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: false,
            image_svg: None,
            image_data_uri: Some(uri_resolved.clone()),
            image_file_path: None,
            image_size: Some((200.0, 150.0)),
            bubble_id: 0,
            window: Default::default(),
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        },
        ResultBubbleState {
            x: 200.0,
            y: 120.0,
            rev: 4,
            place: BarPlace::Below,
            text: "SVG-INLINE".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: false,
            image_svg: Some(svg_resolved.clone()),
            image_data_uri: None,
            image_file_path: None,
            image_size: Some((220.0, 220.0)),
            bubble_id: 0,
            window: Default::default(),
            card: None,
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        },
    ];

    let fixture_id = register_test_fixture(move || {
        mioclip_app::i18n::set_language(0);
        let actions = signal(ActionBarState {
            x: 200.0,
            y: 120.0,
            rev: 1,
            place: BarPlace::Below,
            labels: Vec::new(),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        });
        let result: Signal<Option<ResultBubbleState>> = signal(None);
        let open_path: Signal<Vec<usize>> = signal(Vec::new());
        let ctrl = SelectionBarController::new();
        let copies_cb = Arc::clone(&copies_ui);
        let st_list = states.clone();

        let mk_btn = |id: &'static str, idx: usize| {
            let st = st_list[idx].clone();
            nsh_base::button()
                .test_id(id)
                .on_press(move || result.set(Some(st.clone())))
                .child(text(id))
        };

        view()
            .w(px(720.0))
            .h(px(640.0))
            .gap(px(6.0))
            .child(
                view()
                    .flex_row()
                    .gap(px(6.0))
                    .child(mk_btn("show-jpg", 0))
                    .child(mk_btn("show-gif", 1))
                    .child(mk_btn("show-uri", 2))
                    .child(mk_btn("show-svg", 3)),
            )
            .child(selection_bar_overlay(
                actions,
                result,
                open_path,
                signal(false),
                ctrl,
                || 0,
                || 2,
                || 1,
                || 1.0,
                |_| {},
                || {},
                move |payload| {
                    copies_cb.lock().unwrap().push(payload);
                    result.set(None);
                },
                |_| {},
                |_| {},
                move || result.set(None),
            ))
            .into_element()
    });

    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: fixture_id }
    })))
    .expect("start showImage headless fixture");

    for (btn_id, caption_pat) in [
        ("id:show-jpg", "text:JPG-FILE"),
        ("id:show-gif", "text:GIF-FILE"),
        ("id:show-uri", "text:PNG-URI"),
        ("id:show-svg", "text:SVG-INLINE"),
    ] {
        app.wait_for(btn_id)?;
        app.press(btn_id)?;
        app.wait_for("id:result-bubble")?;
        app.wait_for(caption_pat)?;
        app.press("id:result-copy-btn")?;
        app.wait_for_gone("id:result-bubble", Duration::from_secs(1))?;
    }

    let got = captured_copies.lock().unwrap().clone();
    assert_eq!(got.len(), 4);
    assert_eq!(
        got[0],
        ResultCopyPayload::Image {
            svg: None,
            data_uri: None,
            file_path: Some(jpg_resolved_path),
            size: Some((320.0, 240.0)),
        }
    );
    assert_eq!(
        got[1],
        ResultCopyPayload::Image {
            svg: None,
            data_uri: None,
            file_path: Some(gif_resolved_path),
            size: Some((160.0, 160.0)),
        }
    );
    assert_eq!(
        got[2],
        ResultCopyPayload::Image {
            svg: None,
            data_uri: Some(uri_resolved),
            file_path: None,
            size: Some((200.0, 150.0)),
        }
    );
    assert_eq!(
        got[3],
        ResultCopyPayload::Image {
            svg: Some(svg_resolved),
            data_uri: None,
            file_path: None,
            size: Some((220.0, 220.0)),
        }
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn online_icon_picker_selected_choice_hover_keeps_primary_background() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    state.lock().unwrap().snapshot.appearance = 2;
    let mut app = start_app_with(state, MockUpdateDriver::with_update("0.2.0"), 1);

    app.wait_for("id:extensions-enabled")?;
    app.press("id:icon-btn-cloud.translate")?;
    app.wait_for("自定义图标")?;
    app.press("在线图标")?;
    app.wait_for("Lucide")?;

    let all_id = app
        .screen()
        .press_target("全部")?
        .expect("All press target");
    let lucide_id = app
        .screen()
        .press_target("Lucide")?
        .expect("Lucide press target");
    let tabler_id = app
        .screen()
        .press_target("Tabler")?
        .expect("Tabler press target");
    let all_sel = format!("view:{all_id}");
    let lucide_sel = format!("view:{lucide_id}");
    let tabler_sel = format!("view:{tabler_id}");

    let to_rgb = |raw: u32| -> (f32, f32, f32, f32) {
        let c = nsh_core::Rgba::from(nsh_core::Color(raw));
        (c.r, c.g, c.b, c.a)
    };
    let get_rgba =
        |app: &nsh_testing::Headless, sel: &str| -> Result<(f32, f32, f32, f32), String> {
            let st = app
                .screen()
                .view_style(sel)?
                .unwrap_or_else(|| panic!("missing view_style for {sel}"));
            let raw = st
                .background_color
                .unwrap_or_else(|| panic!("missing bg for {sel}: {st:?}"));
            Ok(to_rgb(raw))
        };

    // 1. Hover unselected Lucide -> light muted gray (#E8E8ED).
    app.hover(&lucide_sel)?;
    app.settle();
    let (r, g, b, a) = get_rgba(&app, &lucide_sel)?;
    println!("1_LUCIDE_UNSELECTED_HOVER=({r:.3}, {g:.3}, {b:.3}, {a:.3})");
    assert!(
        r > 0.85 && g > 0.85 && b > 0.85,
        "expected unselected hovered Lucide to be light muted gray, got ({r:.3}, {g:.3}, {b:.3}, {a:.3})"
    );

    // 2. Click Lucide while hovered -> MUST turn blue primary (#007AFFE6).
    app.press(&lucide_sel)?;
    app.settle();
    let (r, g, b, a) = get_rgba(&app, &lucide_sel)?;
    println!("2_LUCIDE_AFTER_PRESS=({r:.3}, {g:.3}, {b:.3}, {a:.3})");
    assert!(
        r < 0.15 && g > 0.40 && b > 0.90 && a > 0.85,
        "expected Lucide after-press bg to be blue primary, got ({r:.3}, {g:.3}, {b:.3}, {a:.3})"
    );

    // 3. Move hover to 全部 (now unselected) -> 全部 muted gray, Lucide solid blue.
    app.hover(&all_sel)?;
    app.settle();
    let (ar, ag, ab, aa) = get_rgba(&app, &all_sel)?;
    let (lr, lg, lb, la) = get_rgba(&app, &lucide_sel)?;
    println!(
        "3_ALL_HOVER=({ar:.3}, {ag:.3}, {ab:.3}, {aa:.3}) LUCIDE_IDLE=({lr:.3}, {lg:.3}, {lb:.3}, {la:.3})"
    );
    assert!(
        ar > 0.85 && ag > 0.85 && ab > 0.85,
        "expected unselected hovered 全部 to be light muted gray, got ({ar:.3}, {ag:.3}, {ab:.3}, {aa:.3})"
    );
    assert!(
        lr < 0.15 && lg > 0.40 && lb > 0.90 && la > 0.98,
        "expected idle selected Lucide to be solid blue primary, got ({lr:.3}, {lg:.3}, {lb:.3}, {la:.3})"
    );

    // 4. Move hover back to Lucide -> still blue (#007AFFE6).
    app.hover(&lucide_sel)?;
    app.settle();
    let (r, g, b, a) = get_rgba(&app, &lucide_sel)?;
    println!("4_LUCIDE_REHOVER=({r:.3}, {g:.3}, {b:.3}, {a:.3})");
    assert!(
        r < 0.15 && g > 0.40 && b > 0.90 && a > 0.85,
        "expected re-hovered selected Lucide to stay blue primary, got ({r:.3}, {g:.3}, {b:.3}, {a:.3})"
    );

    // 5. Click Tabler & hover Tabler -> blue (#007AFFE6).
    app.press(&tabler_sel)?;
    app.hover(&tabler_sel)?;
    app.settle();
    let (r, g, b, a) = get_rgba(&app, &tabler_sel)?;
    println!("5_TABLER_SELECTED_HOVER=({r:.3}, {g:.3}, {b:.3}, {a:.3})");
    assert!(
        r < 0.15 && g > 0.40 && b > 0.90 && a > 0.85,
        "expected selected hovered Tabler to be blue primary, got ({r:.3}, {g:.3}, {b:.3}, {a:.3})"
    );

    Ok(())
}

pub(crate) fn sample_store_catalog() -> Vec<StoreExtensionItem> {
    vec![
        StoreExtensionItem {
            id: "com.mioclip.extension.new-tool".into(),
            folder_name: "NewTool".into(),
            name: "New Tool".into(),
            name_zh: "全新工具".into(),
            name_en: "New Tool".into(),
            description: "Brand new featured helper".into(),
            description_zh: "精选新工具".into(),
            category: "text_tools".into(),
            icon: "sparkles".into(),
            version: Some("1.0.0".into()),
            min_app_version: Some("0.4.0".into()),
            author: Some("alice".into()),
            author_url: Some("https://github.com/alice".into()),
            featured: true,
            featured_order: Some(0),
            r#type: "js".into(),
            has_options: false,
            download_url: "https://mioclip.github.io/downloads/extensions/NewTool.mioclipextz"
                .into(),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        },
        StoreExtensionItem {
            id: "com.mioclip.extension.already".into(),
            folder_name: "Already".into(),
            name: "Already Installed".into(),
            name_zh: "已装扩展".into(),
            name_en: "Already Installed".into(),
            description: "Already present".into(),
            description_zh: "本地已存在".into(),
            category: "developer".into(),
            icon: "code".into(),
            version: Some("1.0.0".into()),
            min_app_version: None,
            author: None,
            author_url: None,
            featured: false,
            featured_order: None,
            r#type: "url".into(),
            has_options: false,
            download_url: "https://mioclip.github.io/downloads/extensions/Already.mioclipextz"
                .into(),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        },
        StoreExtensionItem {
            id: "com.mioclip.extension.upgradable".into(),
            folder_name: "Upgradable".into(),
            name: "Upgradable Ext".into(),
            name_zh: "可更新扩展".into(),
            name_en: "Upgradable Ext".into(),
            description: "Has a newer version".into(),
            description_zh: "有新版本可更新".into(),
            category: "developer".into(),
            icon: "terminal".into(),
            version: Some("2.0.0".into()),
            min_app_version: None,
            author: None,
            author_url: None,
            featured: false,
            featured_order: None,
            r#type: "js".into(),
            has_options: false,
            download_url: "https://mioclip.github.io/downloads/extensions/Upgradable.mioclipextz"
                .into(),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        },
        StoreExtensionItem {
            id: "com.mioclip.extension.future".into(),
            folder_name: "Future".into(),
            name: "Future Ext".into(),
            name_zh: "未来版本扩展".into(),
            name_en: "Future Ext".into(),
            description: "Requires newer MioClip".into(),
            description_zh: "需要更高版本主程序".into(),
            category: "search_ai".into(),
            icon: "globe".into(),
            version: Some("1.0.0".into()),
            min_app_version: Some("9.9.0".into()),
            author: None,
            author_url: None,
            featured: false,
            featured_order: None,
            r#type: "js".into(),
            has_options: false,
            download_url: "https://mioclip.github.io/downloads/extensions/Future.mioclipextz"
                .into(),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        },
    ]
}

fn push_installed_ext(state: &Arc<Mutex<MockState>>, id: &str, name: &str, version: &str) {
    state
        .lock()
        .unwrap()
        .snapshot
        .extensions
        .push(ExtensionItem {
            version: Some(version.into()),
            online: true,
            id: id.into(),
            name: name.into(),
            separator: false,
            folder: false,
            folder_items: Vec::new(),
            parent_folder: None,
            enabled: true,
            builtin: false,
            error: None,
            icon: Some("code".into()),
            custom_icon: None,
            default_icon: Some("code".into()),
            description: None,
            fields: Vec::new(),
            app_filter: None,
            has_settings_ui: false,
        });
}

#[test]
fn extension_store_browse_filter_and_direct_install() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    state.lock().unwrap().store_catalog = sample_store_catalog();
    push_installed_ext(&state, "com.mioclip.extension.already", "已装扩展", "1.0.0");
    push_installed_ext(
        &state,
        "com.mioclip.extension.upgradable",
        "可更新扩展",
        "1.0.0",
    );
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 1);
    app.wait_for("id:ext-open-store-btn")?;
    app.press("id:ext-open-store-btn")?;
    app.wait_for("id:extension-store")?;

    app.wait_for("text:/全新工具/")?;
    app.wait_for("text:/已装扩展/")?;
    app.wait_for("text:/可更新扩展/")?;
    app.wait_for("text:/未来版本扩展/")?;
    assert!(
        app.wait_for_gone("id:store-load-more", Duration::from_millis(200))
            .is_ok(),
        "virtualized store list should not render a manual Load More button"
    );

    // Filter to featured only.
    app.press("id:store-cat-featured")?;
    app.wait_for("text:/全新工具/")?;
    app.wait_for_gone("text:/已装扩展/", Duration::from_secs(1))?;

    // Direct one-click install (no confirmation modal).
    app.press("安装 全新工具")?;
    app.settle();
    {
        let st = state.lock().unwrap();
        assert_eq!(st.store_installed.len(), 1);
        assert_eq!(st.store_installed[0].1, "com.mioclip.extension.new-tool");
    }
    assert!(
        app.wait_for_gone("text:/确认安装/", Duration::from_millis(500))
            .is_ok(),
        "direct store install should not open confirmation modal"
    );

    Ok(())
}

#[test]
fn extension_store_light_mode_hover_contrast() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    state.lock().unwrap().snapshot.appearance = 2;
    state.lock().unwrap().store_catalog = sample_store_catalog();
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state, driver, 1);
    app.wait_for("id:ext-open-store-btn")?;
    app.press("id:ext-open-store-btn")?;
    app.wait_for("id:extension-store")?;
    app.wait_for("id:store-cat-featured")?;

    let get_rgba =
        |app: &nsh_testing::Headless, sel: &str| -> Result<(f32, f32, f32, f32), String> {
            let st = app
                .screen()
                .view_style(sel)?
                .unwrap_or_else(|| panic!("missing view_style for {sel}"));
            let raw = st
                .background_color
                .unwrap_or_else(|| panic!("missing bg for {sel}: {st:?}"));
            let c = nsh_core::Rgba::from(nsh_core::Color(raw));
            Ok((c.r, c.g, c.b, c.a))
        };

    // Hover category pill (unselected -> selected -> re-hover) in Light mode.
    app.hover("id:store-cat-featured")?;
    app.settle();
    app.press("id:store-cat-featured")?;
    app.settle();
    app.hover("id:store-cat-all")?;
    app.settle();
    app.hover("id:store-cat-featured")?;
    app.settle();

    let cat_bg = get_rgba(&app, "id:store-cat-featured")?;
    assert!(
        cat_bg.2 > cat_bg.0,
        "selected featured pill in Light mode should keep blue tint on hover, got {cat_bg:?}"
    );

    app.wait_for("安装 全新工具")?;
    let btn_id = app
        .screen()
        .press_target("安装 全新工具")?
        .expect("install button press target");
    let btn_sel = format!("view:{btn_id}");
    app.hover(&btn_sel)?;
    app.settle();
    let btn_bg = get_rgba(&app, &btn_sel)?;
    assert!(
        btn_bg.2 > 0.85 && btn_bg.0 < 0.25,
        "primary Install button in Light mode should stay blue on hover, got {btn_bg:?}"
    );

    Ok(())
}

#[test]
fn extension_store_auto_refreshes_stale_cache() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.store_catalog = sample_store_catalog();
        st.store_return_stale_once = true;
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 1);
    app.wait_for("id:ext-open-store-btn")?;
    app.press("id:ext-open-store-btn")?;
    app.wait_for("text:/全新工具/")?;
    app.settle();

    let calls = state.lock().unwrap().store_fetch_calls.clone();
    assert_eq!(
        calls,
        vec![false, true],
        "expired cache should render immediately then trigger silent force=true refresh"
    );
    Ok(())
}

fn load_real_or_synthetic_153_items() -> Vec<StoreExtensionItem> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../mioclip.github.io/public/downloads/extensions/index.json");
    if let Ok(bytes) = std::fs::read(&path)
        && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && let Some(arr) = val.get("extensions")
        && let Ok(items) = serde_json::from_value::<Vec<StoreExtensionItem>>(arr.clone())
        && !items.is_empty()
    {
        return items;
    }
    (0..153)
        .map(|i| StoreExtensionItem {
            id: format!("com.mioclip.extension.item-{i}"),
            folder_name: format!("Item{i}"),
            name: format!("Item {i}"),
            name_zh: format!("扩展条目 {i}"),
            name_en: format!("Item {i}"),
            description: "Synthetic item for virtualization benchmark".into(),
            description_zh: "用于虚拟列表与滚动性能验证的示例扩展".into(),
            category: if i % 2 == 0 {
                "developer".into()
            } else {
                "text_tools".into()
            },
            icon: "code".into(),
            version: Some("1.0.0".into()),
            min_app_version: None,
            author: None,
            author_url: None,
            featured: i < 11,
            featured_order: (i < 11).then_some(i),
            r#type: "js".into(),
            has_options: false,
            download_url: format!(
                "https://mioclip.github.io/downloads/extensions/Item{i}.mioclipextz"
            ),
            source_id: "official".into(),
            source_name: "MioClip 官方源".into(),
        })
        .collect()
}

#[test]
fn extension_store_virtualization_and_performance_153_items() -> Result<(), String> {
    use std::time::Instant;

    let catalog = load_real_or_synthetic_153_items();
    let total_items = catalog.len();
    let state = MockBackend::with_sample_data();
    state.lock().unwrap().store_catalog = catalog;
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state, driver, 1);
    app.wait_for("id:ext-open-store-btn")?;

    let t_open = Instant::now();
    app.press("id:ext-open-store-btn")?;
    app.wait_for("id:store-card-cell")?;
    app.settle();
    let open_ms = t_open.elapsed().as_secs_f64() * 1000.0;
    let initial_cells = app.screen().count("id:store-card-cell")?;

    let t_scroll = Instant::now();
    for _ in 0..3 {
        app.scroll("id:main-scroll", nsh_core::geometry::Points(600.0))?;
        app.settle();
    }
    let scroll_ms = t_scroll.elapsed().as_secs_f64() * 1000.0;
    let scrolled_cells = app.screen().count("id:store-card-cell")?;

    let t_cat = Instant::now();
    app.press("id:store-cat-developer")?;
    app.settle();
    app.press("id:store-cat-featured")?;
    app.settle();
    app.press("id:store-cat-all")?;
    app.settle();
    let cat_ms = t_cat.elapsed().as_secs_f64() * 1000.0;

    let t_search = Instant::now();
    app.type_text("id:store-search", "json")?;
    app.settle();
    let search_cells = app.screen().count("id:store-card-cell")?;
    let search_ms = t_search.elapsed().as_secs_f64() * 1000.0;

    println!(
        "STORE_PERF total={total_items} initial_cells={initial_cells} scrolled_cells={scrolled_cells} search_cells={search_cells} open_ms={open_ms:.1} scroll_ms={scroll_ms:.1} cat_ms={cat_ms:.1} search_ms={search_ms:.1}"
    );
    assert!(
        initial_cells > 0 && initial_cells < 40,
        "expected virtualized initial cell count < 40 for {total_items} items, got {initial_cells}"
    );
    assert!(
        scrolled_cells > 0 && scrolled_cells < 40,
        "expected virtualized cell count < 40 while scrolling, got {scrolled_cells}"
    );
    Ok(())
}

#[test]
fn toolbar_overflow_setting_and_dispatch() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{
        ActionBarState, BarMetrics, BarPlace, ResultBubbleState, SelectionBarController,
        collapse_overflow_actions_with_label, selection_bar_overlay,
    };
    use nsh_core::prelude::*;

    // 1. Preferences dropdown updates barMaxItems cleanly.
    let state = MockBackend::with_sample_data();
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });
    let mut prefs_app = start_app_with(state.clone(), driver, 4);
    prefs_app.wait_for("触发与位置")?;
    prefs_app.press("触发与位置")?;
    prefs_app.wait_for("text:/最大显示数量/")?;
    prefs_app.press("最大显示数量")?;
    prefs_app.wait_for("text:/6 个/")?;
    prefs_app.press("6 个")?;
    prefs_app.settle();
    {
        let st = state.lock().unwrap();
        assert_eq!(st.snapshot.bar_max_items, 6);
        assert!(
            st.changes
                .iter()
                .any(|(k, v, en)| k == "barMaxItems" && v == "6" && *en),
            "expected barMaxItems change, got {:?}",
            st.changes
        );
    }

    // 2. Overlay collapses 8 actions into 5 + `...` and dispatches original ID 5.
    let dispatched = Arc::new(Mutex::new(Vec::<u32>::new()));
    let dispatched_ui = Arc::clone(&dispatched);
    let raw_labels: Vec<ActionOffer> = (0..8)
        .map(|i| ActionOffer {
            title: format!("Action{i}"),
            icon: Some("copy".into()),
            separator: false,
            deferred_wait: false,
            has_submenu: false,
            primary_action: false,
            submenu: Vec::new(),
        })
        .collect();
    let collapsed = collapse_overflow_actions_with_label(
        &raw_labels,
        6,
        Some(800.0),
        BarMetrics::for_size(1),
        "更多",
    );
    assert_eq!(collapsed.len(), 6);
    assert!(collapsed[5].has_submenu);

    let fixture_id = register_test_fixture(move || {
        mioclip_app::i18n::set_language(1);
        let actions = signal(ActionBarState {
            x: 320.0,
            y: 120.0,
            rev: 1,
            place: BarPlace::Below,
            labels: collapsed.clone(),
            work_area: Some([0.0, 0.0, 1280.0, 720.0]),
        });
        let result: Signal<Option<ResultBubbleState>> = signal(None);
        let open_path: Signal<Vec<usize>> = signal(Vec::new());
        let ctrl = SelectionBarController::new();
        let disp = Arc::clone(&dispatched_ui);
        view()
            .w(px(640.0))
            .h(px(400.0))
            .child(selection_bar_overlay(
                actions,
                result,
                open_path,
                signal(false),
                ctrl,
                || 0,
                || 2,
                || 1,
                || 1.0,
                move |idx| disp.lock().unwrap().push(idx),
                || {},
                |_| {},
                |_| {},
                |_| {},
                || {},
            ))
            .into_element()
    });

    let mut overlay_app =
        Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
            TestHostProps { id: fixture_id }
        })))
        .expect("start overflow overlay fixture");
    overlay_app.wait_for("label:更多")?;
    overlay_app.hover("label:更多")?;
    overlay_app.wait_for("id:dropdown-panel-0")?;
    overlay_app.wait_for("id:menu-item-5")?;
    overlay_app.press("id:menu-item-5")?;
    overlay_app.settle();

    assert_eq!(
        *dispatched.lock().unwrap(),
        vec![5],
        "clicking first overflow item should dispatch original action ID 5"
    );
    Ok(())
}

#[test]
fn extension_app_filter_modal_and_row_badge() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 1);
    app.wait_for("id:expand-builtin.copy")?;
    app.press("id:expand-builtin.copy")?;
    app.wait_for("id:ext-settings-modal")?;
    assert!(
        app.screen().layout("id:ext-app-filter-input")?.is_none(),
        "app filter should be collapsed out of main settings modal"
    );
    app.press("id:modal-more-btn")?;
    app.wait_for("id:modal-app-filter")?;
    app.press("id:modal-app-filter")?;
    app.wait_for("id:ext-app-filter-view")?;
    app.wait_for("text:/生效应用/")?;

    // 1. Switching to "仅限以下" with 0 apps must NOT emit a no-op backend reload.
    app.press("仅限以下")?;
    app.wait_for("id:ext-app-filter-input")?;
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .all(|(k, _, _)| k != "extAppFilter"),
        "switching mode with 0 apps should not trigger extAppFilter save"
    );

    // 2. Inline running-app tray supports rapid multi-select without closing.
    app.press("id:ext-app-filter-pick")?;
    app.wait_for("id:ext-app-pick-code.exe")?;
    app.press("id:ext-app-pick-code.exe")?;
    app.wait_for("id:ext-app-chip-code.exe")?;
    app.wait_for("id:ext-app-pick-notepad.exe")?;
    app.press("id:ext-app-pick-notepad.exe")?;
    app.wait_for("id:ext-app-chip-notepad.exe")?;

    // 3. Removing all chips clears backend filter WITHOUT snapping mode back to "全部".
    app.press("id:ext-app-chip-notepad.exe")?;
    app.wait_for_gone("id:ext-app-chip-notepad.exe", Duration::from_secs(1))?;
    app.press("id:ext-app-chip-code.exe")?;
    app.wait_for_gone("id:ext-app-chip-code.exe", Duration::from_secs(1))?;
    app.wait_for("id:ext-app-filter-input")?;
    assert!(
        state
            .lock()
            .unwrap()
            .snapshot
            .extensions
            .iter()
            .find(|e| e.id == "builtin.copy")
            .unwrap()
            .app_filter
            .is_none(),
        "removing last chip should clear persisted app_filter"
    );

    // 4. Add manually, switch to "排除以下", close modal -> row badge updates.
    app.type_text("id:ext-app-filter-input", "code.exe")?;
    app.press("id:ext-app-filter-add")?;
    app.wait_for("id:ext-app-chip-code.exe")?;
    app.press("排除以下")?;
    app.press("id:app-filter-back-btn")?;
    app.wait_for("id:ext-settings-modal")?;
    app.press("id:settings-modal-close")?;
    app.wait_for_gone("id:ext-settings-modal", Duration::from_secs(1))?;
    app.wait_for("text:/排除 1 个应用/")?;

    {
        let st = state.lock().unwrap();
        let copy_ext = st
            .snapshot
            .extensions
            .iter()
            .find(|e| e.id == "builtin.copy")
            .unwrap();
        assert_eq!(
            copy_ext
                .app_filter
                .as_ref()
                .map(|f| (f.mode.as_str(), f.apps.as_slice())),
            Some(("exclude", ["code.exe".to_owned()].as_slice()))
        );
    }

    // 5. Reopening modal restores persisted filter state.
    app.press("id:expand-builtin.copy")?;
    app.wait_for("id:ext-settings-modal")?;
    app.press("id:modal-more-btn")?;
    app.wait_for("id:modal-app-filter")?;
    app.press("id:modal-app-filter")?;
    app.wait_for("id:ext-app-filter-view")?;
    app.wait_for("id:ext-app-chip-code.exe")?;
    Ok(())
}

#[test]
fn extension_source_viewer_back_open_folder_and_reload() -> Result<(), String> {
    let state = MockBackend::with_sample_data();
    {
        let mut st = state.lock().unwrap();
        st.snapshot.appearance = 2; // Light mode check
        st.source_views.insert(
            "cloud.translate".into(),
            ExtensionSourceView {
                id: "cloud.translate".into(),
                name: "Translate".into(),
                snippet: Some("# mioclip\nname: Translate\n".into()),
                files: vec![
                    ExtensionSourceFile {
                        name: "Config.yaml".into(),
                        content: "name: Translate\nidentifier: cloud.translate\n".into(),
                    },
                    ExtensionSourceFile {
                        name: "main.js".into(),
                        content: "exports.v = 1;".into(),
                    },
                ],
            },
        );
    }
    let driver = Arc::new(MockUpdateDriver {
        available: Mutex::new(None),
        installed: AtomicBool::new(false),
    });

    let mut app = start_app_with(state.clone(), driver, 1);
    app.wait_for("id:expand-cloud.translate")?;
    app.press("id:expand-cloud.translate")?;
    app.wait_for("id:modal-more-btn")?;
    app.press("id:modal-more-btn")?;
    app.wait_for("id:modal-view-source")?;
    app.press("id:modal-view-source")?;
    app.wait_for("id:ext-source-viewer")?;
    app.wait_for("text:/identifier: cloud\\.translate/")?;

    // Back button is positioned to the left of reload and open-folder buttons,
    // and all header controls fit cleanly inside the modal card bounds without overlapping.
    let screen = app.screen();
    let card_node = screen
        .layout("id:ext-source-viewer")?
        .ok_or("missing ext-source-viewer")?;
    let back_node = screen
        .layout("id:source-back-btn")?
        .ok_or("missing source-back-btn")?;
    let reload_node = screen
        .layout("id:source-reload-btn")?
        .ok_or("missing source-reload-btn")?;
    let open_node = screen
        .layout("id:source-open-dir-btn")?
        .ok_or("missing source-open-dir-btn")?;
    let card_right = card_node.bounds.origin.x + card_node.bounds.size.width;
    let card_bottom = card_node.bounds.origin.y + card_node.bounds.size.height;
    let back_right = back_node.bounds.origin.x + back_node.bounds.size.width;
    let reload_right = reload_node.bounds.origin.x + reload_node.bounds.size.width;
    let open_right = open_node.bounds.origin.x + open_node.bounds.size.width;
    assert!(
        back_node.bounds.origin.x < reload_node.bounds.origin.x
            && reload_right <= open_node.bounds.origin.x,
        "expected back on left, reload before open: back={:?}..{:?} reload={:?}..{:?} open={:?}..{:?}",
        back_node.bounds.origin.x,
        back_right,
        reload_node.bounds.origin.x,
        reload_right,
        open_node.bounds.origin.x,
        open_right
    );
    for (name, node) in [
        ("back", back_node),
        ("reload", reload_node),
        ("open", open_node),
    ] {
        let right = node.bounds.origin.x + node.bounds.size.width;
        let bottom = node.bounds.origin.y + node.bounds.size.height;
        assert!(
            !node.hidden
                && node.bounds.origin.x >= card_node.bounds.origin.x
                && right <= card_right
                && node.bounds.origin.y >= card_node.bounds.origin.y
                && bottom <= card_bottom,
            "header control `{name}` escaped card bounds: node={node:?} card={card_node:?}"
        );
    }

    // Open extension folder invokes backend with this extension ID.
    app.press("id:source-open-dir-btn")?;
    assert_eq!(
        state.lock().unwrap().opened_extension_folders,
        vec!["cloud.translate".to_owned()]
    );

    // Switch to second file tab, simulate external edit, click reload -> keeps tab & refreshes.
    app.press("id:source-tab-1")?;
    app.wait_for("text:/exports\\.v = 1;/")?;
    state
        .lock()
        .unwrap()
        .source_views
        .get_mut("cloud.translate")
        .unwrap()
        .files[1]
        .content = "exports.v = 2;".into();
    app.press("id:source-reload-btn")?;
    app.wait_for("text:/exports\\.v = 2;/")?;
    assert!(
        state
            .lock()
            .unwrap()
            .changes
            .iter()
            .any(|(k, v, en)| k == "refresh" && v.is_empty() && *en),
        "expected reload button to trigger backend refresh"
    );

    // Back button returns to extension settings modal.
    app.press("id:source-back-btn")?;
    app.wait_for_gone("id:ext-source-viewer", Duration::from_secs(1))?;
    app.wait_for("id:ext-settings-modal")?;
    Ok(())
}

#[test]
fn result_bubble_markdown_scroll_top_bar_and_pin_callback() -> Result<(), String> {
    let mut app = start_viewport::<mioclip_app::PopClipParityOverlayFixture>();
    app.wait_for("id:show-md-btn")?;

    app.press("id:show-md-btn")?;
    app.wait_for("id:result-bubble")?;
    app.wait_for("id:result-markdown-view")?;
    app.wait_for("id:result-paste-btn")?;
    app.wait_for("id:result-copy-btn")?;
    app.wait_for("id:result-pin-btn")?;
    app.wait_for("id:result-close-btn")?;

    // Header buttons sit above the body markdown view (top action bar).
    let screen = app.screen();
    let copy_layout = screen
        .layout("id:result-copy-btn")?
        .ok_or("missing result-copy-btn")?;
    let pin_layout = screen
        .layout("id:result-pin-btn")?
        .ok_or("missing result-pin-btn")?;
    let md_layout = screen
        .layout("id:result-markdown-view")?
        .ok_or("missing result-markdown-view")?;
    assert!(
        copy_layout.bounds.origin.y < md_layout.bounds.origin.y
            && pin_layout.bounds.origin.y < md_layout.bounds.origin.y,
        "expected top action bar above markdown body: copy={:?} pin={:?} md={:?}",
        copy_layout.bounds.origin.y,
        pin_layout.bounds.origin.y,
        md_layout.bounds.origin.y
    );

    // Pin passes the full un-truncated Markdown text (including final item).
    app.press("id:result-pin-btn")?;
    app.wait_for("text:/pinned:# Summary/")?;
    app.wait_for("text:/- Item 21/")?;

    app.press("id:result-close-btn")?;
    app.wait_for_gone("id:result-bubble", Duration::from_secs(1))?;
    Ok(())
}

#[test]
fn result_card_multi_event_select_toggle_canvas_svg_and_patch() -> Result<(), String> {
    use mioclip_app::ui::action_bar::{BarPlace, ResultBubbleState, result_bubble_with_card};
    use mioclip_app::ui::card_view::CardCallbacks;
    use mioclip_exec::card::{CardEventPayload, CardNodePatch, ResultCardDoc};
    use nsh_core::prelude::*;

    let raw_doc = serde_json::json!({
        "title": "STranslate Demo",
        "source": "hello",
        "width": 440,
        "maxHeight": 520,
        "frameless": true,
        "styles": {
            "badge": { "bg": "#007AFF", "color": "#FFFFFF", "radius": 6, "padding": [2, 6], "fontSize": 11 }
        },
        "state": { "engineGroup": "default" },
        "header": {
            "type": "row",
            "gap": "xs",
            "children": [
                {
                    "type": "select",
                    "id": "to",
                    "value": "zh-CN",
                    "options": [
                        { "label": "中文", "value": "zh-CN" },
                        { "label": "English", "value": "en" }
                    ]
                },
                { "type": "toggle", "id": "auto_speak", "label": "朗读", "checked": true, "variant": "pill" },
                { "type": "spacer" },
                {
                    "type": "button",
                    "id": "multi",
                    "icon": "<svg viewBox=\"0 0 24 24\"><path d=\"M5 12h14\"/></svg>",
                    "label": "操作",
                    "variant": "secondary",
                    "copy": "hello-copied",
                    "on": {
                        "rightClick": { "action": "alt_copy", "payload": { "mode": "raw" } }
                    }
                }
            ]
        },
        "blocks": [
            {
                "type": "group",
                "id": "bilibili",
                "title": "Bilibili",
                "collapsible": true,
                "children": [
                    { "type": "markdown", "text": "**你好**" }
                ]
            },
            {
                "type": "group",
                "id": "deepl",
                "title": "DeepL",
                "status": "error",
                "collapsible": true,
                "children": [
                    { "type": "text", "text": "凭证无效", "tone": "danger" },
                    { "type": "button", "id": "retry_deepl", "label": "重试", "action": "retry", "payload": "deepl", "variant": "secondary" }
                ]
            },
            { "type": "divider" },
            {
                "type": "canvas",
                "id": "overlay_demo",
                "height": 34,
                "children": [
                    { "type": "text", "text": "PRO", "rect": { "x": 4, "y": 4 }, "style": "badge" }
                ]
            }
        ]
    });
    let doc = serde_json::from_value::<ResultCardDoc>(raw_doc)
        .unwrap()
        .sanitize()
        .expect("sanitize demo card");
    let copied = Arc::new(Mutex::new(Vec::<String>::new()));
    let events = Arc::new(Mutex::new(Vec::<CardEventPayload>::new()));
    let copied_cb = Arc::clone(&copied);
    let events_cb = Arc::clone(&events);

    let fixture_id = register_test_fixture(move || {
        mioclip_app::i18n::set_language(1);
        let doc_sig = signal(doc.clone());
        let state = ResultBubbleState {
            x: 100.0,
            y: 80.0,
            rev: 1,
            place: BarPlace::Below,
            text: "hello".into(),
            ok: true,
            pastable: false,
            large: false,
            preview: true,
            image_svg: None,
            image_data_uri: None,
            image_file_path: None,
            image_size: None,
            bubble_id: 42,
            window: Default::default(),
            card: Some(doc.clone()),
            work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
        };
        let cp = Arc::clone(&copied_cb);
        let ev = Arc::clone(&events_cb);
        let doc_for_patch = doc_sig;
        let cbs = CardCallbacks {
            on_copy: Rc::new(move |t| cp.lock().unwrap().push(t)),
            on_paste: Rc::new(|_| {}),
            on_speak: Rc::new(|_, _| {}),
            on_audio: Rc::new(|_| {}),
            on_open_url: Rc::new(|_| {}),
            on_event: Rc::new(move |payload| {
                let is_retry = payload.action.as_deref() == Some("retry");
                ev.lock().unwrap().push(payload);
                if is_retry {
                    let patch: CardNodePatch = serde_json::from_value(serde_json::json!({
                        "status": "ok",
                        "children": [{ "type": "markdown", "text": "**DeepL OK**" }]
                    }))
                    .unwrap();
                    if let Some(mut d) = untracked(|| doc_for_patch.try_get()) {
                        let _ = d.apply_patch("deepl", patch);
                        let _ = doc_for_patch.try_set(d);
                    }
                }
            }),
            ..Default::default()
        };
        view()
            .p(px(16.0))
            .w(px(640.0))
            .h(px(600.0))
            .child(result_bubble_with_card(
                state,
                Some(doc_sig),
                Some(cbs),
                |_| {},
                |_| {},
                |_| {},
                || {},
                None,
            ))
            .into_element()
    });

    let mut app = Headless::start(desktop_config(windowed_root_with::<TestHost>(move || {
        TestHostProps { id: fixture_id }
    })))
    .expect("start card headless app");

    app.wait_for("id:result-bubble")?;
    app.wait_for("text:/Bilibili/")?;
    app.wait_for("text:/凭证无效/")?;
    app.wait_for("text:/PRO/")?;

    // 1. Toggle updates values dict and emits change event with default select value preserved.
    app.press("id:card-toggle-auto_speak")?;
    app.wait(Duration::from_millis(30))?;
    {
        let evs = events.lock().unwrap();
        let last = evs.last().expect("toggle event");
        assert_eq!(last.event, "change");
        assert_eq!(last.component, "toggle");
        assert_eq!(last.value, Some(serde_json::json!(false)));
        assert_eq!(last.values.get("to"), Some(&serde_json::json!("zh-CN")));
        assert_eq!(
            last.values.get("auto_speak"),
            Some(&serde_json::json!(false))
        );
    }

    // 2. Multi-event button: left click triggers built-in copy; right click triggers custom callback.
    app.press("id:card-btn-multi")?;
    app.wait(Duration::from_millis(20))?;
    assert_eq!(
        copied.lock().unwrap().as_slice(),
        &["hello-copied".to_owned()]
    );
    app.right_click("id:card-btn-multi")?;
    app.wait(Duration::from_millis(30))?;
    {
        let evs = events.lock().unwrap();
        let last = evs.last().expect("rightClick event");
        assert_eq!(last.event, "rightClick");
        assert_eq!(last.action.as_deref(), Some("alt_copy"));
        assert_eq!(last.payload, Some(serde_json::json!({ "mode": "raw" })));
    }

    // 3. Retry triggers live in-place patch on DeepL card while preserving Bilibili.
    app.press("id:card-btn-retry_deepl")?;
    app.wait_for("text:/DeepL OK/")?;
    assert!(app.screen().shows("Bilibili"));

    // 4. Collapsing Bilibili hides its body content.
    assert!(app.screen().shows("你好"));
    app.press("id:card-section-toggle-bilibili")?;
    app.wait_for_gone("text:/你好/", Duration::from_secs(1))?;
    Ok(())
}
