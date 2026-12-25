//! Shell-script actions.
//!
//! The contract is PopClip's, so a config written for it migrates as-is: the
//! text arrives through `POPCLIP_*` environment variables, `stdin` is a
//! template expanded the same way a URL would be, and the script's standard
//! output becomes the result that `after: paste-result` / `show-result`
//! act on. `MIOCLIP_*` spell the same variables for configs written natively.
//!
//! The interpreter is named in the config (`interpreter: powershell`). A
//! script that names none gets PowerShell on Windows, for the same reason
//! PopClip's default is `sh`: it is the shell that is simply *there*.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::Invocation;
use mioclip_ext::ScriptSource;

/// A script that produces no output in this long is abandoned. The user is
/// waiting with a bar in front of them; ten seconds is generosity.
const TIMEOUT: Duration = Duration::from_secs(10);

struct TempFileGuard(Option<PathBuf>);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub(super) fn run(
    source: &ScriptSource,
    interpreter: Option<&str>,
    stdin_template: Option<&str>,
    base: Option<&Path>,
    identifier: Option<&str>,
    inv: &Invocation<'_>,
) -> Result<Option<String>, crate::ExecError> {
    let (program, args, temp_script) = plan(source, interpreter, base)?;
    let _temp_guard = TempFileGuard(temp_script);

    let mut command = Command::new(&program);
    command.args(args);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    apply_unix_path(&mut command);

    // The variable set is PopClip's documented one, minus the values that
    // cannot exist here (HTML/RTF are macOS capture tiers). Present but empty
    // rather than absent, so a script's `[ -n "$POPCLIP_HTML" ]` behaves the
    // same way on both sides of the port.
    let mut vars: Vec<(String, String)> = vec![
        ("POPCLIP_TEXT".into(), inv.matched.into()),
        ("POPCLIP_FULLTEXT".into(), inv.full_text.into()),
        ("POPCLIP_HTML".into(), String::new()),
        ("POPCLIP_RTF".into(), String::new()),
        ("POPCLIP_MODIFIER_FLAGS".into(), modifier_flags(inv)),
        (
            "POPCLIP_ACTION_IDENTIFIER".into(),
            identifier.unwrap_or_default().into(),
        ),
        ("POPCLIP_BUNDLEIDENTIFIER".into(), inv.process.into()),
    ];
    if let Ok(encoded) = percent_encode(inv.matched) {
        vars.push(("POPCLIP_URLENCODED_TEXT".into(), encoded));
    }
    for (key, value) in &vars {
        // The native spellings mirror the ported ones, one-to-one.
        let native = key.replacen("POPCLIP", "MIOCLIP", 1);
        command.env(key, value);
        command.env(native, value);
    }
    // Options, PopClip-style: `POPCLIP_OPTION_<IDENTIFIER>`, uppercased.
    for (id, value) in inv.options {
        let name = format!("POPCLIP_OPTION_{}", id.to_ascii_uppercase());
        command.env(&name, value);
        command.env(name.replacen("POPCLIP", "MIOCLIP", 1), value);
    }

    command.stdin(std::process::Stdio::piped());
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());

    let mut child = command.spawn().map_err(|e| crate::ExecError::Spawn {
        program: program.display().to_string(),
        detail: e.to_string(),
    })?;

    // Concurrently drain stdout and stderr (bounded at 4 MiB each) over channels so
    // large outputs or grandchildren inheriting pipe handles never hang the worker.
    const MAX_SHELL_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
    let (out_tx, out_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let has_stdout = child.stdout.take().map(|out| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut b = Vec::new();
            let _ = out.take(MAX_SHELL_OUTPUT_BYTES).read_to_end(&mut b);
            let _ = out_tx.send(b);
        });
    });

    let (err_tx, err_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let has_stderr = child.stderr.take().map(|err| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut b = Vec::new();
            let _ = err.take(MAX_SHELL_OUTPUT_BYTES).read_to_end(&mut b);
            let _ = err_tx.send(b);
        });
    });

    // Write to stdin asynchronously in a separate thread so writing large inputs
    // never blocks against a streaming child process that writes to stdout before finishing reading.
    let stdin_handle = child.stdin.take().map(|mut stdin| {
        let bytes = if let Some(template) = stdin_template {
            mioclip_ext::url::expand(
                template,
                inv.matched,
                inv.options,
                mioclip_ext::UrlFlags::default(),
            )
            .into_bytes()
        } else {
            Vec::new()
        };
        std::thread::spawn(move || {
            if !bytes.is_empty() {
                use std::io::Write;
                let _ = stdin.write_all(&bytes);
            }
            drop(stdin);
        })
    });

    let status = wait(&mut child)?;

    let drain = |rx: std::sync::mpsc::Receiver<Vec<u8>>, active: bool| -> Vec<u8> {
        if !active {
            return Vec::new();
        }
        let grace_end = Instant::now() + Duration::from_millis(200);
        loop {
            if let Ok(bytes) = rx.try_recv() {
                return bytes;
            }
            if crate::is_cancelled() || Instant::now() >= grace_end {
                return Vec::new();
            }
            match rx.recv_timeout(Duration::from_millis(15)) {
                Ok(bytes) => return bytes,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Vec::new(),
            }
        }
    };
    let stdout = drain(out_rx, has_stdout.is_some());
    let stderr = drain(err_rx, has_stderr.is_some());
    drop(stdin_handle);

    let stderr_text = String::from_utf8_lossy(&stderr).trim().to_string();
    if !status.success() {
        let detail = if stderr_text.is_empty() {
            None
        } else {
            Some(stderr_text)
        };
        return Err(crate::ExecError::ScriptStatus {
            code: status.code().unwrap_or(-1),
            detail,
        });
    }
    if !stderr_text.is_empty() && mioclip_core::diag_log::is_verbose() {
        let scope = format!(
            "ext:{}",
            crate::current_extension_id().unwrap_or_else(|| "shell".into())
        );
        mioclip_core::diag_log::info(&scope, &format!("stderr: {stderr_text}"));
    }

    let text = String::from_utf8_lossy(&stdout);
    let trimmed = text.trim();
    Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
}

#[allow(dead_code)]
pub(crate) fn augmented_unix_path(
    existing: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
    is_macos: bool,
) -> std::ffi::OsString {
    let mut entries: Vec<String> = Vec::new();
    let mut push_unique = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !entries.iter().any(|e| e == trimmed) {
            entries.push(trimmed.to_owned());
        }
    };

    if let Some(existing) = existing {
        for part in existing.to_string_lossy().split(':') {
            push_unique(part);
        }
    }

    let home_bin = home
        .map(|h| h.to_string_lossy())
        .map(|h| h.trim_end_matches('/').to_owned())
        .filter(|h| !h.is_empty())
        .map(|h| format!("{h}/.local/bin"));

    if is_macos {
        for dir in [
            "/opt/homebrew/bin",
            "/opt/homebrew/sbin",
            "/usr/local/bin",
            "/usr/local/sbin",
        ] {
            push_unique(dir);
        }
        if let Some(ref hb) = home_bin {
            push_unique(hb);
        }
        for dir in ["/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
            push_unique(dir);
        }
    } else {
        push_unique("/usr/local/bin");
        if let Some(ref hb) = home_bin {
            push_unique(hb);
        }
        push_unique("/usr/bin");
        push_unique("/bin");
    }

    std::ffi::OsString::from(entries.join(":"))
}

#[cfg(not(windows))]
pub(crate) fn apply_unix_path(command: &mut Command) {
    let path = augmented_unix_path(
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("HOME").as_deref(),
        cfg!(target_os = "macos"),
    );
    command.env("PATH", path);
}

fn is_posix_shell(lower: &str) -> bool {
    matches!(lower, "sh" | "bash" | "zsh")
        || lower.ends_with("/sh")
        || lower.ends_with("/bash")
        || lower.ends_with("/zsh")
}

/// Resolves `(program, extra_args, inline_suffix)` for a shell script interpreter
/// on Windows (`is_windows = true`) or macOS/Linux (`is_windows = false`).
fn resolve_interpreter_for(
    interpreter: Option<&str>,
    is_windows: bool,
) -> (String, Vec<&'static str>, &'static str) {
    let raw = interpreter.map(str::trim).filter(|s| !s.is_empty());
    let Some(raw) = raw else {
        return if is_windows {
            (
                "powershell.exe".into(),
                vec!["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"],
                ".ps1",
            )
        } else {
            ("/bin/sh".into(), vec![], ".sh")
        };
    };
    let lower = raw.to_ascii_lowercase();
    if is_windows {
        match lower.as_str() {
            "powershell" | "powershell.exe" => (
                "powershell.exe".into(),
                vec!["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"],
                ".ps1",
            ),
            "pwsh" | "pwsh.exe" => (
                "pwsh.exe".into(),
                vec!["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"],
                ".ps1",
            ),
            "cmd" | "cmd.exe" => ("cmd.exe".into(), vec!["/c"], ".cmd"),
            "python" | "python3" => ("python.exe".into(), vec![], ".py"),
            "node" => ("node.exe".into(), vec![], ".js"),
            other if is_posix_shell(other) => (raw.into(), vec![], ".sh"),
            _ => (raw.into(), vec![], ".ps1"),
        }
    } else {
        match lower.as_str() {
            "sh" => ("/bin/sh".into(), vec![], ".sh"),
            other if is_posix_shell(other) => (raw.into(), vec![], ".sh"),
            "pwsh" | "pwsh.exe" => ("pwsh".into(), vec!["-NoProfile", "-File"], ".ps1"),
            "python" | "python3" => (lower, vec![], ".py"),
            "node" => ("node".into(), vec![], ".js"),
            _ => (raw.into(), vec![], ".sh"),
        }
    }
}

/// Resolve interpreter, arguments and script path.
///
/// Inline scripts are written to a temporary file — passing them via `-Command`
/// or stdin would re-quote them through yet another layer of syntax, and
/// quoting through two shells is how scripts break only on Tuesdays.
fn plan(
    source: &ScriptSource,
    interpreter: Option<&str>,
    base: Option<&Path>,
) -> Result<(PathBuf, Vec<String>, Option<PathBuf>), crate::ExecError> {
    let (program, extra, suffix) = resolve_interpreter_for(interpreter, cfg!(windows));
    let (script, temp_script) = match source {
        ScriptSource::Inline(code) => {
            let path = std::env::temp_dir().join(format!("mioclip-{}-{suffix}", unique_name()));
            std::fs::write(&path, code).map_err(|e| crate::ExecError::Io(e.to_string()))?;
            (path.clone(), Some(path))
        }
        ScriptSource::File(name) => {
            let path = crate::resolve_script_file(base, name)?;
            (path, None)
        }
    };

    let args = extra
        .into_iter()
        .map(String::from)
        .chain([script.to_string_lossy().into_owned()])
        .collect();
    Ok((PathBuf::from(program), args, temp_script))
}

/// Wait for the child, with a timeout enforced by polling — the standard
/// library has no blocking wait with a deadline, and a script that hangs must
/// not hang the action thread with it.
fn wait(child: &mut std::process::Child) -> Result<std::process::ExitStatus, crate::ExecError> {
    let started = Instant::now();
    loop {
        if crate::is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(crate::ExecError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                if started.elapsed() > TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(crate::ExecError::ScriptTimeout);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(crate::ExecError::Io(e.to_string())),
        }
    }
}

/// A per-process counter for temp-file names — unique without being
/// predictable enough to matter.
fn unique_name() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(1);
    std::process::id() ^ COUNTER.fetch_add(1, Ordering::Relaxed)
}

fn modifier_flags(inv: &Invocation<'_>) -> String {
    // PopClip packs these into a Carbon-style mask; only the one bit scripts
    // branch on (option/Alt) is meaningful here.
    if inv.modifiers.alt { "1" } else { "0" }.to_string()
}

/// Percent-encode for `POPCLIP_URLENCODED_TEXT`, using the same rules as the
/// URL tier's query encoding.
fn percent_encode(text: &str) -> Result<String, ()> {
    let mut out = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod cross_platform_tests {
    use super::resolve_interpreter_for;

    #[test]
    fn resolves_windows_interpreters_and_suffixes() {
        assert_eq!(
            resolve_interpreter_for(None, true),
            (
                "powershell.exe".into(),
                vec!["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"],
                ".ps1"
            )
        );
        assert_eq!(
            resolve_interpreter_for(Some("pwsh"), true),
            (
                "pwsh.exe".into(),
                vec!["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"],
                ".ps1"
            )
        );
        assert_eq!(
            resolve_interpreter_for(Some("cmd"), true),
            ("cmd.exe".into(), vec!["/c"], ".cmd")
        );
        assert_eq!(
            resolve_interpreter_for(Some("python3"), true),
            ("python.exe".into(), vec![], ".py")
        );
        assert_eq!(
            resolve_interpreter_for(Some("node"), true),
            ("node.exe".into(), vec![], ".js")
        );
        assert_eq!(
            resolve_interpreter_for(Some("bash"), true),
            ("bash".into(), vec![], ".sh")
        );
    }

    #[test]
    fn resolves_unix_interpreters_and_suffixes() {
        assert_eq!(
            resolve_interpreter_for(None, false),
            ("/bin/sh".into(), vec![], ".sh")
        );
        assert_eq!(
            resolve_interpreter_for(Some("sh"), false),
            ("/bin/sh".into(), vec![], ".sh")
        );
        assert_eq!(
            resolve_interpreter_for(Some("/bin/zsh"), false),
            ("/bin/zsh".into(), vec![], ".sh")
        );
        assert_eq!(
            resolve_interpreter_for(Some("bash"), false),
            ("bash".into(), vec![], ".sh")
        );
        assert_eq!(
            resolve_interpreter_for(Some("pwsh"), false),
            ("pwsh".into(), vec!["-NoProfile", "-File"], ".ps1")
        );
        assert_eq!(
            resolve_interpreter_for(Some("python"), false),
            ("python".into(), vec![], ".py")
        );
        assert_eq!(
            resolve_interpreter_for(Some("python3"), false),
            ("python3".into(), vec![], ".py")
        );
        assert_eq!(
            resolve_interpreter_for(Some("node"), false),
            ("node".into(), vec![], ".js")
        );
        assert_eq!(
            resolve_interpreter_for(Some("/usr/local/bin/custom"), false),
            ("/usr/local/bin/custom".into(), vec![], ".sh")
        );
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn invocation<'a>(matched: &'a str, options: &'a HashMap<String, String>) -> Invocation<'a> {
        Invocation {
            full_text: matched,
            matched,
            html: None,
            markdown: None,
            options,
            boolean_options: None,
            number_options: None,
            item: None,
            modifiers: mioclip_ext::keycombo::Modifiers::default(),
            can_paste: false,
            can_cut: false,
            app_name: "tests",
            process: "tests.exe",
            copy_shortcut: Default::default(),
            paste_shortcut: Default::default(),
            paste_settle_ms: None,
        }
    }

    #[test]
    fn an_inline_powershell_script_sees_the_text_and_returns_its_output() {
        #[cfg(windows)]
        let script = "Write-Output (\"[$env:POPCLIP_TEXT] from \" + $env:POPCLIP_BUNDLEIDENTIFIER + \" alt=\" + $env:POPCLIP_MODIFIER_FLAGS)";
        #[cfg(not(windows))]
        let script = "printf '[%s] from %s alt=%s\\n' \"$POPCLIP_TEXT\" \"$POPCLIP_BUNDLEIDENTIFIER\" \"$POPCLIP_MODIFIER_FLAGS\"";
        let source = ScriptSource::Inline(script.into());
        let options = HashMap::new();
        let inv = invocation("hello", &options);
        let result =
            run(&source, None, None, None, Some("test-id"), &inv).expect("the script runs");
        assert_eq!(result.as_deref(), Some("[hello] from tests.exe alt=0"));
    }

    #[test]
    fn a_script_file_resolves_against_the_package_root() {
        let dir = std::env::temp_dir().join("mioclip_exec_script_test");
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(windows)]
        let (file_name, content) = ("echo.ps1", "Write-Output $env:MIOCLIP_TEXT");
        #[cfg(not(windows))]
        let (file_name, content) = ("echo.sh", "printf '%s\\n' \"$MIOCLIP_TEXT\"");
        std::fs::write(dir.join(file_name), content).unwrap();

        let source = ScriptSource::File(file_name.into());
        let options = HashMap::new();
        let inv = invocation("from-file", &options);
        let result = run(&source, None, None, Some(&dir), None, &inv).expect("the script runs");
        assert_eq!(result.as_deref(), Some("from-file"));
    }

    #[test]
    fn a_failing_script_reports_its_status() {
        let source = ScriptSource::Inline("exit 3".into());
        let options = HashMap::new();
        let err = run(&source, None, None, None, None, &invocation("x", &options)).unwrap_err();
        assert!(matches!(
            err,
            crate::ExecError::ScriptStatus { code: 3, .. }
        ));
    }

    #[test]
    fn a_large_stdin_streams_without_deadlock() {
        // Create 128KB payload to exceed the OS pipe buffer capacity.
        // Note: Payload is ASCII so UTF-16 code units in PowerShell ($txt.Length) match Rust byte count (.len()).
        let large_text = "line with some text content\r\n".repeat(4500);
        let options = HashMap::new();
        let expected_len = mioclip_ext::url::expand(
            "{popclip text}",
            &large_text,
            &options,
            mioclip_ext::UrlFlags::default(),
        )
        .len()
        .to_string();

        #[cfg(windows)]
        let script = "$txt = [Console]::In.ReadToEnd(); Write-Output $txt.Length";
        #[cfg(not(windows))]
        let script = "wc -c | tr -d ' '";
        let source = ScriptSource::Inline(script.into());
        let inv = invocation(&large_text, &options);
        let result = run(&source, None, Some("{popclip text}"), None, None, &inv)
            .expect("large stdin stream completes without pipe deadlock");
        assert_eq!(result.as_deref(), Some(expected_len.as_str()));
    }

    #[test]
    fn shell_stderr_on_success_is_recorded_in_diag_log() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let log_path = std::env::temp_dir()
            .join(format!("mioclip_shell_stderr_{nanos}"))
            .join("diagnostic.log");
        mioclip_core::diag_log::init_for_path(log_path.clone());
        mioclip_core::diag_log::set_verbose(true);

        #[cfg(windows)]
        let script = "[Console]::Error.WriteLine('shell-diag-stderr'); Write-Output 'ok'";
        #[cfg(not(windows))]
        let script = "echo shell-diag-stderr >&2; echo ok";
        let options = HashMap::new();
        let inv = invocation("hi", &options);
        let result = crate::with_extension_scope(None, None, None, "demo.shell".to_owned(), || {
            run(
                &ScriptSource::Inline(script.into()),
                None,
                None,
                None,
                None,
                &inv,
            )
        })
        .expect("script should succeed");
        assert_eq!(result.as_deref(), Some("ok"));
        mioclip_core::diag_log::flush_log_file(&log_path);
        mioclip_core::diag_log::set_verbose(false);

        let content = std::fs::read_to_string(&log_path).unwrap();
        assert!(content.contains("[ext:demo.shell] stderr: shell-diag-stderr"));
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
    }

    #[test]
    fn augmented_unix_path_adds_homebrew_and_local_bin_without_dupes() {
        let mac = augmented_unix_path(
            Some(std::ffi::OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin")),
            Some(std::ffi::OsStr::new("/Users/demo")),
            true,
        );
        let mac_s = mac.to_string_lossy();
        assert_eq!(
            mac_s,
            "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/local/sbin:/Users/demo/.local/bin"
        );

        let mac_existing = augmented_unix_path(
            Some(std::ffi::OsStr::new(
                "/opt/homebrew/bin:/usr/bin:/opt/homebrew/bin",
            )),
            None,
            true,
        );
        assert!(
            mac_existing
                .to_string_lossy()
                .starts_with("/opt/homebrew/bin:/usr/bin:")
        );
        assert_eq!(
            mac_existing
                .to_string_lossy()
                .split(':')
                .filter(|p| *p == "/opt/homebrew/bin")
                .count(),
            1
        );

        let linux = augmented_unix_path(
            Some(std::ffi::OsStr::new("/usr/bin")),
            Some(std::ffi::OsStr::new("/home/demo")),
            false,
        );
        assert_eq!(
            linux.to_string_lossy(),
            "/usr/bin:/usr/local/bin:/home/demo/.local/bin:/bin"
        );
    }
}
