//! Pure Rust NSH frontend & native backend for MioClip.

pub mod backend;
pub mod i18n;
pub mod ui;
pub mod updater;
#[cfg(any(target_os = "windows", test))]
pub(crate) mod updater_elevated;

use std::{
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc, LazyLock, Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
};

use nsh_core::prelude::*;

use crate::{
    backend::{ActionOffer, AppBackend, AppSnapshot, LiveBackend},
    i18n::{set_language, t_owned},
    ui::{
        action_bar::{
            ActionBarState, BarPlace, ExitRequest, ExitVariant, SelectionBarController,
            action_toolbar, selection_bar_overlay,
        },
        controls::button_tooltip,
        icons::{IconName, icon},
        shell::{ShellConfig, mioclip_shell},
        startup_hud::startup_hud_surface,
        surface::text_primary,
        update_card::update_card,
    },
    updater::{NshUpdaterDriver, UpdateDriver, UpdatePriority, UpdaterController, wall_clock_ms},
};

#[native_module("mioclip-app")]
fn register_module(registry: &mut nsh_core::element::Registry) {
    registry.register::<App>();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Props)]
pub struct EmptyProps {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Props)]
pub struct TestHostProps {
    pub id: u64,
}

type BoxedFixtureFactory = Box<dyn FnOnce() -> AnyElement + Send>;

static TEST_FIXTURES: LazyLock<Mutex<HashMap<u64, BoxedFixtureFactory>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_TEST_FIXTURE_ID: AtomicU64 = AtomicU64::new(1);
static APP_INIT: Once = Once::new();

pub fn flush_on_exit() {
    backend::stats::flush_pending();
}

#[cfg(target_os = "macos")]
pub fn try_run_internal_ocr_worker() -> Option<i32> {
    backend::screen_ocr::try_run_internal_ocr_worker()
}

pub fn ensure_app_initialized() {
    APP_INIT.call_once(|| {
        backend::init_tracing();
        backend::init_panic_hook();
        backend::protocol::register_if_packaged();
        let _ = std::thread::Builder::new()
            .name("mioclip-part-gc".to_owned())
            .spawn(|| {
                let mut removed = 0usize;
                for dir in [
                    mioclip_runtime::settings::extension_data_dir(),
                    mioclip_runtime::settings::extension_cache_dir(),
                ]
                .into_iter()
                .flatten()
                {
                    removed =
                        removed.saturating_add(mioclip_exec::cleanup_stale_download_parts(&dir));
                }
                if removed > 0 {
                    tracing::info!(removed, "cleaned stale download .part files");
                }
            });
        #[cfg(target_os = "macos")]
        {
            mioclip_core::win::init_frontmost_observer();
            if !mioclip_core::win::accessibility_trusted() {
                let trusted = mioclip_core::win::prepare_and_request_accessibility_permission();
                tracing::info!(
                    trusted,
                    "requested macOS Accessibility permission on startup"
                );
            }
        }
    });
}

/// Live application entrypoint component.
#[component]
pub fn App() -> impl IntoElement {
    #[cfg(debug_assertions)]
    match nsh_core::storage::Storage::get_item("__mioclip_test_scene").as_deref() {
        Some("ui_engine") => {
            return crate::ui::test_scenes::ui_engine_test_window().into_element();
        }
        Some("ui_showcase") => {
            return crate::ui::test_scenes::ui_engine_showcase_window().into_element();
        }
        Some("ui_multitranslate") => {
            return crate::ui::test_scenes::multi_translate_showcase_window().into_element();
        }
        Some("ui_english_notebook") => {
            return crate::ui::test_scenes::english_notebook_showcase_window().into_element();
        }
        Some("ui_menu") => {
            return crate::ui::test_scenes::ui_menu_showcase_window().into_element();
        }
        Some("ui_v060_apis") => {
            return crate::ui::test_scenes::v060_apis_showcase_window().into_element();
        }
        _ => {}
    }
    ensure_app_initialized();
    mioclip_shell(ShellConfig {
        backend: Rc::new(LiveBackend),
        updater_driver: Arc::new(NshUpdaterDriver::default()),
        initial_tab: 0,
        headless_mode: false,
        check_ext_updates_on_startup: true,
    })
    .into_element()
}

/// Builds the full UI shell with an injected backend and update driver (for integration testing).
pub fn build_app_with_backend(
    backend: Rc<dyn AppBackend>,
    updater_driver: Arc<dyn UpdateDriver>,
    initial_tab: usize,
) -> impl IntoElement {
    mioclip_shell(ShellConfig {
        backend,
        updater_driver,
        initial_tab,
        headless_mode: true,
        check_ext_updates_on_startup: false,
    })
}

/// Builds the full UI shell with the one-shot startup extension update check enabled.
pub fn build_app_with_startup_ext_check(
    backend: Rc<dyn AppBackend>,
    updater_driver: Arc<dyn UpdateDriver>,
    initial_tab: usize,
) -> impl IntoElement {
    mioclip_shell(ShellConfig {
        backend,
        updater_driver,
        initial_tab,
        headless_mode: true,
        check_ext_updates_on_startup: true,
    })
}

/// Registers a `Send` element factory across threads for [`TestHost`], returning its unique ID.
pub fn register_test_fixture<E: IntoElement + 'static>(
    factory: impl FnOnce() -> E + Send + 'static,
) -> u64 {
    let id = NEXT_TEST_FIXTURE_ID.fetch_add(1, Ordering::Relaxed);
    TEST_FIXTURES
        .lock()
        .unwrap()
        .insert(id, Box::new(move || factory().into_element()));
    id
}

#[component]
pub fn TestHost(props: TestHostProps, _cx: Scope<NoEvent>) -> impl IntoElement {
    let id = props.id;
    let el = TEST_FIXTURES.lock().unwrap().remove(&id);
    match el {
        Some(f) => f(),
        None => view().into_element(),
    }
}

#[component]
pub fn AboutFixture(_props: EmptyProps, _cx: Scope<NoEvent>) -> impl IntoElement {
    set_language(1);
    let ctrl = UpdaterController::new(Arc::new(NshUpdaterDriver::default()), wall_clock_ms, || {
        UpdatePriority::Mirror
    });
    view()
        .p(px(16.0))
        .child(update_card(ctrl, || "mirror".to_owned(), Rc::new(|_| {})))
}

#[component]
pub fn ToolbarFixture(_props: EmptyProps, _cx: Scope<NoEvent>) -> impl IntoElement {
    set_language(1);
    let actions = vec![
        ActionOffer {
            title: "复制".to_owned(),
            icon: Some("copy".to_owned()),
            separator: false,
            deferred_wait: false,
            has_submenu: false,
            primary_action: false,
            submenu: Vec::new(),
        },
        ActionOffer {
            title: "搜索".to_owned(),
            icon: Some("search".to_owned()),
            separator: false,
            deferred_wait: false,
            has_submenu: false,
            primary_action: false,
            submenu: Vec::new(),
        },
    ];
    let pressed = signal(0_u64);
    view()
        .p(px(16.0))
        .gap(px(8.0))
        .child(action_toolbar(
            actions,
            true,
            || 1,
            Some("toolbar-preview"),
            None,
            None,
            move |_| {
                pressed.update(|n| *n += 1);
            },
        ))
        .child(text(move || format!("pressed:{}", pressed.get())))
}

#[component]
pub fn StartupHudFixture(_props: EmptyProps, _cx: Scope<NoEvent>) -> impl IntoElement {
    set_language(1);
    let opened = signal(false);
    view()
        .p(px(16.0))
        .gap(px(8.0))
        .child(startup_hud_surface(
            t_owned("Select text anywhere to show actions"),
            None,
            move || opened.set(true),
        ))
        .child(when(move || opened.get(), || text("hud-opened")))
}

#[component]
pub fn SelectionBarOverlayFixture(_props: EmptyProps, _cx: Scope<NoEvent>) -> impl IntoElement {
    set_language(1);
    let actions = signal(ActionBarState {
        x: 100.0,
        y: 100.0,
        rev: 1,
        place: BarPlace::Below,
        labels: vec![ActionOffer {
            title: "复制".to_owned(),
            icon: Some("copy".to_owned()),
            separator: false,
            deferred_wait: false,
            has_submenu: false,
            primary_action: false,
            submenu: Vec::new(),
        }],
        is_tools_bar: false,
        work_area: None,
    });
    let ctrl = SelectionBarController::new();
    let done = signal(false);
    view()
        .w(px(360.0))
        .h(px(140.0))
        .child(when(
            move || !done.get(),
            move || {
                let ctrl_inner = ctrl.clone();
                let ctrl_click = ctrl.clone();
                selection_bar_overlay(
                    actions,
                    signal(None),
                    signal(Vec::new()),
                    signal(false),
                    ctrl_inner,
                    || 1,
                    || 2,
                    || 1,
                    || 1.0,
                    move |_| {
                        ctrl_click.play_exit(ExitRequest {
                            delay_ms: Some(600),
                            variant: ExitVariant::Confirm,
                            place: BarPlace::Below,
                            confirm_text: Some("已复制".to_owned()),
                            on_done: Box::new(move || {
                                let _ = done.try_set(true);
                            }),
                        });
                    },
                    || {},
                    |_| {},
                    |_| {},
                    |_| {},
                    || {},
                )
            },
        ))
        .child(when(move || done.get(), || text("overlay-done")))
}

#[component]
pub fn PopClipParityOverlayFixture(_props: EmptyProps, _cx: Scope<NoEvent>) -> impl IntoElement {
    use crate::ui::action_bar::ResultBubbleState;
    set_language(1);
    let actions = signal(ActionBarState {
        x: 200.0,
        y: 120.0,
        rev: 1,
        place: BarPlace::Below,
        labels: vec![
            ActionOffer {
                title: "Quick Search".to_owned(),
                icon: Some("search".to_owned()),
                separator: false,
                deferred_wait: false,
                has_submenu: true,
                primary_action: true,
                submenu: vec![
                    crate::backend::MenuEntry {
                        id: 10,
                        title: "Bing".to_owned(),
                        icon: None,
                        separator: false,
                        deferred_wait: false,
                        primary_action: false,
                        children: Vec::new(),
                    },
                    crate::backend::MenuEntry {
                        id: 11,
                        title: "GitHub".to_owned(),
                        icon: None,
                        separator: false,
                        deferred_wait: false,
                        primary_action: false,
                        children: Vec::new(),
                    },
                ],
            },
            ActionOffer {
                title: "Cases".to_owned(),
                icon: Some("text:Aa".to_owned()),
                separator: true,
                deferred_wait: false,
                has_submenu: true,
                primary_action: false,
                submenu: vec![
                    crate::backend::MenuEntry {
                        id: 20,
                        title: "Upper".to_owned(),
                        icon: None,
                        separator: false,
                        deferred_wait: false,
                        primary_action: false,
                        children: Vec::new(),
                    },
                    crate::backend::MenuEntry {
                        id: 21,
                        title: "Lower".to_owned(),
                        icon: None,
                        separator: false,
                        deferred_wait: false,
                        primary_action: false,
                        children: Vec::new(),
                    },
                ],
            },
        ],
        is_tools_bar: false,
        work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
    });
    let result: Signal<Option<ResultBubbleState>> = signal(None);
    let open_path: Signal<Vec<usize>> = signal(Vec::new());
    let last_action: Signal<Option<u32>> = signal(None);
    let last_copied: Signal<String> = signal(String::new());
    let last_pasted: Signal<String> = signal(String::new());
    let last_pinned: Signal<String> = signal(String::new());
    let ctrl = SelectionBarController::new();
    let preview_lines = (0..15)
        .map(|i| format!("Line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let md_sample = format!(
        "# Summary\n\nThis has **bold** and `code`.\n\n{}",
        (0..22)
            .map(|i| format!("- Item {i}"))
            .collect::<Vec<_>>()
            .join("\n")
    );

    view()
        .w(px(640.0))
        .h(px(420.0))
        .gap(px(8.0))
        .child(
            view()
                .flex_row()
                .gap(px(8.0))
                .child(
                    nsh_base::button()
                        .test_id("show-large-btn")
                        .on_press(move || {
                            result.set(Some(ResultBubbleState {
                                x: 200.0,
                                y: 120.0,
                                rev: 2,
                                place: BarPlace::Below,
                                text: "408".to_owned(),
                                ok: true,
                                pastable: false,
                                large: true,
                                preview: false,
                                image_svg: None,
                                image_data_uri: None,
                                image_file_path: None,
                                image_size: None,
                                bubble_id: 0,
                                window: Default::default(),
                                ui_doc: None,
                                work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
                            }));
                        })
                        .child(text("ShowLarge")),
                )
                .child(
                    nsh_base::button()
                        .test_id("show-preview-btn")
                        .on_press(move || {
                            result.set(Some(ResultBubbleState {
                                x: 200.0,
                                y: 120.0,
                                rev: 3,
                                place: BarPlace::Below,
                                text: preview_lines.clone(),
                                ok: true,
                                pastable: true,
                                large: false,
                                preview: true,
                                image_svg: None,
                                image_data_uri: None,
                                image_file_path: None,
                                image_size: None,
                                bubble_id: 0,
                                window: Default::default(),
                                ui_doc: None,
                                work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
                            }));
                        })
                        .child(text("ShowPreview")),
                )
                .child(
                    nsh_base::button()
                        .test_id("show-fail-pill-btn")
                        .on_press(move || {
                            result.set(Some(ResultBubbleState {
                                x: 200.0,
                                y: 120.0,
                                rev: 4,
                                place: BarPlace::Below,
                                text: String::new(),
                                ok: false,
                                pastable: false,
                                large: false,
                                preview: false,
                                image_svg: None,
                                image_data_uri: None,
                                image_file_path: None,
                                image_size: None,
                                bubble_id: 0,
                                window: Default::default(),
                                ui_doc: None,
                                work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
                            }));
                        })
                        .child(text("ShowFailPill")),
                )
                .child(
                    nsh_base::button()
                        .test_id("show-md-btn")
                        .on_press(move || {
                            result.set(Some(ResultBubbleState {
                                x: 200.0,
                                y: 120.0,
                                rev: 5,
                                place: BarPlace::Below,
                                text: md_sample.clone(),
                                ok: true,
                                pastable: true,
                                large: false,
                                preview: true,
                                image_svg: None,
                                image_data_uri: None,
                                image_file_path: None,
                                image_size: None,
                                bubble_id: 0,
                                window: mioclip_exec::BubbleWindowOpts {
                                    show_pin: Some(true),
                                    ..Default::default()
                                },
                                ui_doc: None,
                                work_area: Some([0.0, 0.0, 1920.0, 1080.0]),
                            }));
                        })
                        .child(text("ShowMarkdown")),
                )
                .child(text(move || match last_action.get() {
                    Some(id) => format!("last-action:{id}"),
                    None => "last-action:none".to_owned(),
                }))
                .child(text(move || format!("copied:{}", last_copied.get())))
                .child(text(move || format!("pasted:{}", last_pasted.get())))
                .child(text(move || format!("pinned:{}", last_pinned.get()))),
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
            move |id| last_action.set(Some(id)),
            || {},
            move |payload| match payload {
                crate::ui::action_bar::ResultCopyPayload::Text(txt) => last_copied.set(txt),
                crate::ui::action_bar::ResultCopyPayload::Image { .. } => {
                    last_copied.set("[image]".to_owned())
                }
            },
            move |txt| last_pasted.set(txt),
            move |res| last_pinned.set(res.text),
            move || result.set(None),
        ))
}

#[component]
pub fn TooltipFixture(_props: EmptyProps, _cx: Scope<NoEvent>) -> impl IntoElement {
    set_language(1);
    view().p(px(24.0)).child(
        nsh_base::button()
            .test_id("tip-target")
            .tooltip(button_tooltip(t_owned("Copy")))
            .child(icon(IconName::Copy, 15.0, 1.8, text_primary))
            .child(text("TooltipTarget")),
    )
}

pub fn app_capabilities() -> nsh_core::access::Capabilities {
    let mut caps = nsh_core::access::Capabilities::all();
    // Local image previews (e.g. clipboard thumbnails) are validated by `mioclip-exec::media`.
    // In NSH, `"/"` expands to local drives only (never network shares) on Windows.
    caps.fs.read = vec!["/".into()];
    let mut win = nsh_core::access::WindowsGrant::default();
    win.overlay = true;
    caps.windows = Some(win);
    caps
}

pub fn default_test_snapshot() -> AppSnapshot {
    AppSnapshot::default()
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use nsh_core::{
        access::{Access, Capabilities},
        desktop::{
            Backdrop, WindowAttributes, WindowFrameStyle, WindowKind, WindowLevel,
            WindowPointerEvents,
        },
    };

    use super::app_capabilities;

    #[test]
    fn app_capabilities_allow_selection_bar_overlay() {
        let mut attrs = WindowAttributes::for_kind(WindowKind::Overlay);
        attrs.transparent = Some(true);
        attrs.shadow = Some(false);
        attrs.focusable = Some(false);
        attrs.activate = Some(false);
        attrs.taskbar = Some(false);
        attrs.resizable = Some(false);
        attrs.frame = Some(WindowFrameStyle::None);
        attrs.backdrop = Some(Backdrop::None);
        attrs.level = Some(WindowLevel::Floating);
        attrs.pointer_events = Some(WindowPointerEvents::BoxNone);

        let restricted = Access {
            declared: Capabilities::all(),
            granted: None,
        };
        assert!(
            restricted
                .check_window(WindowKind::Overlay, &attrs, 1)
                .is_err()
        );

        let allowed = Access {
            declared: app_capabilities(),
            granted: None,
        };
        assert!(allowed.check_window(WindowKind::Overlay, &attrs, 1).is_ok());

        attrs.pointer_events = Some(WindowPointerEvents::Auto);
        assert!(allowed.check_window(WindowKind::Overlay, &attrs, 1).is_ok());

        let mut pin_attrs = WindowAttributes::for_kind(WindowKind::Panel);
        pin_attrs.transparent = Some(true);
        pin_attrs.shadow = Some(false);
        pin_attrs.frame = Some(WindowFrameStyle::None);
        pin_attrs.backdrop = Some(Backdrop::None);
        pin_attrs.level = Some(WindowLevel::Floating);
        pin_attrs.taskbar = Some(false);
        pin_attrs.activate = Some(false);
        pin_attrs.focusable = Some(true);
        pin_attrs.movable = Some(true);
        pin_attrs.resizable = Some(false);
        assert!(
            allowed
                .check_window(WindowKind::Panel, &pin_attrs, 2)
                .is_ok()
        );

        let mut detached_attrs = pin_attrs;
        detached_attrs.level = Some(WindowLevel::Normal);
        detached_attrs.taskbar = Some(true);
        assert!(
            allowed
                .check_window(WindowKind::Panel, &detached_attrs, 3)
                .is_ok()
        );
    }

    #[test]
    fn embedded_app_icon_is_valid_png_data_uri() {
        let uri = crate::ui::sidebar::app_icon_uri();
        let encoded = uri
            .strip_prefix("data:image/png;base64,")
            .expect("app_icon_uri must be a PNG data URI");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("app_icon_uri must decode as valid base64");
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(!crate::ui::sidebar::app_icon().is_empty());
    }

    #[test]
    fn app_capabilities_allow_local_image_media_url() {
        let tmp = std::env::temp_dir().join(format!(
            "mioclip-media-cap-test-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        std::fs::write(&tmp, b"\x89PNG\r\n\x1a\n").unwrap();
        let _cleanup = Cleanup(tmp.clone());

        let access = Access {
            declared: app_capabilities(),
            granted: None,
        };
        let media_files = nsh_core::access::MediaFiles::new(
            &access,
            None,
            &nsh_core::access::TrustedPaths::default(),
            true,
        );
        assert!(
            access
                .media_url(tmp.to_str().unwrap(), None, Some(&media_files))
                .is_some(),
            "local image path must be allowed by app_capabilities()"
        );
    }

    #[test]
    fn nsh_json_capabilities_allow_local_image_media_url() {
        let raw = include_str!("../../../nsh.json");
        let root: serde_json::Value =
            serde_json::from_str(raw).expect("nsh.json must be valid JSON");
        let caps_val = root
            .get("capabilities")
            .expect("nsh.json must contain capabilities");
        let declared =
            Capabilities::from_json(caps_val).expect("nsh.json capabilities must parse cleanly");

        let access = Access {
            declared,
            granted: None,
        };
        let mut attrs = WindowAttributes::for_kind(WindowKind::Overlay);
        attrs.transparent = Some(true);
        attrs.shadow = Some(false);
        attrs.focusable = Some(false);
        attrs.activate = Some(false);
        attrs.taskbar = Some(false);
        attrs.resizable = Some(false);
        attrs.frame = Some(WindowFrameStyle::None);
        attrs.backdrop = Some(Backdrop::None);
        attrs.level = Some(WindowLevel::Floating);
        attrs.pointer_events = Some(WindowPointerEvents::BoxNone);
        assert!(
            access.check_window(WindowKind::Overlay, &attrs, 1).is_ok(),
            "nsh.json capabilities must allow Overlay windows"
        );

        let tmp = std::env::temp_dir().join(format!(
            "mioclip-nsh-json-media-test-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        std::fs::write(&tmp, b"\x89PNG\r\n\x1a\n").unwrap();
        let _cleanup = Cleanup(tmp.clone());

        let media_files = nsh_core::access::MediaFiles::new(
            &access,
            None,
            &nsh_core::access::TrustedPaths::default(),
            true,
        );
        assert!(
            access
                .media_url(tmp.to_str().unwrap(), None, Some(&media_files))
                .is_some(),
            "local image path must be allowed by nsh.json capabilities"
        );
    }
}
