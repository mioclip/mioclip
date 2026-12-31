//! Standalone Pure Rust NSH entrypoint for MioClip.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
fn main() -> impl std::process::Termination {
    use nsh_core::platform::Appearance;
    use nsh_platform_windows::{AppOptions, AppSource, Limits, Root, run_app};

    if let Some(code) = mioclip_app::updater::maybe_run_elevated_update_cli() {
        std::process::exit(code);
    }

    mioclip_app::ensure_app_initialized();
    nsh_core::restart::remember_program();

    let root = Root::of::<mioclip_app::App>()
        .app_id("com.unifan.mioclip")
        .url_schemes(["mioclip", "file"])
        .capabilities(mioclip_app::app_capabilities());

    let res = run_app(
        AppSource::Rust(root),
        AppOptions {
            title: "MioClip".to_owned(),
            app_id: "com.unifan.mioclip".to_owned(),
            size: (960, 660),
            appearance: Appearance::System,
            limits: Limits::standalone(),
            single_instance: true,
            login_item: true,
            notifications: true,
            ..Default::default()
        },
    );
    mioclip_app::flush_on_exit();
    res
}

#[cfg(target_os = "macos")]
fn macos_dev_icon_path() -> Option<std::path::PathBuf> {
    // Packaged .app bundles supply their native AppIcon.icns via Info.plist.
    if std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(str::to_owned))
        .is_some_and(|s| s.contains(".app/Contents/MacOS/"))
    {
        return None;
    }
    let bytes = include_bytes!("../../../icon.png");
    let path = std::env::temp_dir().join("mioclip-app-icon.png");
    let already_current = std::fs::metadata(&path)
        .map(|m| m.len() == bytes.len() as u64)
        .unwrap_or(false);
    if !already_current && std::fs::write(&path, bytes).is_err() {
        return None;
    }
    Some(path)
}

#[cfg(target_os = "macos")]
fn main() -> impl std::process::Termination {
    if let Some(code) = mioclip_app::try_run_internal_ocr_worker() {
        std::process::exit(code);
    }

    use nsh_core::platform::Appearance;
    use nsh_platform_macos::{AppOptions, AppSource, Limits, Root, run_app};

    mioclip_app::ensure_app_initialized();
    nsh_core::restart::remember_program();

    let root = Root::of::<mioclip_app::App>()
        .app_id("com.unifan.mioclip")
        .url_schemes(["mioclip", "file"])
        .capabilities(mioclip_app::app_capabilities());

    let res = run_app(
        AppSource::Rust(root),
        AppOptions {
            title: "MioClip".to_owned(),
            app_id: "com.unifan.mioclip".to_owned(),
            icon: macos_dev_icon_path(),
            size: (960, 660),
            appearance: Appearance::System,
            limits: Limits::standalone(),
            keep_alive_on_close: true,
            login_item: true,
            notifications: true,
            ..Default::default()
        },
    );
    mioclip_app::flush_on_exit();
    res
}

#[cfg(target_os = "linux")]
fn main() -> impl std::process::Termination {
    use nsh_core::platform::Appearance;
    use nsh_platform_linux::{AppOptions, AppSource, Limits, Root, run_app};

    mioclip_app::ensure_app_initialized();
    nsh_core::restart::remember_program();

    let root = Root::of::<mioclip_app::App>()
        .app_id("com.unifan.mioclip")
        .url_schemes(["mioclip", "file"])
        .capabilities(mioclip_app::app_capabilities());

    let res = run_app(
        AppSource::Rust(root),
        AppOptions {
            title: "MioClip".to_owned(),
            app_id: "com.unifan.mioclip".to_owned(),
            size: (960, 660),
            appearance: Appearance::System,
            limits: Limits::standalone(),
            single_instance: true,
            login_item: true,
            notifications: true,
            schemes: vec!["mioclip".to_owned()],
            ..Default::default()
        },
    );
    mioclip_app::flush_on_exit();
    res
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
compile_error!("mioclip-app currently targets Windows, macOS, and Linux.");
