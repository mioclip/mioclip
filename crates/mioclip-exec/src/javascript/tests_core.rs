use super::super::*;
use super::{TEST_CLIPBOARD_MUTEX, test_inv};
use crate::Invocation;
use mioclip_ext::keycombo::Modifiers;
use std::collections::HashMap;

#[test]
fn javascript_basic_transform() {
    let options = HashMap::new();
    let inv = test_inv("HELLO WORLD", "HELLO WORLD", &options);
    let code = ScriptSource::Inline("return mioclip.input.text.toLowerCase();".into());
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("hello world".into()));
}

#[test]
fn javascript_boolean_options_conversion() {
    let mut options = HashMap::new();
    options.insert("enable_flag".into(), "1".into());
    options.insert("disable_flag".into(), "0".into());
    options.insert("custom_str".into(), "hello".into());

    let inv = test_inv("text", "text", &options);
    let code = ScriptSource::Inline(
        r#"
            if (mioclip.options.enable_flag === true && mioclip.options.disable_flag === false) {
                return "bool_ok:" + mioclip.options.custom_str;
            }
            return "bool_fail";
            "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("bool_ok:hello".into()));
}

#[test]
fn javascript_show_text_fallback_when_no_explicit_return() {
    let options = HashMap::new();
    let inv = test_inv("sample", "sample", &options);
    let code = ScriptSource::Inline(
        r#"
            popclip.showText("Calculated: 42");
            "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("Calculated: 42".into()));
}

#[test]
fn javascript_show_failure_reports_error() {
    let options = HashMap::new();
    let inv = test_inv("sample", "sample", &options);
    let code = ScriptSource::Inline(
        r#"
            popclip.showFailure("Invalid format");
            "#
        .into(),
    );
    let res = run(&code, None, None, &inv);
    assert!(matches!(res, Err(ExecError::JavaScript(msg)) if msg.contains("Invalid format")));
}

#[test]
#[ignore = "touches real system clipboard and synthesises keystrokes"]
fn javascript_popclip_alignment() {
    let _lock = TEST_CLIPBOARD_MUTEX
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let options = HashMap::new();
    let inv = test_inv("Full Selection Text", "Selection", &options);
    let code = ScriptSource::Inline(
        r#"
            popclip.copyText("copied_via_popclip");
            const fromPasteboard = pasteboard.text;
            popclip.pasteText("pasted_via_popclip");
            return popclip.input.text + " | " + popclip.input.matchedText + " | " + fromPasteboard;
            "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(
        res,
        Some("Full Selection Text | Selection | copied_via_popclip".into())
    );
}

#[test]
fn javascript_async_and_top_level_await() {
    let options = HashMap::new();
    let inv = test_inv("async test", "async test", &options);
    let code = ScriptSource::Inline(
        r#"
            const res = await Promise.resolve("async_result");
            return res.toUpperCase();
            "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("ASYNC_RESULT".into()));
}

#[test]
fn javascript_btoa_and_atob() {
    let options = HashMap::new();
    let inv = test_inv("Hello", "Hello", &options);
    let code = ScriptSource::Inline(
        r#"
            const encoded = mioclip.btoa(mioclip.input.text);
            const decoded = mioclip.atob(encoded);
            return encoded + " | " + decoded;
            "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("SGVsbG8= | Hello".into()));
}

#[test]
fn javascript_text_encoder_and_decoder_utf8() {
    let options = HashMap::new();
    let inv = test_inv("你好a", "你好a", &options);
    let code = ScriptSource::Inline(
        r#"
            const bytes = new TextEncoder().encode(mioclip.input.text);
            const roundtrip = new TextDecoder().decode(bytes);
            return bytes.length + "|" + roundtrip;
            "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("7|你好a".into()));
}

#[test]
fn javascript_url_and_search_params() {
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let code = ScriptSource::Inline(
        r#"
            const u = new URL("https://example.com/p?utm_source=x&id=42#h");
            u.searchParams.delete("utm_source");
            return u.pathname + "|" + u.searchParams.get("id") + "|" + u.toString();
            "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("/p|42|https://example.com/p?id=42#h".into()));
}

#[test]
fn javascript_run_command_returns_contract() {
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let run_call = if cfg!(windows) {
        r#"mioclip.run("cmd", ["/c", "echo", "mioclip_cli_test"])"#
    } else {
        r#"mioclip.run("/bin/echo", ["mioclip_cli_test"])"#
    };
    let code = ScriptSource::Inline(format!(
        r#"
            const res = {run_call};
            if (res.code === 0) {{
                return res.stdout.trim();
            }}
            return "failed: " + res.stderr;
            "#
    ));
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("mioclip_cli_test".into()));
}

#[test]
fn javascript_spawn_detached_returns_pid() {
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let (spawn_call, run_call) = if cfg!(windows) {
        (
            r#"mioclip.spawn("cmd", ["/c", "exit", "0"], { hideWindow: true })"#,
            r#"mioclip.run("cmd", ["/c", "echo", "ok"], { showWindow: false })"#,
        )
    } else {
        (
            r#"mioclip.spawn("/usr/bin/true", [], { hideWindow: true })"#,
            r#"mioclip.run("/bin/echo", ["ok"], { showWindow: false })"#,
        )
    };
    let code = ScriptSource::Inline(format!(
        r#"
            const s = {spawn_call};
            const r = {run_call};
            return s.ok && s.pid > 0 && r.code === 0 && r.stdout.trim() === "ok" ? "spawn_ok" : "fail";
            "#
    ));
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("spawn_ok".into()));
}

#[test]
fn javascript_run_large_output_no_deadlock() {
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    // Generate substantial output to ensure large stdout streams do not deadlock an un-drained pipe.
    let run_call = if cfg!(windows) {
        r#"mioclip.run("cmd", ["/c", "dir", "C:\\Windows\\System32"])"#
    } else {
        r#"mioclip.run("/bin/ls", ["-la", "/usr/bin"])"#
    };
    let code = ScriptSource::Inline(format!(
        r#"
            const res = {run_call};
            return res.code === 0 && res.stdout.length > 1000 ? "large_output_ok" : "fail";
            "#
    ));
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("large_output_ok".into()));
}

#[test]
#[ignore = "touches real system clipboard and synthesises keystrokes"]
fn javascript_clipboard_three_functions() {
    let _lock = TEST_CLIPBOARD_MUTEX
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let code = ScriptSource::Inline(
        r#"
            mioclip.copy("written_data");
            const r1 = mioclip.readClipboard();
            const pasteOk = mioclip.paste("pasted_data");
            const r2 = mioclip.readClipboard();
            return r1 + " | " + r2 + " | " + (pasteOk ? "ok" : "fail");
            "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("written_data | pasted_data | ok".into()));
}

#[test]
fn javascript_coerces_non_string_returns() {
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let code = ScriptSource::Inline("return 42 + 8;".into());
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("50".into()));
}

#[test]
fn javascript_script_file_resolution() {
    let tmp = std::env::temp_dir().join(format!("mioclip_js_test_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let script_path = tmp.join("action.js");
    std::fs::write(&script_path, "return 'from_file:' + mioclip.input.text;").unwrap();

    let options = HashMap::new();
    let inv = test_inv("sample", "sample", &options);
    let source = ScriptSource::File("action.js".into());
    let res = run(&source, Some(&tmp), None, &inv).unwrap();
    assert_eq!(res, Some("from_file:sample".into()));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn javascript_rejects_parent_traversal() {
    let tmp = std::env::temp_dir().join(format!("mioclip_esc_test_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);

    let options = HashMap::new();
    let inv = test_inv("sample", "sample", &options);
    let source = ScriptSource::File("../secret.js".into());
    let res = run(&source, Some(&tmp), None, &inv);
    assert!(matches!(res, Err(ExecError::InvalidScriptPath(..))));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn javascript_show_text_sets_explicit_show_flag() {
    let options = HashMap::new();
    let inv = test_inv("文本", "文本", &options);
    let shown = run_outcome(
        &ScriptSource::Inline("mioclip.showText('wén běn');".into()),
        None,
        None,
        &inv,
    )
    .unwrap();
    assert_eq!(shown.text.as_deref(), Some("wén běn"));
    assert!(shown.explicit_show);

    let plain = run_outcome(
        &ScriptSource::Inline("return 'foo';".into()),
        None,
        None,
        &inv,
    )
    .unwrap();
    assert_eq!(plain.text.as_deref(), Some("foo"));
    assert!(!plain.explicit_show);
}

#[test]
fn javascript_global_fetch_alias_exists() {
    let options = HashMap::new();
    let inv = test_inv("sample", "sample", &options);
    let code = ScriptSource::Inline(
        "return typeof fetch === 'function' && fetch === mioclip.fetch ? 'ok' : 'missing';".into(),
    );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("ok".into()));
}

#[test]
fn javascript_typed_options_preserve_numeric_strings() {
    let options = HashMap::from([("flag".into(), "1".into()), ("rate".into(), "0".into())]);
    let bool_opts = std::collections::HashSet::from(["flag".into()]);
    let inv = Invocation {
        boolean_options: Some(&bool_opts),
        ..test_inv("sample", "sample", &options)
    };
    let code = ScriptSource::Inline(
            "return (typeof mioclip.options.flag) + ':' + mioclip.options.flag + '|' + (typeof mioclip.options.rate) + ':' + mioclip.options.rate;"
                .into(),
        );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("boolean:true|string:0".into()));
}

#[test]
fn javascript_run_and_spawn_support_utf8_stdin() {
    let options = HashMap::new();
    let inv = test_inv("sample", "sample", &options);
    let run_call = if cfg!(windows) {
        r#"mioclip.run(
                "powershell.exe",
                [
                    "-NoProfile",
                    "-Command",
                    "[Console]::InputEncoding=[Text.Encoding]::UTF8;[Console]::OutputEncoding=[Text.Encoding]::UTF8;[Console]::In.ReadToEnd()"
                ],
                { stdin: "你好 Sotto" }
            )"#
    } else {
        r#"mioclip.run("/bin/cat", [], { stdin: "你好 Sotto" })"#
    };
    let code = ScriptSource::Inline(format!(
        r#"
            if (mioclip.run.supportsStdin !== true || mioclip.spawn.supportsStdin !== true) {{
                return "missing_flag";
            }}
            const res = {run_call};
            return res.code === 0 ? res.stdout.trim() : ("err:" + res.stderr);
            "#
    ));
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("你好 Sotto".into()));
}

#[test]
fn javascript_receives_mioclip_item_and_escapes_single_pass_templates() {
    let options = HashMap::new();
    let item = serde_json::json!({
        "icon": "",
        "content": "time={{time}}, raw=\\{{time}}, esc=\\\\{{time}}, keep={{unknown}}, text={{text}}"
    });
    let inv = Invocation {
        item: Some(&item),
        ..test_inv("{{time}}", "{{time}}", &options)
    };
    let code = ScriptSource::Inline(
            r#"
            const vars = {
                time: () => "12:34:56",
                text: () => mioclip.input.text,
            };
            const tpl = String(mioclip.item.content || "");
            const out = tpl.replace(/(\\*)(\{\{([a-zA-Z0-9_]+)(?::([^}]*))?\}\})/g, (m, slashes, token, name, arg) => {
                if (slashes.length % 2 === 1) {
                    return slashes.slice(0, -1) + token;
                }
                const prefix = slashes.slice(0, slashes.length / 2);
                const fn = Object.prototype.hasOwnProperty.call(vars, name) ? vars[name] : null;
                if (!fn) {
                    return prefix + token;
                }
                return prefix + String(fn(arg));
            });
            return out;
            "#
            .into(),
        );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(
        res,
        Some("time=12:34:56, raw={{time}}, esc=\\12:34:56, keep={{unknown}}, text={{time}}".into())
    );
}

#[test]
fn javascript_number_options_coerce_to_js_numbers() {
    let options = HashMap::from([
        ("port".into(), "8080".into()),
        ("text".into(), "8080".into()),
    ]);
    let num_opts = std::collections::HashSet::from(["port".into()]);
    let inv = Invocation {
        number_options: Some(&num_opts),
        ..test_inv("sample", "sample", &options)
    };
    let code = ScriptSource::Inline(
            "return (typeof mioclip.options.port) + ':' + (mioclip.options.port + 1) + '|' + (typeof mioclip.options.text);"
                .into(),
        );
    let res = run(&code, None, None, &inv).unwrap();
    assert_eq!(res, Some("number:8081|string".into()));
}

#[test]
fn snippets_extension_real_script_expands_tokens_and_escapes_cleanly() {
    let cfg_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../mioclip-extensions/extensions/Snippets.mioclipext/Config.yaml");
    if !cfg_path.exists() {
        return;
    }
    let raw = std::fs::read_to_string(&cfg_path).expect("read Snippets Config.yaml");
    let js_section = raw
        .split_once("javascript: |")
        .expect("Snippets Config.yaml must contain javascript: |")
        .1;
    let js_lines: Vec<&str> = js_section
        .lines()
        .skip(1)
        .filter_map(|line| line.strip_prefix("      "))
        .collect();
    let script = ScriptSource::Inline(js_lines.join("\n"));

    let item = serde_json::json!({
        "content": "[{{date}} {{time:HH:mm}} {{week}}] {{text:trim}} | {{date:+1d}} | {{date:-1d}} | {{uuid:short}} | {{rand:6}} | \\{{time}} | \\\\{{time}} | \\\\\\{{time}} | {{unknown}}"
    });
    let options = HashMap::new();
    let inv = Invocation {
        item: Some(&item),
        ..test_inv("  {{time}}  ", "  {{time}}  ", &options)
    };
    let out = run(&script, None, None, &inv)
        .expect("Snippets script should execute")
        .expect("Snippets script should return text");

    let parts: Vec<&str> = out.split(" | ").collect();
    assert_eq!(parts.len(), 9, "unexpected output: {out}");
    assert!(
        parts[0].contains("] {{time}}"),
        "text:trim should not re-interpolate {{{{time}}}}: {out}"
    );
    assert!(parts[0].contains(" W"), "expected ISO week Wxx: {out}");
    assert_eq!(parts[1].len(), 10, "expected YYYY-MM-DD for +1d: {out}");
    assert_eq!(parts[2].len(), 10, "expected YYYY-MM-DD for -1d: {out}");
    assert_ne!(parts[1], parts[2], "+1d and -1d must differ: {out}");
    assert_eq!(parts[3].len(), 8, "expected 8-char short uuid: {out}");
    assert!(
        parts[4].len() == 6 && parts[4].chars().all(|c| c.is_ascii_digit()),
        "expected 6 random digits: {out}"
    );
    assert_eq!(parts[5], "{{time}}", "1 backslash escapes token");
    assert!(
        parts[6].starts_with('\\') && parts[6] != "\\{{time}}",
        "2 backslashes emit literal backslash + expanded token: {}",
        parts[6]
    );
    assert_eq!(
        parts[7], "\\{{time}}",
        "3 backslashes emit 1 literal backslash + literal token"
    );
    assert_eq!(parts[8], "{{unknown}}", "unknown token stays verbatim");
}

#[test]
fn javascript_exposes_input_data_context_modifiers_and_show_text_options() {
    let options = HashMap::new();
    let inv = Invocation {
        html: Some("<b>Hi</b>"),
        markdown: Some("**Hi**"),
        modifiers: Modifiers {
            shift: true,
            alt: true,
            ..Default::default()
        },
        app_name: "Chrome",
        ..test_inv(
            "visit https://example.com mail a@b.co",
            "visit https://example.com mail a@b.co",
            &options,
        )
    };
    let out = run_outcome(
        &ScriptSource::Inline(
            r#"
const info = {
  urls: popclip.input.data.urls,
  emails: popclip.input.data.emails,
  html: popclip.input.html,
  md: popclip.input.markdown,
  shift: popclip.modifiers.shift,
  alt: popclip.modifiers.alt,
  app: popclip.context.appName,
  fmt: popclip.context.hasFormatting
};
popclip.showText(JSON.stringify(info), { style: "large", preview: true });
"#
            .into(),
        ),
        None,
        None,
        &inv,
    )
    .unwrap();
    assert!(out.explicit_show);
    assert!(out.show_large);
    assert!(out.show_preview);
    let parsed: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(parsed["urls"][0], "https://example.com");
    assert_eq!(parsed["emails"][0], "a@b.co");
    assert_eq!(parsed["html"], "<b>Hi</b>");
    assert_eq!(parsed["md"], "**Hi**");
    assert_eq!(parsed["shift"], true);
    assert_eq!(parsed["alt"], true);
    assert_eq!(parsed["app"], "Chrome");
    assert_eq!(parsed["fmt"], true);
}

#[test]
fn javascript_cooperative_cancel_and_xhr_shim_work() {
    let options = HashMap::new();
    let inv = test_inv("hi", "hi", &options);
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let res = crate::with_cancel(flag, || {
        run_outcome(
            &ScriptSource::Inline("while (true) {}".into()),
            None,
            None,
            &inv,
        )
    });
    assert!(matches!(res, Err(ExecError::Cancelled)));

    let out = run_outcome(
            &ScriptSource::Inline(
                r#"
const xhr = new XMLHttpRequest();
const states = [];
xhr.onreadystatechange = () => states.push(xhr.readyState);
xhr.open("POST", "https://example.invalid");
xhr.setRequestHeader("X-Test", "1");
xhr.abort();
xhr.send("body");
return JSON.stringify({ states, readyState: xhr.readyState, hasGlobal: typeof XMLHttpRequest === "function", hasOpenHtml: typeof mioclip.openHtml === "function" });
"#
                .into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(parsed["states"], serde_json::json!([1]));
    assert_eq!(parsed["readyState"], 4);
    assert_eq!(parsed["hasGlobal"], true);
    assert_eq!(parsed["hasOpenHtml"], true);
}

#[test]
fn javascript_show_settings_bare_failure_and_preview_pastable() {
    let options = HashMap::new();
    let inv = Invocation {
        can_paste: true,
        ..test_inv("hello", "hello", &options)
    };
    let make_action = |src: &str| mioclip_ext::CompiledAction {
        identifier: None,
        title: "Test".into(),
        icon: None,
        kind: mioclip_ext::runtime::CompiledKind::JavaScript {
            source: ScriptSource::Inline(src.into()),
        },
        matcher: mioclip_ext::Matcher::default(),
        before: None,
        after: None,
        restore_pasteboard: false,
        stay_visible: false,
        capture_html: false,
        from_option: None,
        icon_field: None,
        title_field: None,
        submenu_option: None,
        auto_unwrap: true,
        base: None,
        submenu: Vec::new(),
    };

    assert_eq!(
        crate::run(&make_action("popclip.showSettings();"), &inv).unwrap(),
        crate::Effect::ShowSettings
    );
    assert_eq!(
        crate::run(&make_action("popclip.showFailure();"), &inv).unwrap(),
        crate::Effect::ShowStatus { ok: false }
    );
    assert_eq!(
        crate::run(
            &make_action(r#"popclip.showText("hello", { preview: true });"#),
            &inv
        )
        .unwrap(),
        crate::Effect::ShowResult {
            text: "hello".into(),
            pastable: true,
            large: false,
            preview: true,
            window: Default::default(),
        }
    );
}

#[test]
fn javascript_sequential_sleeps_are_relative_to_call_time() {
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let code = ScriptSource::Inline("mioclip.sleep(45); mioclip.sleep(45); return 'ok';".into());
    let start = Instant::now();
    let res = run(&code, None, None, &inv).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(res, Some("ok".into()));
    assert!(
        elapsed >= Duration::from_millis(75),
        "expected sequential sleeps to wait >= 75ms, got {elapsed:?}"
    );
}

#[test]
fn javascript_exposes_open_path_context_metadata_and_run_cwd() {
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let temp = std::env::temp_dir();
    let temp_json = serde_json::to_string(&temp.to_string_lossy().into_owned()).unwrap();
    let (pwd_cmd, pwd_args) = if cfg!(windows) {
        ("cmd", r#"["/c", "cd"]"#)
    } else {
        ("/bin/pwd", "[]")
    };
    let code = ScriptSource::Inline(format!(
        r#"const runRes = mioclip.run("{pwd_cmd}", {pwd_args}, {{ cwd: {temp_json} }});
            return JSON.stringify({{
                hasOpenPath: typeof mioclip.openPath === "function" && typeof popclip.openPath === "function",
                hasRevealFn: typeof mioclip.revealInFolder !== "undefined",
                missingOpen: mioclip.openPath("C:\\this\\does\\not\\exist\\mioclip.bin"),
                missingReveal: mioclip.openPath("C:\\this\\does\\not\\exist\\mioclip.bin", {{ reveal: true }}),
                platform: mioclip.context.platform,
                hasLanguage: typeof mioclip.context.language === "string",
                appVersion: mioclip.context.appVersion,
                runCode: runRes.code,
                runCwd: runRes.stdout.trim()
            }});"#
    ));
    let res = run(&code, None, None, &inv).unwrap().unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&res).unwrap();
    assert_eq!(parsed["hasOpenPath"], true);
    assert_eq!(parsed["hasRevealFn"], false);
    assert_eq!(parsed["missingOpen"], false);
    assert_eq!(parsed["missingReveal"], false);
    assert_eq!(parsed["platform"], current_platform());
    assert_eq!(parsed["hasLanguage"], true);
    assert!(!parsed["appVersion"].as_str().unwrap().is_empty());
    assert_eq!(parsed["runCode"], 0);
    let canon_expected = std::fs::canonicalize(&temp).unwrap_or_else(|_| temp.clone());
    let actual_raw = parsed["runCwd"].as_str().unwrap();
    let canon_actual = std::fs::canonicalize(std::path::Path::new(actual_raw))
        .unwrap_or_else(|_| std::path::PathBuf::from(actual_raw));
    let expected_dir = canon_expected
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();
    let actual_dir = canon_actual
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase();
    assert_eq!(actual_dir, expected_dir);
}

#[test]
fn javascript_streaming_fetch_preserves_split_utf8_and_emits_live_show() {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let phrase = "你好世界";
            let bytes = phrase.as_bytes();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            // Split inside the first 3-byte Chinese character.
            stream.write_all(&bytes[..2]).unwrap();
            stream.flush().unwrap();
            std::thread::sleep(Duration::from_millis(15));
            stream.write_all(&bytes[2..]).unwrap();
            stream.flush().unwrap();
        }
    });

    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let updates = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let u_cb = Arc::clone(&updates);
    let cb: crate::LiveShowCallback = Arc::new(move |text, _, _, _, _| {
        u_cb.lock().unwrap().push(text);
    });
    let code = ScriptSource::Inline(format!(
        r#"let acc = "";
            const res = await mioclip.fetch("http://{addr}/stream", {{
                onChunk: (chunk) => {{
                    acc += chunk;
                    mioclip.showText(acc, {{ preview: true }});
                }}
            }});
            return res.text();"#
    ));
    let full = crate::with_live_show(cb, || run(&code, None, None, &inv).unwrap()).unwrap();
    assert_eq!(full, "你好世界");
    assert!(
        updates.lock().unwrap().last().map(String::as_str) == Some("你好世界"),
        "updates: {:?}",
        *updates.lock().unwrap()
    );

    let abort_code = ScriptSource::Inline(format!(
        r#"let calls = 0;
            mioclip.fetch("http://{addr}/stream", {{
                onChunk: () => {{ calls += 1; return false; }}
            }});
            return String(calls);"#
    ));
    let calls = run(&abort_code, None, None, &inv).unwrap().unwrap();
    assert_eq!(calls, "1");
    server.join().unwrap();
}

#[test]
fn javascript_fs_and_storage_round_trip() {
    let root = std::env::temp_dir().join(format!("mioclip_js_fs_st_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let note = root.join("notes").join("today.md");
    let note_json = serde_json::to_string(&note.to_string_lossy().into_owned()).unwrap();
    let storage_dir = root.join("storage");
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);

    let write_code = ScriptSource::Inline(format!(
        r#"mioclip.fs.writeText({note_json}, "A\n");
            mioclip.fs.appendText({note_json}, "中文\n");
            mioclip.storage.set("tok", {{ access: "xyz" }}, {{ ttl: 60 }});
            return JSON.stringify({{
                exists: mioclip.fs.exists({note_json}),
                content: mioclip.fs.readText({note_json}),
                hasPrimary: typeof mioclip.modifiers.primary === "boolean"
            }});"#
    ));
    let r1 = crate::with_storage_scope(Some(storage_dir.clone()), "ext.demo".into(), || {
        run(&write_code, None, Some("ext.demo"), &inv).unwrap()
    })
    .unwrap();
    let v1: serde_json::Value = serde_json::from_str(&r1).unwrap();
    assert_eq!(v1["exists"], true);
    assert_eq!(v1["content"], "A\n中文\n");
    assert_eq!(v1["hasPrimary"], true);

    let read_code = ScriptSource::Inline(
        r#"const tok = mioclip.storage.get("tok");
            const removed = mioclip.storage.remove("tok");
            const after = mioclip.storage.get("tok");
            return JSON.stringify({ tok, removed, after });"#
            .into(),
    );
    let r2 = crate::with_storage_scope(Some(storage_dir), "ext.demo".into(), || {
        run(&read_code, None, Some("ext.demo"), &inv).unwrap()
    })
    .unwrap();
    let v2: serde_json::Value = serde_json::from_str(&r2).unwrap();
    assert_eq!(v2["tok"]["access"], "xyz");
    assert_eq!(v2["removed"], true);
    assert!(v2["after"].is_null());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn javascript_storage_sync_nested_json_and_isolation() {
    let root = std::env::temp_dir().join(format!("mioclip_js_sync_st_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let local_dir = root.join("local-storage");
    let sync_dir = root.join("sync-storage");
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);

    let write_code = ScriptSource::Inline(
        r#"
            mioclip.storage.set("tok", { access: "local-only" });
            mioclip.storage.sync.set({
                prefs: { defaultTarget: "zh-CN", nested: { enabled: true } },
                vocab: [{ word: "ephemeral", tags: ["GRE"] }]
            });
            popclip.storage.sync.set("extra", [1, 2, 3]);
            return "ok";
            "#
        .into(),
    );
    let r1 = crate::with_extension_scope(
        Some(local_dir.clone()),
        Some(sync_dir.clone()),
        None,
        "com.demo.sync".into(),
        || run(&write_code, None, Some("com.demo.sync"), &inv).unwrap(),
    )
    .unwrap();
    assert_eq!(r1, "ok");

    let read_code = ScriptSource::Inline(
            r#"
            const localTok = mioclip.storage.get("tok");
            const syncTok = mioclip.storage.sync.get("tok");
            const allSync = mioclip.storage.sync.get();
            const keys = mioclip.storage.sync.keys();
            const removed = mioclip.storage.sync.remove("extra");
            const afterKeys = popclip.storage.sync.keys();
            mioclip.storage.sync.clear();
            const emptyAll = mioclip.storage.sync.get();
            return JSON.stringify({ localTok, syncTok, allSync, keys, removed, afterKeys, emptyAll });
            "#
            .into(),
        );
    let r2 = crate::with_extension_scope(
        Some(local_dir),
        Some(sync_dir),
        None,
        "com.demo.sync".into(),
        || run(&read_code, None, Some("com.demo.sync"), &inv).unwrap(),
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&r2).unwrap();
    assert_eq!(v["localTok"]["access"], "local-only");
    assert!(v["syncTok"].is_null());
    assert_eq!(v["allSync"]["prefs"]["defaultTarget"], "zh-CN");
    assert_eq!(v["allSync"]["vocab"][0]["word"], "ephemeral");
    assert_eq!(v["allSync"]["extra"], serde_json::json!([1, 2, 3]));
    assert_eq!(v["keys"], serde_json::json!(["extra", "prefs", "vocab"]));
    assert_eq!(v["removed"], true);
    assert_eq!(v["afterKeys"], serde_json::json!(["prefs", "vocab"]));
    assert_eq!(v["emptyAll"], serde_json::json!({}));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn javascript_extension_dir_and_lazy_data_dir() {
    let root = std::env::temp_dir().join(format!("mioclip_js_dirs_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let ext_base = root.join("Demo.mioclipext");
    let data_root = root.join("local-data");
    let expected_data_dir = crate::storage::extension_data_dir(&data_root, "com.example.demo");
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);

    // 1. Not reading dataDir must NOT create it on disk.
    let idle_code = ScriptSource::Inline("return mioclip.context.extensionDir;".into());
    let ext_dir_out = crate::with_extension_scope(
        None,
        None,
        Some(data_root.clone()),
        "com.example.demo".into(),
        || run(&idle_code, Some(&ext_base), Some("com.example.demo"), &inv).unwrap(),
    )
    .unwrap();
    assert_eq!(ext_dir_out, ext_base.to_string_lossy().into_owned());
    assert!(!expected_data_dir.exists());

    // 2. Reading dataDir lazily creates the unique directory and allows fs writes inside it.
    let access_code = ScriptSource::Inline(
        r#"const d = mioclip.context.dataDir;
            const d2 = popclip.context.dataDir;
            mioclip.fs.writeText(d + "/cache.txt", "ok");
            return JSON.stringify({ d, d2, exists: mioclip.fs.exists(d + "/cache.txt") });"#
            .into(),
    );
    let out = crate::with_extension_scope(
        None,
        None,
        Some(data_root),
        "com.example.demo".into(),
        || {
            run(
                &access_code,
                Some(&ext_base),
                Some("com.example.demo"),
                &inv,
            )
            .unwrap()
        },
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["d"], expected_data_dir.to_string_lossy().into_owned());
    assert_eq!(v["d2"], v["d"]);
    assert_eq!(v["exists"], true);
    assert!(expected_data_dir.is_dir());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn javascript_show_image_supports_svg_and_rejects_invalid() {
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let code = ScriptSource::Inline(
            r##"const ok = mioclip.showImage('<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="#000"/></svg>', { caption: 'QR', width: 240 });
            const bad = mioclip.showImage('<svg><script>alert(1)</script></svg>');
            return JSON.stringify({ ok, bad });"##
                .into(),
        );
    let out = run_outcome(&code, None, None, &inv).unwrap();
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["bad"], false);
    let img = out.show_image.expect("show_image populated");
    assert!(img.svg.is_some());
    assert!(img.data_uri.is_none());
    assert_eq!(img.caption, "QR");
    assert_eq!((img.width, img.height), (240, 240));
}

#[test]
fn new_catalog_extensions_run_cleanly_in_quickjs() {
    let ext_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../mioclip-extensions/extensions");
    if !ext_root.is_dir() {
        return;
    }

    let load_actions = |folder: &str| {
        let dir = ext_root.join(folder);
        let loaded = mioclip_ext::config::load_package(&dir).unwrap();
        let built = mioclip_ext::model::Extension::from_value(&loaded.value).unwrap();
        let compiled = mioclip_ext::compile_extension_in(&built.extension, Some(&dir)).unwrap();
        let mut flat = Vec::new();
        for act in compiled.actions {
            match act.kind {
                mioclip_ext::CompiledKind::Submenu { items } => {
                    for item in items {
                        if !matches!(item.kind, mioclip_ext::CompiledKind::Separator) {
                            flat.push(item);
                        }
                    }
                }
                _ => flat.push(act),
            }
        }
        (dir, flat)
    };

    let run_js = |dir: &std::path::Path,
                  act: &mioclip_ext::CompiledAction,
                  text: &str,
                  opts: &[(&str, &str)]| {
        let mioclip_ext::CompiledKind::JavaScript { source } = &act.kind else {
            panic!("expected JavaScript action for {}", act.title);
        };
        let mut map = HashMap::new();
        for (k, v) in opts {
            map.insert((*k).to_owned(), (*v).to_owned());
        }
        let inv = test_inv(text, text, &map);
        run_outcome(source, Some(dir), act.identifier.as_deref(), &inv)
            .unwrap_or_else(|e| panic!("{} failed: {e}", act.title))
    };

    // 1. PanguSpacing
    let (dir, acts) = load_actions("PanguSpacing.mioclipext");
    assert_eq!(
        run_js(
            &dir,
            &acts[0],
            "使用MioClip在Windows11上运行`fooBar`和https://example.com/a中文",
            &[("normalize_punctuation", "0")],
        )
        .text
        .as_deref(),
        Some("使用 MioClip 在 Windows11 上运行 `fooBar` 和 https://example.com/a 中文")
    );
    assert_eq!(
        run_js(
            &dir,
            &acts[0],
            "你好,世界!",
            &[("normalize_punctuation", "1")]
        )
        .text
        .as_deref(),
        Some("你好，世界！")
    );

    // 2. QuickGenerators (UUID, NanoID, password, ISO, Unix)
    let (dir, acts) = load_actions("QuickGenerators.mioclipext");
    let uuid = run_js(&dir, &acts[0], "", &[]).text.unwrap();
    assert_eq!(uuid.len(), 36);
    assert_eq!(uuid.chars().nth(14), Some('4'));
    assert_eq!(run_js(&dir, &acts[1], "", &[]).text.unwrap().len(), 21);
    assert_eq!(
        run_js(&dir, &acts[2], "", &[("password_length", "20")])
            .text
            .unwrap()
            .len(),
        20
    );
    let iso = run_js(&dir, &acts[3], "", &[]).text.unwrap();
    assert!(iso.ends_with('Z') && iso.contains('T'));
    let unix = run_js(&dir, &acts[4], "", &[]).text.unwrap();
    assert!(unix.parse::<u64>().unwrap() > 1_700_000_000);

    // 3. TableToMarkdown
    let (dir, acts) = load_actions("TableToMarkdown.mioclipext");
    assert_eq!(
        run_js(
            &dir,
            &acts[0],
            "Name\tScore\nAlice\t100",
            &[("alignment", "left")]
        )
        .text
        .as_deref(),
        Some("| Name | Score |\n| --- | --- |\n| Alice | 100 |")
    );
    assert_eq!(
        run_js(
            &dir,
            &acts[0],
            "\"A, B\",C|D\n1,2",
            &[("alignment", "center")],
        )
        .text
        .as_deref(),
        Some("| A, B | C\\|D |\n| :---: | :---: |\n| 1 | 2 |")
    );
    assert_eq!(
        run_js(
            &dir,
            &acts[0],
            "K,V\na,\"x\"\"y\"",
            &[("alignment", "right")]
        )
        .text
        .as_deref(),
        Some("| K | V |\n| ---: | ---: |\n| a | x\"y |")
    );

    // 4. MakeLink (URL-selected path works regardless of clipboard contents/lock)
    let (dir, acts) = load_actions("MakeLink.mioclipext");
    let md = run_js(
        &dir,
        &acts[0],
        "https://mioclip.github.io",
        &[("format", "markdown")],
    )
    .text
    .unwrap();
    assert!(md.ends_with("](https://mioclip.github.io)") && md.starts_with('['));
    let html = run_js(
        &dir,
        &acts[0],
        "https://mioclip.github.io",
        &[("format", "html")],
    )
    .text
    .unwrap();
    assert!(html.starts_with(r#"<a href="https://mioclip.github.io">"#) && html.ends_with("</a>"));

    // 5. PreviewImage
    let (dir, acts) = load_actions("PreviewImage.mioclipext");
    let svg_out = run_js(
        &dir,
        &acts[1],
        r##"<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="#000"/></svg>"##,
        &[],
    );
    assert!(svg_out.show_image.and_then(|i| i.svg).is_some());
    let uri_out = run_js(
        &dir,
        &acts[2],
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
        &[],
    );
    assert!(uri_out.show_image.and_then(|i| i.data_uri).is_some());

    // 6. Barcode
    let (dir, acts) = load_actions("Barcode.mioclipext");
    let b128 = run_js(&dir, &acts[0], "MIOCLIP-123", &[])
        .show_image
        .unwrap();
    assert!(b128.svg.as_deref().unwrap().contains("<rect"));
    assert!(b128.caption.contains("Code 128"));
    let bean = run_js(&dir, &acts[0], "690123456789", &[])
        .show_image
        .unwrap();
    assert!(bean.svg.as_deref().unwrap().contains("<rect"));
    assert!(bean.caption.contains("EAN-13 · 6901234567892"));

    // 7. CronExplain
    let (dir, acts) = load_actions("CronExplain.mioclipext");
    let c1 = run_js(&dir, &acts[0], "0 9 * * 1-5", &[]);
    assert!(c1.explicit_show && c1.show_preview);
    assert!(c1.text.as_deref().unwrap().contains("09:00"));
    let c2 = run_js(&dir, &acts[0], "@daily", &[]);
    assert!(c2.text.as_deref().unwrap().contains("0 0 * * *"));

    // 8. JSONConvert
    let (dir, acts) = load_actions("JSONConvert.mioclipext");
    let ts = run_js(
        &dir,
        &acts[0],
        r#"{"id":1,"name":"Mio"}"#,
        &[("outputMode", "preview"), ("rootName", "User")],
    );
    assert!(
        ts.text
            .as_deref()
            .unwrap()
            .contains("export interface User")
    );
    let yml = run_js(
        &dir,
        &acts[1],
        r#"{"name":"Mio","tags":["rust","nsh"]}"#,
        &[("outputMode", "preview")],
    );
    assert!(yml.text.as_deref().unwrap().contains("name: Mio"));
    let js = run_js(
        &dir,
        &acts[2],
        "name: Mio\ncount: 3\nok: true\n",
        &[("outputMode", "preview")],
    );
    assert!(js.text.as_deref().unwrap().contains("\"count\": 3"));
}
