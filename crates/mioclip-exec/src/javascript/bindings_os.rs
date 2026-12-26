//! OS, clipboard, paste, open URL/path, key press, and subprocess bindings.

#[cfg(target_os = "macos")]
use std::path::Path;
use std::process::Command;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use rquickjs::{Ctx, Function, Object};

use crate::{ExecError, Invocation, send};

#[cfg(windows)]
use super::process::parse_show_window;
#[cfg(target_os = "macos")]
use super::process::resolve_macos_spawn_command;
use super::process::{allow_foreground_process, parse_cwd, parse_stdin};

pub(super) fn register_os_and_process_bindings<'js>(
    ctx: &Ctx<'js>,
    globals: &Object<'js>,
    inv: &Invocation<'_>,
    deadline_ms: &Arc<AtomicU64>,
    started: Instant,
) -> Result<(), ExecError> {
    let deadline_ms = Arc::clone(deadline_ms);
    let _ = &deadline_ms;
    let _ = started;

    // 1. Native open URL
    let open_url_fn = Function::new(ctx.clone(), |url: String| -> bool {
        crate::open::url(&url).is_ok()
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_open_url", open_url_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 1b. Native open local path (optional reveal in default file manager, non-blocking)
    let open_path_fn = Function::new(ctx.clone(), |path: String, reveal: bool| -> bool {
        if reveal {
            crate::open::reveal_in_default_manager(&path)
        } else {
            crate::open::path_in_default_app(&path)
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_open_path", open_path_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 2. Native key press
    let press_key_fn = Function::new(ctx.clone(), |combo_str: String| -> bool {
        match mioclip_ext::keycombo::parse_step(&combo_str) {
            Ok((step, _warnings)) => {
                let unresolved = send::play(&[step]);
                unresolved == 0
            }
            Err(_) => false,
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_press_key", press_key_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 4. Native clipboard write & read
    let clip_write_fn = Function::new(ctx.clone(), |text: String| -> bool {
        mioclip_core::capture::clipboard::write_text(&text)
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_clip_write", clip_write_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let clip_read_fn = Function::new(ctx.clone(), || -> String {
        mioclip_core::capture::clipboard::read_text().unwrap_or_default()
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_clip_read", clip_read_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 5. Native paste honoring rule-configured paste shortcut
    let paste_shortcut = inv.paste_shortcut;
    let paste_fn = Function::new(ctx.clone(), move |text: String| -> bool {
        if !text.is_empty() {
            mioclip_core::capture::clipboard::write_text(&text);
        }
        let chord = crate::steps::paste_chord(paste_shortcut);
        let unresolved = send::play(&[chord]);
        unresolved == 0
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_paste", paste_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 6. Native run: executes command with concurrent pipe reading to prevent buffer deadlock
    let run_deadline = Arc::clone(&deadline_ms);
    let run_fn = Function::new(
            ctx.clone(),
            move |cmd: String, args_json: String, opts_json: String| -> String {
                if started.elapsed().as_millis() as u64 >= run_deadline.load(Ordering::Relaxed) {
                    return serde_json::json!({
                        "stdout": "",
                        "stderr": "Execution deadline exceeded before process could start",
                        "code": -1
                    })
                    .to_string();
                }

                #[cfg(windows)]
                let show_window = parse_show_window(&opts_json);
                let stdin_text = parse_stdin(&opts_json);
                let mut command = Command::new(&cmd);
                if let Some(cwd) = parse_cwd(&opts_json) {
                    command.current_dir(cwd);
                }
                command.stdin(if stdin_text.is_some() {
                    std::process::Stdio::piped()
                } else {
                    std::process::Stdio::null()
                });
                command.stdout(std::process::Stdio::piped());
                command.stderr(std::process::Stdio::piped());

                #[cfg(windows)]
                if !show_window {
                    use std::os::windows::process::CommandExt;
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    command.creation_flags(CREATE_NO_WINDOW);
                }
                #[cfg(not(windows))]
                crate::shell::apply_unix_path(&mut command);

                if let Ok(args_list) = serde_json::from_str::<Vec<String>>(&args_json) {
                    tracing::info!(cmd = %cmd, args_count = args_list.len(), "executing subprocess from JS");
                    tracing::trace!(cmd = %cmd, args = ?args_list, "subprocess arguments");
                    command.args(args_list);
                } else {
                    tracing::info!(cmd = %cmd, "executing subprocess from JS");
                }

                let mut child = match command.spawn() {
                    Ok(c) => c,
                    Err(e) => {
                        tracing::warn!(cmd = %cmd, error = %e, "failed to spawn subprocess from JS");
                        return serde_json::json!({
                            "stdout": "",
                            "stderr": e.to_string(),
                            "code": -1
                        })
                        .to_string();
                    }
                };

                let stdin_handle = stdin_text.and_then(|text| {
                    child.stdin.take().and_then(|mut stdin| {
                        std::thread::Builder::new()
                            .name("js-run-stdin".to_owned())
                            .spawn(move || {
                                use std::io::Write;
                                let _ = stdin.write_all(text.as_bytes());
                            })
                            .ok()
                    })
                });

                // Asynchronously drain stdout and stderr to avoid filling the OS pipe buffer.
                // Deliver over channels so a grandchild inheriting the pipe write-end after
                // the direct child exits can never hang the worker thread past deadline/cancel.
                const MAX_RUN_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
                let (out_tx, out_rx) = std::sync::mpsc::channel::<Vec<u8>>();
                let has_stdout = child.stdout.take().and_then(|out| {
                    std::thread::Builder::new()
                        .name("js-run-stdout".to_owned())
                        .spawn(move || {
                            use std::io::Read;
                            let mut b = Vec::new();
                            let _ = out.take(MAX_RUN_OUTPUT_BYTES).read_to_end(&mut b);
                            let _ = out_tx.send(b);
                        })
                        .ok()
                });

                let (err_tx, err_rx) = std::sync::mpsc::channel::<Vec<u8>>();
                let has_stderr = child.stderr.take().and_then(|err| {
                    std::thread::Builder::new()
                        .name("js-run-stderr".to_owned())
                        .spawn(move || {
                            use std::io::Read;
                            let mut b = Vec::new();
                            let _ = err.take(MAX_RUN_OUTPUT_BYTES).read_to_end(&mut b);
                            let _ = err_tx.send(b);
                        })
                        .ok()
                });

                // Poll child process completion with 10ms ticks until deadline or cancel
                let status_res = loop {
                    if crate::is_cancelled() {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err("Command execution cancelled".to_string());
                    }
                    match child.try_wait() {
                        Ok(Some(status)) => break Ok(status),
                        Ok(None) => {
                            if started.elapsed().as_millis() as u64
                                >= run_deadline.load(Ordering::Relaxed)
                            {
                                let _ = child.kill();
                                let _ = child.wait();
                                break Err("Command execution timed out after exceeding 10s script limit".to_string());
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(e) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break Err(e.to_string());
                        }
                    }
                };

                let drain_pipe = |rx: std::sync::mpsc::Receiver<Vec<u8>>, active: bool| -> Vec<u8> {
                    if !active {
                        return Vec::new();
                    }
                    let grace_end =
                        Instant::now() + Duration::from_millis(200);
                    loop {
                        if let Ok(bytes) = rx.try_recv() {
                            return bytes;
                        }
                        if crate::is_cancelled()
                            || Instant::now() >= grace_end
                            || started.elapsed().as_millis() as u64
                                >= run_deadline.load(Ordering::Relaxed)
                        {
                            return Vec::new();
                        }
                        match rx.recv_timeout(Duration::from_millis(15)) {
                            Ok(bytes) => return bytes,
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                                return Vec::new();
                            }
                        }
                    }
                };

                let (stdout_bytes, stderr_bytes) = if status_res.is_ok() {
                    let out = drain_pipe(out_rx, has_stdout.is_some());
                    let err = drain_pipe(err_rx, has_stderr.is_some());
                    (out, err)
                } else {
                    (Vec::new(), Vec::new())
                };
                drop(stdin_handle);

                match status_res {
                    Ok(status) => {
                        let code = status.code().unwrap_or(-1);
                        tracing::info!(cmd = %cmd, code = code, "subprocess finished");
                        serde_json::json!({
                            "stdout": String::from_utf8_lossy(&stdout_bytes).to_string(),
                            "stderr": String::from_utf8_lossy(&stderr_bytes).to_string(),
                            "code": code
                        })
                        .to_string()
                    }
                    Err(err_msg) => {
                        tracing::warn!(cmd = %cmd, error = %err_msg, "subprocess error");
                        serde_json::json!({
                            "stdout": "",
                            "stderr": err_msg,
                            "code": -1
                        })
                        .to_string()
                    }
                }
            },
        )
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_run", run_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 6b. Native spawn: launches detached GUI/CLI processes without blocking or stealing focus
    let spawn_fn = Function::new(
            ctx.clone(),
            move |cmd: String, args_json: String, opts_json: String| -> String {
                #[cfg(windows)]
                let show_window = parse_show_window(&opts_json);
                let stdin_text = parse_stdin(&opts_json);
                let args_list: Vec<String> =
                    serde_json::from_str::<Vec<String>>(&args_json).unwrap_or_default();
                #[cfg(target_os = "macos")]
                let (program, resolved_args) = {
                    let is_app_dir = Path::new(cmd.trim_end_matches('/')).is_dir();
                    resolve_macos_spawn_command(&cmd, &args_list, is_app_dir)
                };
                #[cfg(not(target_os = "macos"))]
                let (program, resolved_args) = (cmd.clone(), args_list);
                let mut command = Command::new(&program);
                if let Some(cwd) = parse_cwd(&opts_json) {
                    command.current_dir(cwd);
                }
                command.stdin(if stdin_text.is_some() {
                    std::process::Stdio::piped()
                } else {
                    std::process::Stdio::null()
                });
                command.stdout(std::process::Stdio::null());
                command.stderr(std::process::Stdio::null());

                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
                    command.creation_flags(if show_window {
                        CREATE_NEW_CONSOLE
                    } else {
                        CREATE_NO_WINDOW
                    });
                }
                #[cfg(not(windows))]
                crate::shell::apply_unix_path(&mut command);

            if !resolved_args.is_empty() {
                tracing::info!(cmd = %program, args_count = resolved_args.len(), "spawning detached process from JS");
                tracing::trace!(cmd = %program, args = ?resolved_args, "spawn arguments");
                command.args(&resolved_args);
            } else {
                tracing::info!(cmd = %program, "spawning detached process from JS");
            }

            allow_foreground_process();
            match command.spawn() {
                Ok(mut child) => {
                    let pid = child.id();
                    #[cfg(windows)]
                    {
                        if let (Some(text), Some(mut stdin)) = (stdin_text, child.stdin.take()) {
                            let _ = std::thread::Builder::new()
                                .name("js-spawn-stdin".to_owned())
                                .spawn(move || {
                                    use std::io::Write;
                                    let _ = stdin.write_all(text.as_bytes());
                                });
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        let stdin_opt = child.stdin.take();
                        let _ = std::thread::Builder::new()
                            .name("reap-js-spawn".to_string())
                            .spawn(move || {
                                if let (Some(text), Some(mut stdin)) = (stdin_text, stdin_opt) {
                                    use std::io::Write;
                                    let _ = stdin.write_all(text.as_bytes());
                                }
                                let _ = child.wait();
                            });
                    }
                    serde_json::json!({
                        "ok": true,
                        "pid": pid,
                        "error": ""
                    })
                    .to_string()
                }
                Err(e) => {
                    tracing::warn!(cmd = %program, error = %e, "failed to spawn detached process from JS");
                    serde_json::json!({
                        "ok": false,
                        "pid": 0,
                        "error": e.to_string()
                    })
                    .to_string()
                }
            }
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_spawn", spawn_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    Ok(())
}
