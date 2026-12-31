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

#[test]
fn js_notify_read_image_base64_fs_and_multipart_upload() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    struct TestBridge {
        notifs: Arc<Mutex<Vec<(String, String)>>>,
        clip_img: Arc<Mutex<Option<crate::ClipboardImageInfo>>>,
    }

    impl crate::host_bridge::HostActionBridge for TestBridge {
        fn write_clipboard_image(&self, _path: &std::path::Path) -> bool {
            false
        }
        fn read_clipboard_image(
            &self,
            _dest_dir: &std::path::Path,
        ) -> Option<crate::ClipboardImageInfo> {
            self.clip_img.lock().unwrap().clone()
        }
        fn show_notification(&self, title: &str, body: &str) -> bool {
            self.notifs
                .lock()
                .unwrap()
                .push((title.to_owned(), body.to_owned()));
            true
        }
        fn focus_and_paste(
            &self,
            _target_hwnd: isize,
            _shortcut: mioclip_core::manifest::PasteShortcut,
        ) -> bool {
            false
        }
        fn trigger_actions(&self, _text: String, _target_hwnd: isize) -> bool {
            false
        }
        fn notify_ui(&self, _extension_id: &str, _payload: serde_json::Value) -> bool {
            false
        }
    }

    let root = std::env::temp_dir().join(format!("mioclip_js_new_apis_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let sample_png = root.join("sample.png");
    let sample_bytes: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
    std::fs::write(&sample_png, &sample_bytes).unwrap();

    // 1. mioclip.notify + mioclip.clipboard.readImage + mioclip.fs.writeBase64/readBase64
    let notifs = Arc::new(Mutex::new(Vec::new()));
    let clip_img = Arc::new(Mutex::new(Some(crate::ClipboardImageInfo {
        path: sample_png.to_string_lossy().into_owned(),
        width: 12,
        height: 8,
        bytes: sample_bytes.len() as u64,
    })));
    let bridge = Arc::new(TestBridge {
        notifs: Arc::clone(&notifs),
        clip_img: Arc::clone(&clip_img),
    });
    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let out_bin = root.join("copy.png").to_string_lossy().into_owned();
    let code = ScriptSource::Inline(format!(
        r#"
        const n1 = mioclip.notify("Done", "Saved 1 file");
        const n2 = mioclip.notify({{ title: "Alert", body: "Ready" }});
        const img = mioclip.clipboard.readImage();
        const b64 = mioclip.fs.readBase64(img.path);
        const written = mioclip.fs.writeBase64({}, "data:image/png;base64," + b64);
        return JSON.stringify({{ n1, n2, w: img.width, h: img.height, written, same: b64 === mioclip.fs.readBase64({}) }});
        "#,
        serde_json::to_string(&out_bin).unwrap(),
        serde_json::to_string(&out_bin).unwrap()
    ));
    let res = crate::host_bridge::with_host_action_bridge(bridge.clone(), || {
        run(&code, None, None, &inv).unwrap().unwrap()
    });
    let parsed: serde_json::Value = serde_json::from_str(&res).unwrap();
    assert_eq!(parsed["n1"], true);
    assert_eq!(parsed["n2"], true);
    assert_eq!(parsed["w"], 12);
    assert_eq!(parsed["h"], 8);
    assert_eq!(parsed["written"], sample_bytes.len());
    assert_eq!(parsed["same"], true);
    assert_eq!(
        *notifs.lock().unwrap(),
        vec![
            ("Done".into(), "Saved 1 file".into()),
            ("Alert".into(), "Ready".into()),
        ]
    );

    *clip_img.lock().unwrap() = None;
    let empty_res = crate::host_bridge::with_host_action_bridge(bridge, || {
        run(
            &ScriptSource::Inline("return String(mioclip.clipboard.readImage());".into()),
            None,
            None,
            &inv,
        )
        .unwrap()
        .unwrap()
    });
    assert_eq!(empty_res, "null");

    // 2. mioclip.fetch with bodyFile and multipart against local loopback server
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let cap_srv = Arc::clone(&captured);
    let srv = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 8192];
            let mut total = 0usize;
            let mut expected_total: Option<usize> = None;
            loop {
                let n = stream.read(&mut buf[total..]).unwrap();
                if n == 0 {
                    break;
                }
                total += n;
                if expected_total.is_none()
                    && let Some(pos) = buf[..total].windows(4).position(|w| w == b"\r\n\r\n")
                {
                    let hdr = String::from_utf8_lossy(&buf[..pos]);
                    let cl = hdr
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    expected_total = Some(pos + 4 + cl);
                }
                if let Some(exp) = expected_total
                    && total >= exp
                {
                    break;
                }
            }
            cap_srv.lock().unwrap().push(buf[..total].to_vec());
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            );
        }
    });

    let sample_path_js = serde_json::to_string(&sample_png.to_string_lossy().into_owned()).unwrap();
    let fetch_code = ScriptSource::Inline(format!(
        r#"
        const r1 = await mioclip.fetch("http://{addr}/raw", {{
            method: "POST",
            headers: {{ "Content-Type": "application/octet-stream" }},
            bodyFile: {sample_path_js}
        }});
        const r2 = await mioclip.fetch("http://{addr}/mp", {{
            method: "POST",
            multipart: [
                {{ name: "meta", value: "hello" }},
                {{ name: "file", filePath: {sample_path_js}, filename: "shot.png", contentType: "image/png" }}
            ]
        }});
        return JSON.stringify({{ ok1: r1.ok, ok2: r2.ok }});
        "#
    ));
    let fetch_res = run(&fetch_code, None, None, &inv).unwrap().unwrap();
    srv.join().unwrap();
    let fjson: serde_json::Value = serde_json::from_str(&fetch_res).unwrap();
    assert_eq!(fjson["ok1"], true);
    assert_eq!(fjson["ok2"], true);

    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    let body1_start = reqs[0].windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    assert_eq!(&reqs[0][body1_start..], sample_bytes.as_slice());

    let req2_lossy = String::from_utf8_lossy(&reqs[1]);
    assert!(req2_lossy.contains("multipart/form-data; boundary=----MioClipBoundary"));
    assert!(req2_lossy.contains("name=\"meta\"\r\n\r\nhello"));
    assert!(req2_lossy.contains("filename=\"shot.png\""));
    assert!(req2_lossy.contains("Content-Type: image/png"));
    assert!(
        reqs[1]
            .windows(sample_bytes.len())
            .any(|w| w == sample_bytes.as_slice())
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn js_fs_extra_and_archive_roundtrip() {
    let root = std::env::temp_dir().join(format!("mioclip_js_archive_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let src_dir = root.join("src");
    let blobs = src_dir.join("blobs");
    std::fs::create_dir_all(&blobs).unwrap();
    let idx_path = src_dir.join("index.json");
    let blob_path = blobs.join("item1.txt");
    std::fs::write(&idx_path, r#"[{"id":1,"text":"hello"}]"#).unwrap();
    std::fs::write(&blob_path, "large clip payload").unwrap();

    let copy_path = root.join("index_copy.json");
    let zip_path = root.join("backup.zip");
    let extract_dir = root.join("out");

    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(format!(
        r#"
        const st = mioclip.fs.stat({idx});
        const entries = mioclip.fs.readDir({src});
        const copiedBytes = mioclip.fs.copyFile({idx}, {copy}, {{ overwrite: false }});
        const z = mioclip.archive.zip(
            [
                {idx},
                {{ path: {blobs}, name: "blobs" }},
                {{ path: {copy}, name: "meta/copy.json" }}
            ],
            {zip},
            {{ level: 6 }}
        );
        const listed = mioclip.archive.list({zip});
        const u = mioclip.archive.unzip({zip}, {out}, {{ overwrite: true }});
        const extractedBlob = mioclip.fs.readText({out_blob});
        const extractedCopy = mioclip.fs.readText({out_copy});
        return JSON.stringify({{
            st,
            entryNames: entries.map(e => e.name),
            copiedBytes,
            zipEntries: z.entries,
            zipBytes: z.bytes,
            listNames: listed.map(e => e.name),
            unzipEntries: u.entries,
            extractedBlob,
            extractedCopy
        }});
        "#,
        idx = serde_json::to_string(&idx_path.to_string_lossy().into_owned()).unwrap(),
        src = serde_json::to_string(&src_dir.to_string_lossy().into_owned()).unwrap(),
        copy = serde_json::to_string(&copy_path.to_string_lossy().into_owned()).unwrap(),
        blobs = serde_json::to_string(&blobs.to_string_lossy().into_owned()).unwrap(),
        zip = serde_json::to_string(&zip_path.to_string_lossy().into_owned()).unwrap(),
        out = serde_json::to_string(&extract_dir.to_string_lossy().into_owned()).unwrap(),
        out_blob = serde_json::to_string(
            &extract_dir
                .join("blobs")
                .join("item1.txt")
                .to_string_lossy()
                .into_owned()
        )
        .unwrap(),
        out_copy = serde_json::to_string(
            &extract_dir
                .join("meta")
                .join("copy.json")
                .to_string_lossy()
                .into_owned()
        )
        .unwrap(),
    ));
    let res = run(&code, None, None, &inv).unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&res).unwrap();
    assert_eq!(v["st"]["exists"], true);
    assert_eq!(v["st"]["isFile"], true);
    assert_eq!(v["copiedBytes"], 25);
    assert_eq!(v["zipEntries"], 3);
    assert_eq!(v["unzipEntries"], 3);
    assert_eq!(v["extractedBlob"], "large clip payload");
    assert_eq!(v["extractedCopy"], r#"[{"id":1,"text":"hello"}]"#);
    let entry_names = v["entryNames"].as_array().unwrap();
    assert!(entry_names.iter().any(|x| x == "blobs"));
    assert!(entry_names.iter().any(|x| x == "index.json"));
    let list_names = v["listNames"].as_array().unwrap();
    assert!(list_names.iter().any(|x| x == "blobs/item1.txt"));
    assert!(list_names.iter().any(|x| x == "meta/copy.json"));
    assert!(list_names.iter().any(|x| x == "index.json"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn js_crypto_apis_roundtrip() {
    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(
        r#"
        const kDateHex = mioclip.crypto.hmac("sha256", "TC3testSecretKey", "2026-12-29", "hex");
        const kDateB64 = mioclip.crypto.hmac("sha256", "TC3testSecretKey", "2026-12-29", { encoding: "base64" });
        const kSvcHex = mioclip.crypto.hmac("sha256", kDateHex, "ocr", { encoding: "hex", keyEncoding: "hex" });
        const kSvcFromB64 = mioclip.crypto.hmac("sha256", kDateB64, "ocr", "hex", "base64");
        const kSign = mioclip.crypto.hmac("sha256", kSvcHex, "tc3_request", { encoding: "hex", keyEncoding: "hex" });
        const tc3Sig = mioclip.crypto.hmac("sha256", kSign, "string-to-sign", { encoding: "hex", keyEncoding: "hex" });
        return JSON.stringify({
            md5: mioclip.crypto.hash("md5", "abc"),
            sha1: mioclip.crypto.hash("sha1", "abc"),
            sha256: mioclip.crypto.hash("sha256", "abc"),
            sha256B64: mioclip.crypto.hash("sha256", "abc", "base64"),
            hmac256: mioclip.crypto.hmac("sha256", "Jefe", "what do ya want for nothing?"),
            tc3Sig,
            kSvcFromB64,
            uuid: mioclip.crypto.uuid(),
            randHex: mioclip.crypto.randomBytes(16),
            randB64: mioclip.crypto.randomBytes(16, "base64"),
        });
        "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&res).unwrap();
    assert_eq!(v["md5"], "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(v["sha1"], "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(
        v["sha256"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        v["sha256B64"],
        "ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0="
    );
    assert_eq!(
        v["hmac256"],
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(
        v["kSvcFromB64"],
        "bceb0c3e00c07c9b881706980d4f16428bdb2ba3c2698f0d369da6e2207ba738"
    );
    assert_eq!(
        v["tc3Sig"],
        "0076a30c43d2319831ac7f8e2a98bccf7e0ef121c9849fe17a892de514a3841e"
    );
    assert_eq!(v["uuid"].as_str().unwrap().len(), 36);
    assert_eq!(v["randHex"].as_str().unwrap().len(), 32);
    assert_eq!(v["randB64"].as_str().unwrap().len(), 24);
}

#[test]
fn text_segment_native_words_and_sentences() {
    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(
        r#"
        const words = mioclip.text.segment("并已核实发布成功");
        const sentences = mioclip.text.segment("第一句。第二句！", { granularity: "sentence" });
        const detailed = mioclip.text.segment("核实发布", { detailed: true });
        const graphemes = mioclip.text.segment("👨‍👩‍👧‍👦中文", { granularity: "grapheme" });
        const cleanWords = mioclip.text.segment("你好，世界！");
        const punctDetailed = mioclip.text.segment("你好，世界！", { keepPunctuation: true, detailed: true });
        return JSON.stringify({ words, sentences, detailed, graphemes, cleanWords, punctDetailed });
        "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&res).unwrap();
    let words: Vec<&str> = v["words"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert!(!words.is_empty());
    assert_eq!(words.concat(), "并已核实发布成功");
    if words.iter().any(|w| w.chars().count() > 1) {
        assert!(words.contains(&"核实"), "words={words:?}");
        assert!(words.contains(&"发布"), "words={words:?}");
        assert!(words.contains(&"成功"), "words={words:?}");
    }

    let sentences = v["sentences"].as_array().unwrap();
    assert_eq!(sentences.len(), 2, "sentences={sentences:?}");
    assert!(sentences[0].as_str().unwrap().contains("第一句"));
    assert!(sentences[1].as_str().unwrap().contains("第二句"));

    let detailed = v["detailed"].as_array().unwrap();
    assert!(!detailed.is_empty());
    assert!(detailed[0]["start"].is_u64());
    assert!(detailed[0]["end"].is_u64());
    assert!(detailed[0]["text"].is_string());
    assert!(detailed[0]["isWordLike"].is_boolean());

    let graphemes: Vec<&str> = v["graphemes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert_eq!(graphemes, vec!["👨‍👩‍👧‍👦", "中", "文"]);

    let clean_words: Vec<&str> = v["cleanWords"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert!(!clean_words.contains(&"，"));
    assert!(!clean_words.contains(&"！"));

    let punct_detailed = v["punctDetailed"].as_array().unwrap();
    assert!(punct_detailed.iter().any(|x| x["isWordLike"] == true));
    assert!(punct_detailed.iter().any(|x| x["isWordLike"] == false));
}

#[test]
fn text_pinyin_match_and_filter_js_api() {
    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(
        r#"
        const items = [
            "剪贴板历史",
            "翻譯工具",
            "AI改写助手",
            "重庆火锅",
            "Everything 搜索"
        ];
        return JSON.stringify({
            simpInit: mioclip.text.pinyinMatch("剪贴板历史", "jtb"),
            tradInit: mioclip.text.pinyinMatch("翻譯工具", "fy"),
            tradConvert: mioclip.text.pinyinMatch("轉換格式", "zhgs"),
            fullPy: mioclip.text.pinyinMatch("翻譯工具", "fanyi"),
            partialPy: mioclip.text.pinyinMatch("翻译", "fany"),
            hetCq: mioclip.text.pinyinMatch("重庆", "cq"),
            hetZy: mioclip.text.pinyinMatch("重要", "zy"),
            mixed: mioclip.text.pinyinMatch("拼音搜索Everything", "pysousuoeve"),
            miss: mioclip.text.pinyinMatch("剪贴板", "xyz"),
            filterEmpty: mioclip.text.pinyinFilter(items, ""),
            filterFy: mioclip.text.pinyinFilter(items, "fy"),
            filterCq: mioclip.text.pinyinFilter(items, "cq"),
            filterAi: mioclip.text.pinyinFilter(items, "aigx"),
            filterEve: mioclip.text.pinyinFilter(items, "EVE"),
        });
        "#
        .into(),
    );
    let res = run(&code, None, None, &inv).unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&res).unwrap();
    assert_eq!(v["simpInit"], true);
    assert_eq!(v["tradInit"], true);
    assert_eq!(v["tradConvert"], true);
    assert_eq!(v["fullPy"], true);
    assert_eq!(v["partialPy"], true);
    assert_eq!(v["hetCq"], true);
    assert_eq!(v["hetZy"], true);
    assert_eq!(v["mixed"], true);
    assert_eq!(v["miss"], false);
    assert_eq!(v["filterEmpty"], serde_json::json!([0, 1, 2, 3, 4]));
    assert_eq!(v["filterFy"], serde_json::json!([1]));
    assert_eq!(v["filterCq"], serde_json::json!([3]));
    assert_eq!(v["filterAi"], serde_json::json!([2]));
    assert_eq!(v["filterEve"], serde_json::json!([4]));
}

#[test]
fn js_extensions_screen_and_ocr_bridge() {
    use std::sync::{Arc, Mutex};

    struct MockV07Bridge {
        invoked: Arc<Mutex<Vec<crate::InvokeExtensionRequest>>>,
        cancel_cap: Arc<Mutex<bool>>,
    }

    impl crate::host_bridge::HostActionBridge for MockV07Bridge {
        fn write_clipboard_image(&self, _path: &std::path::Path) -> bool {
            false
        }
        fn focus_and_paste(
            &self,
            _target_hwnd: isize,
            _shortcut: mioclip_core::manifest::PasteShortcut,
        ) -> bool {
            false
        }
        fn trigger_actions(&self, _text: String, _target_hwnd: isize) -> bool {
            false
        }
        fn notify_ui(&self, _extension_id: &str, _payload: serde_json::Value) -> bool {
            false
        }
        fn capture_screen_region(
            &self,
            _dest_dir: &std::path::Path,
        ) -> Result<Option<crate::ClipboardImageInfo>, String> {
            if *self.cancel_cap.lock().unwrap() {
                return Ok(None);
            }
            Ok(Some(crate::ClipboardImageInfo {
                path: "/tmp/cap.png".into(),
                width: 320,
                height: 180,
                bytes: 2048,
            }))
        }
        fn recognize_ocr(
            &self,
            _image_path: &std::path::Path,
            language: Option<&str>,
        ) -> Result<crate::OcrResult, String> {
            Ok(crate::OcrResult {
                text: "Hello\nWorld".into(),
                lines: vec![
                    crate::OcrLine {
                        text: "Hello".into(),
                    },
                    crate::OcrLine {
                        text: "World".into(),
                    },
                ],
                language: language.unwrap_or("en-US").into(),
            })
        }
        fn list_extensions(&self) -> Vec<crate::ExtensionSummaryInfo> {
            vec![
                crate::ExtensionSummaryInfo {
                    id: "com.mioclip.extension.todo".into(),
                    name: "Todo".into(),
                    version: Some("1.1.0".into()),
                    icon: Some("check-square".into()),
                    has_actions: true,
                    provides: vec!["ocr.image".into()],
                    commands: vec![crate::ExtensionCommandInfo {
                        id: "open".into(),
                        title: "Open".into(),
                        icon: None,
                    }],
                },
                crate::ExtensionSummaryInfo {
                    id: "com.mioclip.extension.tr".into(),
                    name: "Translate".into(),
                    version: Some("1.0.0".into()),
                    icon: Some("translate".into()),
                    has_actions: true,
                    provides: vec!["translate.text".into()],
                    commands: Vec::new(),
                },
            ]
        }
        fn invoke_extension(
            &self,
            req: crate::InvokeExtensionRequest,
        ) -> crate::InvokeExtensionResult {
            self.invoked.lock().unwrap().push(req);
            crate::InvokeExtensionResult::ok_void()
        }
        fn call_extension(
            &self,
            req: crate::InvokeExtensionRequest,
        ) -> crate::InvokeExtensionResult {
            if req.service.as_deref() == Some("ocr.image") {
                crate::InvokeExtensionResult::ok_data(Some(serde_json::json!({
                    "text": "hello from service",
                    "caller": req.caller_extension_id
                })))
            } else {
                crate::InvokeExtensionResult::err("service_not_found", None)
            }
        }
    }

    let invoked = Arc::new(Mutex::new(Vec::new()));
    let cancel_cap = Arc::new(Mutex::new(false));
    let bridge = Arc::new(MockV07Bridge {
        invoked: Arc::clone(&invoked),
        cancel_cap: Arc::clone(&cancel_cap),
    });

    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(
        r#"
        const exts = mioclip.extensions.list();
        const ocrExts = mioclip.extensions.list({ provides: "ocr.image" });
        const trExts = mioclip.extensions.list("translate.text");
        const invOk = mioclip.extensions.invoke("com.mioclip.extension.todo", {
            service: "ocr.image",
            payload: { imagePath: "a.png" },
            text: "Buy milk"
        });
        const callOk = await mioclip.extensions.call("com.mioclip.extension.todo", {
            service: "ocr.image",
            payload: { imagePath: "a.png" }
        });
        const callMiss = await mioclip.extensions.call("com.mioclip.extension.todo", {
            service: "unknown.cap"
        });
        const cap = await mioclip.screen.captureRegion();
        const ocr = await mioclip.ocr.recognize(cap.path, { language: "zh-CN" });
        return JSON.stringify({ exts, ocrExts, trExts, invOk, callOk, callMiss, cap, ocr });
        "#
        .into(),
    );
    let res = crate::host_bridge::with_host_action_bridge(bridge.clone(), || {
        run(&code, None, None, &inv).unwrap().unwrap()
    });
    let v: serde_json::Value = serde_json::from_str(&res).unwrap();
    assert_eq!(v["exts"].as_array().unwrap().len(), 2);
    assert_eq!(v["exts"][0]["version"], "1.1.0");
    assert_eq!(v["callOk"]["ok"], true);
    assert_eq!(v["callOk"]["data"]["text"], "hello from service");
    assert_eq!(v["callMiss"]["ok"], false);
    assert_eq!(v["callMiss"]["reason"], "service_not_found");
    assert_eq!(v["ocrExts"].as_array().unwrap().len(), 1);
    assert_eq!(v["ocrExts"][0]["id"], "com.mioclip.extension.todo");
    assert_eq!(v["trExts"].as_array().unwrap().len(), 1);
    assert_eq!(v["trExts"][0]["id"], "com.mioclip.extension.tr");
    assert_eq!(v["invOk"]["ok"], true);
    assert_eq!(v["cap"]["width"], 320);
    assert_eq!(v["ocr"]["text"], "Hello\nWorld");
    assert_eq!(v["ocr"]["language"], "zh-CN");
    assert_eq!(invoked.lock().unwrap().len(), 1);
    assert_eq!(
        invoked.lock().unwrap()[0].service.as_deref(),
        Some("ocr.image")
    );
    assert_eq!(
        invoked.lock().unwrap()[0]
            .payload
            .as_ref()
            .and_then(|p| p.get("imagePath"))
            .and_then(|x| x.as_str()),
        Some("a.png")
    );
    assert_eq!(invoked.lock().unwrap()[0].text.as_deref(), Some("Buy milk"));

    // Cancelled capture returns null, and depth limit blocks recursion.
    *cancel_cap.lock().unwrap() = true;
    let code2 = ScriptSource::Inline(
        r#"
        const cap = await mioclip.screen.captureRegion();
        const blocked = mioclip.extensions.invoke("com.mioclip.extension.todo", { text: "loop" });
        return JSON.stringify({ cap, blocked });
        "#
        .into(),
    );
    let res2 = crate::host_bridge::with_host_action_bridge(bridge, || {
        crate::host_bridge::with_invoke_depth(crate::MAX_EXTENSION_INVOKE_DEPTH, || {
            run(&code2, None, None, &inv).unwrap().unwrap()
        })
    });
    let v2: serde_json::Value = serde_json::from_str(&res2).unwrap();
    assert!(v2["cap"].is_null());
    assert_eq!(v2["blocked"]["ok"], false);
    assert_eq!(v2["blocked"]["reason"], "depth_limit");
}

#[test]
fn js_download_use_mirror_fallback_and_resolve_urls() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::Arc;

    struct MirrorBridge {
        urls: Vec<String>,
    }

    impl crate::host_bridge::HostActionBridge for MirrorBridge {
        fn write_clipboard_image(&self, _path: &std::path::Path) -> bool {
            false
        }
        fn focus_and_paste(
            &self,
            _target_hwnd: isize,
            _shortcut: mioclip_core::manifest::PasteShortcut,
        ) -> bool {
            false
        }
        fn trigger_actions(&self, _text: String, _target_hwnd: isize) -> bool {
            false
        }
        fn notify_ui(&self, _extension_id: &str, _payload: serde_json::Value) -> bool {
            false
        }
        fn resolve_mirror_urls(&self, _url: &str) -> Vec<String> {
            self.urls.clone()
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            if req.starts_with("GET /mirror-fail ") {
                let _ = stream.write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail",
                );
            } else {
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 9\r\nConnection: close\r\n\r\nmirror-ok",
                );
            }
        }
    });

    let root = std::env::temp_dir().join(format!("mioclip_js_mirror_dl_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let dest = root.join("asset.bin");
    let mirror_url = format!("http://{addr}/mirror-fail");
    let official_url = format!("http://{addr}/official-ok");
    let bridge = Arc::new(MirrorBridge {
        urls: vec![mirror_url.clone(), official_url.clone()],
    });

    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(format!(
        r#"
        const resolved = mioclip.net.resolveMirrorUrls({official});
        const dl = await mioclip.download({official}, {dest}, {{ useMirror: true }});
        return JSON.stringify({{ resolved, dl, content: mioclip.fs.readText({dest}) }});
        "#,
        official = serde_json::to_string(&official_url).unwrap(),
        dest = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap(),
    ));
    let res = crate::host_bridge::with_host_action_bridge(bridge, || {
        run(&code, None, None, &inv).unwrap().unwrap()
    });
    srv.join().unwrap();
    let v: serde_json::Value = serde_json::from_str(&res).unwrap();
    assert_eq!(v["resolved"][0], mirror_url);
    assert_eq!(v["resolved"][1], official_url);
    assert_eq!(v["dl"]["ok"], true);
    assert_eq!(v["dl"]["status"], 200);
    assert_eq!(v["content"], "mirror-ok");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn js_download_segmented_range_progress_and_download_all_mirror() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MirrorBridge {
        urls: Vec<String>,
    }

    impl crate::host_bridge::HostActionBridge for MirrorBridge {
        fn write_clipboard_image(&self, _path: &std::path::Path) -> bool {
            false
        }
        fn focus_and_paste(
            &self,
            _target_hwnd: isize,
            _shortcut: mioclip_core::manifest::PasteShortcut,
        ) -> bool {
            false
        }
        fn trigger_actions(&self, _text: String, _target_hwnd: isize) -> bool {
            false
        }
        fn notify_ui(&self, _extension_id: &str, _payload: serde_json::Value) -> bool {
            false
        }
        fn resolve_mirror_urls(&self, _url: &str) -> Vec<String> {
            self.urls.clone()
        }
    }

    let payload: Vec<u8> = (0..65_536u32)
        .map(|i| (i.wrapping_mul(31) % 251) as u8)
        .collect();
    let payload_srv = payload.clone();
    let range_hits = Arc::new(AtomicUsize::new(0));
    let range_hits_srv = Arc::clone(&range_hits);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        // Expect: 1 initial GET /seg.bin + 4 Range GET /seg.bin + 1 GET /mirror-503 + 1 GET /ok.bin
        for _ in 0..7 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let p_clone = payload_srv.clone();
            let rh = Arc::clone(&range_hits_srv);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /mirror-503 ") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail",
                    );
                    return;
                }
                if req.starts_with("GET /ok.bin ") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nall-ok!",
                    );
                    return;
                }
                let range_hdr = req.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("range")
                        .then(|| v.trim().strip_prefix("bytes="))
                        .flatten()
                });
                if let Some(spec) = range_hdr
                    && let Some((s_str, e_str)) = spec.split_once('-')
                    && let (Ok(start), Ok(end)) =
                        (s_str.trim().parse::<usize>(), e_str.trim().parse::<usize>())
                {
                    rh.fetch_add(1, Ordering::Relaxed);
                    let slice = &p_clone[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&p_clone);
                }
            });
        }
    });

    let root = std::env::temp_dir().join(format!("mioclip_js_seg_dl_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let seg_dest = root.join("seg.bin");
    let batch_dest = root.join("batch.bin");
    let seg_url = format!("http://{addr}/seg.bin");
    let mirror_503 = format!("http://{addr}/mirror-503");
    let ok_url = format!("http://{addr}/ok.bin");
    let bridge = Arc::new(MirrorBridge {
        urls: vec![mirror_503, ok_url.clone()],
    });

    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(format!(
        r#"
        const events = [];
        const dl = await mioclip.download({seg_url}, {seg_dest}, {{
            threads: 4,
            onProgress: (ev) => events.push(ev)
        }});
        const batch = mioclip.downloadAll([{{ url: {ok_url}, path: {batch_dest} }}], {{ useMirror: true }});
        return JSON.stringify({{ dl, events, batch, batchContent: mioclip.fs.readText({batch_dest}) }});
        "#,
        seg_url = serde_json::to_string(&seg_url).unwrap(),
        seg_dest = serde_json::to_string(&seg_dest.to_string_lossy().into_owned()).unwrap(),
        ok_url = serde_json::to_string(&ok_url).unwrap(),
        batch_dest = serde_json::to_string(&batch_dest.to_string_lossy().into_owned()).unwrap(),
    ));

    let res = crate::host_bridge::with_host_action_bridge(bridge, || {
        let _seg = crate::javascript::download::override_min_segment_bytes(16 * 1024);
        run(&code, None, None, &inv).unwrap().unwrap()
    });
    let _ = srv.join();

    let v: serde_json::Value = serde_json::from_str(&res).unwrap();
    assert_eq!(v["dl"]["ok"], true);
    assert_eq!(v["dl"]["bytes"], 65_536);
    assert!(range_hits.load(Ordering::Relaxed) >= 4);
    assert_eq!(std::fs::read(&seg_dest).unwrap(), payload);

    let evs = v["events"].as_array().unwrap();
    assert!(!evs.is_empty());
    let last = evs.last().unwrap();
    assert_eq!(last["loaded"], 65_536);
    assert_eq!(last["total"], 65_536);
    assert_eq!(last["percent"], 100);

    assert_eq!(v["batch"][0]["ok"], true);
    assert_eq!(v["batch"][0]["status"], 200);
    assert_eq!(v["batchContent"], "all-ok!");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn audio_api_surface_and_validation() {
    let dir = std::env::temp_dir().join(format!("mioclip_js_audio_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let txt_path = dir.join("not_audio.txt");
    std::fs::write(&txt_path, b"hello").unwrap();

    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(format!(
        r#"
        const stopOk = mioclip.audio.stop();
        const playing = mioclip.audio.isPlaying();
        const emptyPlay = mioclip.audio.play("");
        const badExtPlay = mioclip.audio.play({txt});
        const badB64 = mioclip.audio.playBase64("!!!bad!!!", "mp3");
        const emptySpeak = mioclip.audio.speak("");
        return JSON.stringify({{
            hasAll: typeof mioclip.audio.play === "function"
                && typeof mioclip.audio.playBase64 === "function"
                && typeof mioclip.audio.speak === "function"
                && typeof mioclip.audio.stop === "function"
                && typeof mioclip.audio.isPlaying === "function",
            stopOk,
            playing,
            emptyPlay,
            badExtPlay,
            badB64,
            emptySpeak
        }});
        "#,
        txt = serde_json::to_string(&txt_path.to_string_lossy().into_owned()).unwrap(),
    ));

    let res = run(&code, None, None, &inv).unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&res).unwrap();
    assert_eq!(v["hasAll"], true);
    assert_eq!(v["stopOk"], true);
    assert_eq!(v["playing"], false);
    assert_eq!(v["emptyPlay"]["ok"], false);
    assert_eq!(v["badExtPlay"]["ok"], false);
    assert_eq!(v["badB64"]["ok"], false);
    assert_eq!(v["emptySpeak"]["ok"], false);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fetch_supports_response_type_base64_for_binary_audio() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let raw_bytes: [u8; 5] = [0xFF, 0xFB, 0x90, 0x00, 0x01];
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                raw_bytes.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(&raw_bytes);
        }
    });

    let url = format!("http://{addr}/tts.mp3");
    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(format!(
        r#"
        const res = await mioclip.fetch({url}, {{ responseType: "base64" }});
        return JSON.stringify({{ ok: res.ok, status: res.status, body: res.text() }});
        "#,
        url = serde_json::to_string(&url).unwrap(),
    ));

    let out = run(&code, None, None, &inv).unwrap().unwrap();
    let _ = srv.join();
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["status"], 200);
    assert_eq!(v["body"], "//uQAAE=");
}

#[test]
fn websocket_client_roundtrip_text_binary_ping_and_close() {
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use tungstenite::Message;
    use tungstenite::protocol::CloseFrame;
    use tungstenite::protocol::frame::coding::CloseCode;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let seen_header = Arc::new(Mutex::new(None::<String>));
    let seen_header_srv = Arc::clone(&seen_header);
    let seen_bin = Arc::new(Mutex::new(None::<Vec<u8>>));
    let seen_bin_srv = Arc::clone(&seen_bin);

    let srv = std::thread::spawn(move || {
        let Ok((stream, _)) = listener.accept() else {
            return;
        };
        let mut ws = tungstenite::accept_hdr(
            stream,
            |req: &tungstenite::handshake::server::Request,
             resp: tungstenite::handshake::server::Response| {
                let tok = req
                    .headers()
                    .get("x-test-token")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                *seen_header_srv.lock().unwrap() = tok;
                Ok(resp)
            },
        )
        .unwrap();

        if let Ok(Message::Text(txt)) = ws.read() {
            let _ = ws.send(Message::Text(format!("echo:{txt}").into()));
            // Send a Ping before the Binary payload; JS recv must transparently answer Pong and skip Ping.
            let _ = ws.send(Message::Ping(vec![9, 9].into()));
            let _ = ws.send(Message::Binary(vec![0xDE, 0xAD, 0xBE, 0xEF].into()));
        }
        // Consume Pong (if arrived before binary) and binary frame [1, 2, 3].
        for _ in 0..4 {
            match ws.read() {
                Ok(Message::Pong(_)) => continue,
                Ok(Message::Binary(b)) => {
                    *seen_bin_srv.lock().unwrap() = Some(b.to_vec());
                    break;
                }
                _ => break,
            }
        }
        let _ = ws.close(Some(CloseFrame {
            code: CloseCode::Normal,
            reason: "bye".into(),
        }));
        let _ = ws.flush();
    });

    let ws_url = format!("ws://{addr}/socket");
    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(format!(
        r#"
        let badSchemeRejected = false;
        try {{
            await mioclip.net.wsConnect("http://127.0.0.1:1/bad");
        }} catch (_) {{
            badSchemeRejected = true;
        }}
        const ws = await mioclip.net.wsConnect({ws_url}, {{
            headers: {{ "X-Test-Token": "secret-ws" }},
            timeout: 5000
        }});
        await ws.send("hello-ws");
        const m1 = await ws.recv(5000);
        const m2 = await ws.recv(5000);
        await ws.sendBase64("AQID");
        const m3 = await ws.recv(5000);
        const closedAfterClose = ws.closed;
        await ws.close();
        return JSON.stringify({{ badSchemeRejected, m1, m2, m3, closedAfterClose }});
        "#,
        ws_url = serde_json::to_string(&ws_url).unwrap(),
    ));

    let out = run(&code, None, None, &inv).unwrap().unwrap();
    let _ = srv.join();
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["badSchemeRejected"], true);
    assert_eq!(v["m1"]["type"], "text");
    assert_eq!(v["m1"]["data"], "echo:hello-ws");
    assert_eq!(v["m2"]["type"], "binary");
    assert_eq!(v["m2"]["data"], "3q2+7w==");
    assert_eq!(v["m3"]["type"], "close");
    assert_eq!(v["m3"]["code"], 1000);
    assert_eq!(v["m3"]["data"], "bye");
    assert_eq!(v["closedAfterClose"], true);
    assert_eq!(seen_header.lock().unwrap().as_deref(), Some("secret-ws"));
    assert_eq!(seen_bin.lock().unwrap().as_deref(), Some(&[1u8, 2, 3][..]));
}

#[test]
#[ignore = "requires live internet access to public wss:// echo server"]
fn live_wss_tls_echo_roundtrip() {
    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(
        r#"
        const urls = ["wss://ws.postman-echo.com/raw", "wss://echo.websocket.org"];
        let ws = null;
        let usedUrl = "";
        let lastErr = "";
        for (const u of urls) {
            try {
                ws = await mioclip.net.wsConnect(u, { timeout: 10000 });
                usedUrl = u;
                break;
            } catch (e) {
                lastErr = String(e && e.message ? e.message : e);
            }
        }
        if (!ws) throw new Error("All wss echo endpoints failed: " + lastErr);
        // Exercise the 80ms read-timeout poll loop on a live rustls::StreamOwned socket
        await sleep(150);
        const token = "mioclip-wss-live-ping";
        await ws.send(token);
        let echoed = null;
        for (let i = 0; i < 4; i++) {
            const msg = await ws.recv(8000);
            if (msg.type === "text" && msg.data === token) {
                echoed = msg;
                break;
            }
            if (msg.type === "close") break;
        }
        await ws.close();
        return JSON.stringify({ usedUrl, echoed });
        "#
        .to_owned(),
    );

    let out = run(&code, None, None, &inv).unwrap().unwrap();
    eprintln!("live_wss_tls_echo_roundtrip: {out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["echoed"]["type"], "text");
    assert_eq!(v["echoed"]["data"], "mioclip-wss-live-ping");
}

#[test]
fn ui_event_file_drop_payload_reaches_js() {
    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let event = crate::ui::UiEventPayload {
        event: "fileDrop".to_owned(),
        component: "col".to_owned(),
        id: "dropzone".to_owned(),
        action: Some("handleDrop".to_owned()),
        payload: Some(serde_json::json!({ "target": "zone" })),
        value: Some(serde_json::json!({
            "paths": ["C:\\docs\\a.txt", "C:\\docs\\folder"],
            "items": [
                {
                    "path": "C:\\docs\\a.txt",
                    "name": "a.txt",
                    "isDir": false,
                    "isFile": true,
                    "size": 12,
                    "mimeType": "text/plain"
                },
                {
                    "path": "C:\\docs\\folder",
                    "name": "folder",
                    "isDir": true,
                    "isFile": false,
                    "size": 0,
                    "mimeType": ""
                }
            ],
            "links": []
        })),
        values: HashMap::new(),
        state: serde_json::Value::Null,
        text: String::new(),
        window_pinned: true,
    };
    let code = ScriptSource::Inline(
        r#"
        const ev = mioclip.input.uiEvent;
        mioclip.showText(JSON.stringify({
            event: ev.event,
            component: ev.component,
            id: ev.id,
            action: ev.action,
            target: ev.payload && ev.payload.target,
            count: ev.value.paths.length,
            first: ev.value.items[0],
            second: ev.value.items[1],
            pinned: ev.windowPinned
        }));
        "#
        .to_owned(),
    );
    let eff = crate::javascript::run_ui_event(&code, None, None, &event, &inv).unwrap();
    let crate::Effect::ShowResult { text, .. } = eff else {
        panic!("expected ShowResult, got {eff:?}");
    };
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["event"], "fileDrop");
    assert_eq!(v["component"], "col");
    assert_eq!(v["id"], "dropzone");
    assert_eq!(v["action"], "handleDrop");
    assert_eq!(v["target"], "zone");
    assert_eq!(v["count"], 2);
    assert_eq!(v["first"]["name"], "a.txt");
    assert_eq!(v["first"]["isFile"], true);
    assert_eq!(v["first"]["isDir"], false);
    assert_eq!(v["first"]["size"], 12);
    assert_eq!(v["second"]["name"], "folder");
    assert_eq!(v["second"]["isFile"], false);
    assert_eq!(v["second"]["isDir"], true);
    assert_eq!(v["second"]["size"], 0);
    assert_eq!(v["pinned"], true);
}

#[test]
fn fs_mkdir_rename_crypto_hash_file_and_image_js_apis() {
    let root = std::env::temp_dir().join(format!("mioclip_js_new_caps_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    let src_png = root.join("sample.png");
    let mut img = image::RgbaImage::new(24, 12);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = image::Rgba([(x * 10) as u8, (y * 20) as u8, 200, 255]);
    }
    img.save(&src_png).unwrap();

    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let root_json = serde_json::to_string(&root.to_string_lossy().into_owned()).unwrap();
    let png_json = serde_json::to_string(&src_png.to_string_lossy().into_owned()).unwrap();
    let code = ScriptSource::Inline(format!(
        r#"
        const root = {root_json};
        const png = {png_json};
        const sub = root + "/nested/dir";
        const okMkdir = mioclip.fs.mkdir(sub);
        const f1 = sub + "/abc.txt";
        mioclip.fs.writeText(f1, "abc");
        const sha = mioclip.crypto.hashFile("sha256", f1);
        const md5 = mioclip.crypto.hashFile("md5", f1);
        const multi = mioclip.crypto.hashFile(["sha256", "md5", "sha1"], f1);
        const f2 = root + "/moved/abc2.txt";
        const okMove = mioclip.fs.rename(f1, f2);
        const info = mioclip.image.info(png);
        const outWebp = root + "/moved/out.webp";
        const proc = mioclip.image.process(png, outWebp, {{ maxWidth: 12, format: "webp", grayscale: true }});
        return JSON.stringify({{
            okMkdir, okMove, f1Exists: mioclip.fs.exists(f1), f2Text: mioclip.fs.readText(f2),
            sha, md5, multi, info, proc
        }});
        "#
    ));
    let out = run(&code, None, None, &inv).unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["okMkdir"], true);
    assert_eq!(v["okMove"], true);
    assert_eq!(v["f1Exists"], false);
    assert_eq!(v["f2Text"], "abc");
    assert_eq!(
        v["sha"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(v["md5"], "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(v["multi"]["sha256"], v["sha"]);
    assert_eq!(v["multi"]["md5"], v["md5"]);
    assert_eq!(
        v["multi"]["sha1"],
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(v["info"]["width"], 24);
    assert_eq!(v["info"]["height"], 12);
    assert_eq!(v["info"]["format"], "png");
    assert_eq!(v["proc"]["format"], "webp");
    assert_eq!(v["proc"]["width"], 12);
    assert_eq!(v["proc"]["height"], 6);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn fs_trash_moves_file_to_recycle_bin_and_enforces_guards() {
    let root = std::env::temp_dir().join(format!("mioclip_js_trash_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    let target = root.join("sample.txt");
    std::fs::write(&target, b"trash me").unwrap();
    let target_json = serde_json::to_string(&target.to_string_lossy().into_owned()).unwrap();
    let root_path_json = serde_json::to_string(if cfg!(windows) { r"C:\" } else { "/" }).unwrap();

    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(format!(
        r#"
        const f = {target_json};
        const first = mioclip.fs.trash(f);
        const existsAfter = mioclip.fs.exists(f);
        const second = mioclip.fs.trash(f);
        let rootRejected = false;
        try {{
            mioclip.fs.trash({root_path_json});
        }} catch (_) {{
            rootRejected = true;
        }}
        return JSON.stringify({{ first, existsAfter, second, rootRejected }});
        "#
    ));
    let out = run(&code, None, None, &inv).unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["first"], true);
    assert_eq!(v["existsAfter"], false);
    assert_eq!(v["second"], false);
    assert_eq!(v["rootRejected"], true);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn fs_read_dir_recursive_and_image_scan_codes_work_in_js() {
    let root = std::env::temp_dir().join(format!("mioclip_js_batch1_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let sub = root.join("nested");
    std::fs::create_dir_all(&sub).unwrap();

    let qr_path = sub.join("qr.png");
    let qr = qrcode::QrCode::new(b"https://example.com/mioclip").unwrap();
    let w = qr.width() as u32;
    let (scale, quiet) = (4u32, 4u32);
    let mut img = image::GrayImage::from_pixel(
        (w + quiet * 2) * scale,
        (w + quiet * 2) * scale,
        image::Luma([255u8]),
    );
    for y in 0..w {
        for x in 0..w {
            if qr[(x as usize, y as usize)] == qrcode::Color::Dark {
                for dy in 0..scale {
                    for dx in 0..scale {
                        img.put_pixel(
                            (x + quiet) * scale + dx,
                            (y + quiet) * scale + dy,
                            image::Luma([0u8]),
                        );
                    }
                }
            }
        }
    }
    img.save(&qr_path).unwrap();
    std::fs::write(sub.join("ignore.txt"), b"skip").unwrap();

    let root_json = serde_json::to_string(&root.to_string_lossy().into_owned()).unwrap();
    let qr_json = serde_json::to_string(&qr_path.to_string_lossy().into_owned()).unwrap();
    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(format!(
        r#"
        const files = mioclip.fs.readDir({root_json}, {{ recursive: true, extensions: ["png"] }});
        const codes = mioclip.image.scanCodes({qr_json}, {{ formats: ["qr"] }});
        const re = /mioclip$/;
        const matched = codes.length > 0 && re.test(codes[0].text);
        return JSON.stringify({{ files, codes, matched }});
        "#
    ));
    let out = run(&code, None, None, &inv).unwrap().unwrap();
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["files"].as_array().unwrap().len(), 1);
    assert_eq!(v["files"][0]["relativePath"], "nested/qr.png");
    assert_eq!(v["codes"][0]["format"], "QR_CODE");
    assert_eq!(v["codes"][0]["text"], "https://example.com/mioclip");
    assert_eq!(v["matched"], true);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn context_exposes_theme_and_cached_system_dirs() {
    let options = HashMap::new();
    let inv = test_inv("", "", &options);
    let code = ScriptSource::Inline(
        r#"
        return JSON.stringify({
            theme: mioclip.context.theme,
            homeDir: mioclip.context.homeDir,
            desktopDir: mioclip.context.desktopDir,
            downloadsDir: mioclip.context.downloadsDir,
            tempDir: mioclip.context.tempDir
        });
        "#
        .into(),
    );

    crate::set_context_theme(true);
    let dark_raw = run(&code, None, None, &inv).unwrap().unwrap();
    let dark_v: serde_json::Value = serde_json::from_str(&dark_raw).unwrap();
    assert_eq!(dark_v["theme"], "dark");
    assert!(!dark_v["tempDir"].as_str().unwrap_or("").is_empty());
    assert!(dark_v["homeDir"].is_string());
    assert!(dark_v["desktopDir"].is_string());
    assert!(dark_v["downloadsDir"].is_string());

    crate::set_context_theme(false);
    let light_raw = run(&code, None, None, &inv).unwrap().unwrap();
    let light_v: serde_json::Value = serde_json::from_str(&light_raw).unwrap();
    assert_eq!(light_v["theme"], "light");
}

#[test]
fn qrcode_extension_round_trips_through_scan_codes_across_versions() {
    let ext_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../mioclip-extensions/extensions/QRCode.mioclipext");
    if !ext_dir.is_dir() {
        return;
    }
    let loaded = mioclip_ext::config::load_package(&ext_dir).unwrap();
    let built = mioclip_ext::model::Extension::from_value(&loaded.value).unwrap();
    let compiled = mioclip_ext::compile_extension_in(&built.extension, Some(&ext_dir)).unwrap();
    let mioclip_ext::CompiledKind::JavaScript { source } = &compiled.actions[0].kind else {
        panic!("expected JS action in QRCode.mioclipext");
    };

    let root = std::env::temp_dir().join(format!("mioclip_qr_ext_rt_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    // Covers V1 (short ASCII), V3 (exact user string), UTF-8 Chinese, and V7+ (version-info bits).
    let long_v8 = "https://mioclip.github.io/docs/extensions/qr-round-trip-verification?"
        .to_owned()
        + &"param=value12345&".repeat(6);
    let cases = [
        ("v1", "mioclip"),
        ("v3", "ormation about this error, try `rustc --"),
        ("zh", "你好 MioClip 二维码扫码实测"),
        ("v8", long_v8.as_str()),
    ];

    let opts = HashMap::new();
    for (tag, payload) in cases {
        let inv = test_inv(payload, payload, &opts);
        let outcome = run_outcome(source, Some(&ext_dir), None, &inv)
            .unwrap_or_else(|e| panic!("QRCode {tag} failed: {e}"));
        let svg = outcome
            .show_image
            .and_then(|i| i.svg)
            .unwrap_or_else(|| panic!("QRCode {tag} returned no SVG"));

        // Parse viewBox="0 0 N N" and M{x},{y}h1v1h-1z modules from the generated SVG.
        let vb_start = svg.find("viewBox=\"0 0 ").unwrap() + 13;
        let vb_end = svg[vb_start..].find(' ').unwrap() + vb_start;
        let modules: u32 = svg[vb_start..vb_end].parse().unwrap();
        let scale = 6u32;
        let mut img =
            image::GrayImage::from_pixel(modules * scale, modules * scale, image::Luma([255u8]));
        for seg in svg.split('M').skip(1) {
            let Some(end) = seg.find('h') else {
                continue;
            };
            let Some((xs, ys)) = seg[..end].split_once(',') else {
                continue;
            };
            let (Ok(mx), Ok(my)) = (xs.parse::<u32>(), ys.parse::<u32>()) else {
                continue;
            };
            for dy in 0..scale {
                for dx in 0..scale {
                    img.put_pixel(mx * scale + dx, my * scale + dy, image::Luma([0u8]));
                }
            }
        }
        let png_path = root.join(format!("{tag}.png"));
        img.save(&png_path).unwrap();

        let decoded = crate::image_ops::scan_codes(
            &png_path.to_string_lossy(),
            &crate::image_ops::ScanCodesOptions::default(),
        )
        .unwrap();
        assert_eq!(decoded.len(), 1, "expected {tag} QR to decode");
        assert_eq!(decoded[0].format, "QR_CODE");
        assert_eq!(decoded[0].text, payload, "mismatch on {tag}");
    }

    let _ = std::fs::remove_dir_all(&root);
}
