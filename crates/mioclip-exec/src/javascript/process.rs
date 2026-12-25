//! Subprocess argument parsing, temporary HTML preview, and foreground handoff helpers.

use super::clean_path_candidate;

pub(super) fn open_temp_html(html: &str) -> bool {
    const MAX_PREVIEW_HTML_BYTES: usize = 512 * 1024;
    const MAX_PREVIEW_FILES: usize = 20;
    if html.trim().is_empty() || html.len() > MAX_PREVIEW_HTML_BYTES {
        return false;
    }
    let dir = std::env::temp_dir().join("mioclip-preview");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    if let Ok(read) = std::fs::read_dir(&dir) {
        let mut entries: Vec<_> = read
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                let mtime = meta.modified().ok()?;
                Some((mtime, e.path()))
            })
            .collect();
        if entries.len() >= MAX_PREVIEW_FILES {
            entries.sort_by_key(|(t, _)| *t);
            let remove_n = entries.len().saturating_sub(MAX_PREVIEW_FILES - 1);
            for (_, p) in entries.into_iter().take(remove_n) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = dir.join(format!("preview-{stamp}.html"));
    if std::fs::write(&path, html.as_bytes()).is_err() {
        return false;
    }
    crate::open::url(&path.to_string_lossy()).is_ok()
}

pub(super) fn allow_foreground_process() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        if let Err(e) = AllowSetForegroundWindow(ASFW_ANY) {
            tracing::warn!(error = %e, "AllowSetForegroundWindow(ASFW_ANY) failed");
            #[cfg(debug_assertions)]
            eprintln!("[mioclip] AllowSetForegroundWindow(ASFW_ANY) failed in js: {e}");
        }
    }
}

pub(super) fn parse_stdin(opts_json: &str) -> Option<String> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(opts_json) else {
        return None;
    };
    val.get("stdin").and_then(|v| v.as_str()).map(str::to_owned)
}

#[allow(dead_code)]
pub(super) fn resolve_macos_spawn_command(
    cmd: &str,
    args: &[String],
    is_app_bundle_dir: bool,
) -> (String, Vec<String>) {
    let trimmed = cmd.trim_end_matches('/');
    if is_app_bundle_dir && trimmed.to_ascii_lowercase().ends_with(".app") {
        let mut out = Vec::with_capacity(args.len() + 3);
        out.push("-a".to_owned());
        out.push(trimmed.to_owned());
        if !args.is_empty() {
            out.push("--args".to_owned());
            out.extend(args.iter().cloned());
        }
        return ("open".to_owned(), out);
    }
    (cmd.to_owned(), args.to_vec())
}

pub(super) fn parse_cwd(opts_json: &str) -> Option<String> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(opts_json) else {
        return None;
    };
    let raw = val.get("cwd").and_then(|v| v.as_str())?;
    let cleaned = clean_path_candidate(raw);
    if cleaned.is_empty() {
        return None;
    }
    let expanded = mioclip_ext::detect::expand_path(cleaned);
    (!expanded.trim().is_empty()).then_some(expanded)
}

#[cfg(windows)]
pub(super) fn parse_show_window(opts_json: &str) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(opts_json) else {
        return false;
    };
    val.get("showWindow")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| {
            !val.get("hideWindow")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        })
}

#[cfg(test)]
mod cross_platform_tests {
    use super::resolve_macos_spawn_command;

    #[test]
    fn macos_spawn_uses_open_for_app_bundles() {
        let (prog, args) = resolve_macos_spawn_command("/Applications/Bob.app/", &[], true);
        assert_eq!(prog, "open");
        assert_eq!(args, vec!["-a", "/Applications/Bob.app"]);

        let (prog, args) = resolve_macos_spawn_command(
            "/Applications/Demo.app",
            &["--translate".into(), "hi".into()],
            true,
        );
        assert_eq!(prog, "open");
        assert_eq!(
            args,
            vec![
                "-a",
                "/Applications/Demo.app",
                "--args",
                "--translate",
                "hi"
            ]
        );

        let (prog, args) =
            resolve_macos_spawn_command("/opt/homebrew/bin/jq", &[".".into()], false);
        assert_eq!(prog, "/opt/homebrew/bin/jq");
        assert_eq!(args, vec!["."]);
    }
}
