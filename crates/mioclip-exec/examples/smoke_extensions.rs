//! End-to-end execution smoke tests against real `.mioclipext` packages.
//!
//! Run with:
//! `cargo run -p mioclip-exec --example smoke_extensions -- <path-to-extensions-dir>`

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread;

use mioclip_core::capture::clipboard::{self, ClipboardBackup};
use mioclip_exec::{Effect, ExecError, Invocation, run};
use mioclip_ext::config::load_package;
use mioclip_ext::model::{Extension, OptionType};
use mioclip_ext::{CompiledAction, CompiledKind, Modifiers, compile_extension_in};

struct ClipboardGuard(Option<ClipboardBackup>);

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        if let Some(backup) = self.0.take() {
            backup.restore(None);
        }
    }
}

struct LoadedBundle {
    dir: PathBuf,
    actions: Vec<CompiledAction>,
    defaults: HashMap<String, String>,
    boolean_options: HashSet<String>,
}

fn flatten_actions(actions: Vec<CompiledAction>) -> Vec<CompiledAction> {
    let mut out = Vec::new();
    for action in actions {
        match action.kind {
            CompiledKind::Submenu { items } => out.extend(flatten_actions(items)),
            _ => out.push(action),
        }
    }
    out
}

fn load_bundle(ext_root: &Path, folder: &str) -> LoadedBundle {
    let dir = ext_root.join(folder);
    let loaded = load_package(&dir).unwrap_or_else(|e| panic!("load {folder}: {e}"));
    let built =
        Extension::from_value(&loaded.value).unwrap_or_else(|e| panic!("build {folder}: {e}"));
    let mut defaults = HashMap::new();
    let mut boolean_options = HashSet::new();
    for opt in &built.extension.options {
        if matches!(opt.kind, OptionType::Heading) {
            continue;
        }
        if matches!(opt.kind, OptionType::Boolean) {
            boolean_options.insert(opt.identifier.clone());
        }
        let val = match &opt.kind {
            OptionType::Multiple { values, .. } => opt
                .default_value
                .clone()
                .or_else(|| values.first().cloned())
                .unwrap_or_default(),
            OptionType::Boolean => opt.default_value.clone().unwrap_or_else(|| "0".into()),
            _ => opt.default_value.clone().unwrap_or_default(),
        };
        defaults.insert(opt.identifier.clone(), val);
    }
    let compiled = compile_extension_in(&built.extension, Some(&dir))
        .unwrap_or_else(|e| panic!("compile {folder}: {e}"));
    LoadedBundle {
        dir,
        actions: flatten_actions(compiled.actions),
        defaults,
        boolean_options,
    }
}

fn exec_action(
    bundle: &LoadedBundle,
    action_idx: usize,
    text: &str,
    overrides: &[(&str, &str)],
) -> Result<Effect, ExecError> {
    let action = &bundle.actions[action_idx];
    let mut opts = bundle.defaults.clone();
    for (k, v) in overrides {
        opts.insert((*k).to_owned(), (*v).to_owned());
    }
    let inv = Invocation {
        full_text: text,
        matched: text,
        html: None,
        markdown: None,
        options: &opts,
        boolean_options: Some(&bundle.boolean_options),
        number_options: None,
        item: None,
        modifiers: Modifiers::default(),
        // Keep `can_paste: false` so `paste-result` writes to clipboard cleanly without sending Ctrl+V.
        can_paste: false,
        can_cut: false,
        app_name: "SmokeTest",
        process: "smoke_test.exe",
        copy_shortcut: Default::default(),
        paste_shortcut: Default::default(),
        paste_settle_ms: None,
    };
    assert!(
        action.base.as_deref() == Some(bundle.dir.as_path()) || action.base.is_none(),
        "unexpected action base path"
    );
    run(action, &inv)
}

fn run_paste_action(
    bundle: &LoadedBundle,
    action_idx: usize,
    text: &str,
    overrides: &[(&str, &str)],
) -> String {
    let eff = exec_action(bundle, action_idx, text, overrides)
        .unwrap_or_else(|e| panic!("{} failed: {e}", bundle.actions[action_idx].title));
    assert_eq!(eff, Effect::None);
    clipboard::read_text().unwrap_or_default()
}

fn run_show_action(
    bundle: &LoadedBundle,
    action_idx: usize,
    text: &str,
    overrides: &[(&str, &str)],
) -> String {
    let eff = exec_action(bundle, action_idx, text, overrides)
        .unwrap_or_else(|e| panic!("{} failed: {e}", bundle.actions[action_idx].title));
    match eff {
        Effect::ShowResult { text, pastable, .. } => {
            assert!(!pastable);
            text
        }
        other => panic!("expected ShowResult, got {other:?}"),
    }
}

fn spawn_mock_http(
    status_line: &'static str,
    response_body: String,
) -> (u16, thread::JoinHandle<(String, String)>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept client");
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        let mut header_end = None;
        let mut content_len = 0usize;
        loop {
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n]);
            if header_end.is_none()
                && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
            {
                let end = pos + 4;
                header_end = Some(end);
                let head_str = String::from_utf8_lossy(&raw[..pos]);
                for line in head_str.lines() {
                    if let Some((k, v)) = line.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            if let Some(end) = header_end
                && raw.len() >= end + content_len
            {
                break;
            }
        }
        let split_at = header_end.unwrap_or(raw.len());
        let head = String::from_utf8_lossy(&raw[..split_at]).to_string();
        let body = String::from_utf8_lossy(&raw[split_at..]).to_string();
        let resp = format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(resp.as_bytes()).unwrap();
        stream.flush().unwrap();
        (head, body)
    });
    (port, handle)
}

fn main() {
    let no_clipboard = std::env::args().any(|a| a == "--no-clipboard");
    let ext_root = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"..\mioclip-extensions\extensions"));
    assert!(
        ext_root.is_dir(),
        "missing extensions dir: {}",
        ext_root.display()
    );

    let _clipboard_guard = if no_clipboard {
        None
    } else {
        Some(ClipboardGuard(ClipboardBackup::snapshot()))
    };
    let mut passed = 0usize;

    if !no_clipboard {
        // 1. Pinyin
        let b = load_bundle(&ext_root, "Pinyin.mioclipext");
        assert_eq!(
            run_show_action(&b, 0, "中国", &[("tone", "1")]),
            "zhōng guó"
        );
        assert_eq!(
            run_show_action(&b, 0, "中国", &[("tone", "0")]),
            "zhong guo"
        );
        passed += 1;

        // 2. UnicodeLens
        let b = load_bundle(&ext_root, "UnicodeLens.mioclipext");
        let out = run_show_action(&b, 0, "A\u{200B}中", &[]);
        assert!(
            out.contains("U+0041") && out.contains("[ZWSP] (U+200B)") && out.contains("U+4E2D")
        );
        passed += 1;

        // 3. Calculate, UnitConvert, TextStatistics, SumNumbers
        let b = load_bundle(&ext_root, "Calculate.mioclipext");
        assert_eq!(run_show_action(&b, 0, "(20+5)*4", &[]), "(20+5)*4 = 100");
        passed += 1;

        let b = load_bundle(&ext_root, "UnitConvert.mioclipext");
        assert!(run_show_action(&b, 0, "10 km", &[]).contains("6.2137 mi"));
        passed += 1;

        let b = load_bundle(&ext_root, "TextStatistics.mioclipext");
        let st = run_show_action(&b, 0, "hi 中", &[]);
        assert!(st.contains("4 字符") && st.contains("2 词"));
        passed += 1;

        let b = load_bundle(&ext_root, "SumNumbers.mioclipext");
        assert!(run_show_action(&b, 0, "10, 20 and 30", &[]).contains("求和: 60"));
        passed += 1;

        // 4. JSONFormatter + error bubble
        let b = load_bundle(&ext_root, "JSONFormatter.mioclipext");
        assert_eq!(
            run_paste_action(&b, 0, r#"{"a":1}"#, &[]),
            "{\n  \"a\": 1\n}"
        );
        assert_eq!(
            run_paste_action(&b, 1, "{\n  \"a\": 1\n}", &[]),
            r#"{"a":1}"#
        );
        assert!(
            matches!(exec_action(&b, 0, "{bad", &[]), Err(ExecError::JavaScript(m)) if m.contains("JSON 解析失败"))
        );
        passed += 1;

        // 5. Base64 + error bubble
        let b = load_bundle(&ext_root, "Base64.mioclipext");
        assert_eq!(
            run_paste_action(&b, 0, "你好", &[("url_safe", "0")]),
            "5L2g5aW9"
        );
        assert_eq!(
            run_paste_action(&b, 1, "5L2g5aW9", &[("url_safe", "0")]),
            "你好"
        );
        assert_eq!(
            run_paste_action(&b, 0, "a+b?", &[("url_safe", "1")]),
            "YStiPw"
        );
        assert!(
            matches!(exec_action(&b, 1, "%%%bad%%%", &[]), Err(ExecError::JavaScript(m)) if m.contains("Base64 解码失败"))
        );
        passed += 1;

        // 6. TimestampConvert + error bubble
        let b = load_bundle(&ext_root, "TimestampConvert.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "1700000000", &[]).len(), 19);
        assert!(run_paste_action(&b, 0, "1700000000123", &[]).ends_with(".123"));
        assert!(
            matches!(exec_action(&b, 0, "abc", &[]), Err(ExecError::JavaScript(m)) if m.contains("无效的时间戳"))
        );
        assert_eq!(run_paste_action(&b, 1, "now", &[]).len(), 10);
        passed += 1;

        // 7. CopyURLs (including bare domains & error bubble)
        let b = load_bundle(&ext_root, "CopyURLs.mioclipext");
        let urls = run_paste_action(
            &b,
            0,
            "see https://a.com/x, www.b.com/y and apple.com.",
            &[],
        );
        assert_eq!(
            urls,
            "https://a.com/x\nhttps://www.b.com/y\nhttps://apple.com"
        );
        assert!(
            matches!(exec_action(&b, 0, "no links", &[]), Err(ExecError::JavaScript(m)) if m.contains("没有找到"))
        );
        passed += 1;

        // 8. LinkCleaner (scheme + www + bare domain with query)
        let b = load_bundle(&ext_root, "LinkCleaner.mioclipext");
        let cleaned = run_paste_action(
            &b,
            0,
            "https://example.com/p?utm_source=x&id=1 www.foo.com/q?fbclid=2&k=3 bar.org/x?utm_medium=z&ok=9",
            &[],
        );
        assert_eq!(
            cleaned,
            "https://example.com/p?id=1 www.foo.com/q?k=3 bar.org/x?ok=9"
        );
        passed += 1;

        // 9. SortLines (QuickJS case-insensitive & case-sensitive)
        let b = load_bundle(&ext_root, "SortLines.mioclipext");
        assert_eq!(
            run_paste_action(&b, 0, "b\nA\nc", &[("case_sensitive", "0")]),
            "A\nb\nc"
        );
        assert_eq!(
            run_paste_action(&b, 0, "a\nB", &[("case_sensitive", "0")]),
            "a\nB"
        );
        assert_eq!(
            run_paste_action(&b, 0, "a\nB", &[("case_sensitive", "1")]),
            "B\na"
        );
        assert_eq!(
            run_paste_action(&b, 1, "a\nB", &[("case_sensitive", "0")]),
            "B\na"
        );
        assert_eq!(
            run_paste_action(&b, 2, "a\nA\nb", &[("case_sensitive", "0")]),
            "a\nb"
        );
        passed += 1;

        // 10. Remainder of core offline transforms
        let b = load_bundle(&ext_root, "TradSim.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "國語電話", &[]), "国语电话");
        assert_eq!(run_paste_action(&b, 1, "国语电话", &[]), "國語電話");
        passed += 1;

        let b = load_bundle(&ext_root, "Brackets.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "x", &[]), "(x)");
        assert_eq!(run_paste_action(&b, 6, "x", &[]), "《x》");
        passed += 1;

        let b = load_bundle(&ext_root, "Quotes.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "x", &[]), "\"x\"");
        passed += 1;

        let b = load_bundle(&ext_root, "CaseConverter.mioclipext");
        assert_eq!(run_paste_action(&b, 2, "hello_world", &[]), "helloWorld");
        assert_eq!(run_paste_action(&b, 5, "helloWorld", &[]), "hello_world");
        passed += 1;

        let b = load_bundle(&ext_root, "MarkdownTools.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "x", &[]), "**x**");
        assert_eq!(run_paste_action(&b, 5, "a\nb", &[]), "- a\n- b");
        passed += 1;

        let b = load_bundle(&ext_root, "Slugify.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "Café & Tea!", &[]), "cafe-tea");
        passed += 1;

        let b = load_bundle(&ext_root, "ROT13.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "uryyb", &[]), "hello");
        passed += 1;

        let b = load_bundle(&ext_root, "HTMLEncode.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "<a>", &[]), "&lt;a&gt;");
        assert_eq!(run_paste_action(&b, 1, "&lt;a&gt;", &[]), "<a>");
        passed += 1;

        let b = load_bundle(&ext_root, "URLEncode.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "a b", &[]), "a%20b");
        assert_eq!(run_paste_action(&b, 1, "a%20b", &[]), "a b");
        passed += 1;

        let b = load_bundle(&ext_root, "FullHalfWidth.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "ＡＢＣ", &[]), "ABC");
        assert_eq!(run_paste_action(&b, 1, "ABC", &[]), "ＡＢＣ");
        passed += 1;

        let b = load_bundle(&ext_root, "PoorText.mioclipext");
        assert_eq!(
            run_paste_action(&b, 0, "<p>hi&nbsp;world</p>", &[]),
            "hi world"
        );
        passed += 1;

        let b = load_bundle(&ext_root, "CommaList.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "a, b", &[]), "a\nb");
        assert_eq!(run_paste_action(&b, 1, "a\nb", &[]), "a, b");
        passed += 1;

        let b = load_bundle(&ext_root, "JoinLines.mioclipext");
        assert_eq!(
            run_paste_action(&b, 0, "a\nb", &[("delimiter", "space")]),
            "a b"
        );
        passed += 1;

        let b = load_bundle(&ext_root, "RemoveSpaces.mioclipext");
        assert_eq!(run_paste_action(&b, 0, " a   b ", &[]), "a b");
        assert_eq!(run_paste_action(&b, 1, " a   b ", &[]), "ab");
        passed += 1;

        let b = load_bundle(&ext_root, "ReverseLines.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "1\n2", &[]), "2\n1");
        passed += 1;

        let b = load_bundle(&ext_root, "ShuffleLines.mioclipext");
        assert_eq!(run_paste_action(&b, 0, "onlyone", &[]), "onlyone");
        passed += 1;

        // 11. HashGenerator (pure JS MD5 + SHA-256, ASCII & UTF-8 CJK)
        let b = load_bundle(&ext_root, "HashGenerator.mioclipext");
        let md5_low = run_paste_action(&b, 0, "hello", &[("uppercase", "0")]);
        assert_eq!(md5_low, "5d41402abc4b2a76b9719d911017c592");
        let sha_up = run_paste_action(&b, 1, "hello", &[("uppercase", "1")]);
        assert_eq!(
            sha_up,
            "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824"
        );
        let md5_cjk = run_paste_action(&b, 0, "你好", &[("uppercase", "0")]);
        assert_eq!(md5_cjk, "7eca689f0d3389d9dea66ae112e5cfd7");
        let sha_cjk = run_paste_action(&b, 1, "你好", &[("uppercase", "0")]);
        assert_eq!(
            sha_cjk,
            "670d9743542cae3ea7ebe36af56bd53648b0a1126162e78d81a32934a711302e"
        );
        passed += 1;

        // 12. OpenAIChat (missing key failure + mock HTTP completion)
        let b = load_bundle(&ext_root, "OpenAIChat.mioclipext");
        assert!(
            matches!(exec_action(&b, 0, "hi", &[("apiKey", "")]), Err(ExecError::JavaScript(m)) if m.contains("API Key"))
        );
        let (port, srv) = spawn_mock_http(
            "200 OK",
            r#"{"choices":[{"message":{"content":"mock openai reply"}}]}"#.to_owned(),
        );
        let base_url = format!("http://127.0.0.1:{port}/v1");
        let reply = run_show_action(
            &b,
            0,
            "hello",
            &[
                ("baseUrl", &base_url),
                ("apiKey", "sk-test"),
                ("outputMode", "show"),
            ],
        );
        assert_eq!(reply, "mock openai reply");
        let (head, body) = srv.join().unwrap();
        assert!(head.contains("/v1/chat/completions") && body.contains("hello"));
        passed += 1;

        // 13. Ollama (mock HTTP completion)
        let b = load_bundle(&ext_root, "Ollama.mioclipext");
        let (port, srv) = spawn_mock_http(
            "200 OK",
            r#"{"message":{"content":"mock ollama reply"}}"#.to_owned(),
        );
        let endpoint = format!("http://127.0.0.1:{port}");
        let reply = run_show_action(
            &b,
            0,
            "hello ollama",
            &[("endpoint", &endpoint), ("outputMode", "show")],
        );
        assert_eq!(reply, "mock ollama reply");
        let (head, body) = srv.join().unwrap();
        assert!(head.contains("/api/chat") && body.contains("hello ollama"));
        passed += 1;

        // 14. PotTranslate (mock HTTP POST /)
        let b = load_bundle(&ext_root, "PotTranslate.mioclipext");
        let (port, srv) = spawn_mock_http("200 OK", "ok".to_owned());
        let port_str = port.to_string();
        let eff = exec_action(&b, 0, "hello pot", &[("port", &port_str)]).unwrap();
        assert_eq!(eff, Effect::None);
        let (head, body) = srv.join().unwrap();
        assert!(head.starts_with("POST / ") && body == "hello pot");
        passed += 1;

        // 15. SottoTranslate (validation + detect + optional live invocation with --live-sotto)
        let b = load_bundle(&ext_root, "SottoTranslate.mioclipext");
        assert!(
            matches!(exec_action(&b, 0, "hello", &[("exe_path", "")]), Err(ExecError::JavaScript(m)) if m.contains("Sotto.exe"))
        );
        assert!(
            matches!(exec_action(&b, 0, "hello", &[("exe_path", r"C:\__missing__\Sotto.exe")]), Err(ExecError::JavaScript(m)) if m.contains("启动 Sotto 失败"))
        );
        if std::env::args().any(|a| a == "--live-sotto") {
            let detected = mioclip_core::detect::detect_installed_executable(
                &["SOTTO_EXE".into()],
                &["Sotto".into(), "doyuli.Sotto".into()],
                Some("Sotto.exe"),
                &[
                    r"%LOCALAPPDATA%\Programs\Sotto\Sotto.exe".into(),
                    r"%PROGRAMFILES%\Sotto\Sotto.exe".into(),
                ],
            )
            .expect("Sotto.exe should be detected on this machine");
            let eff = exec_action(
                &b,
                0,
                "Hello Sotto from MioClip",
                &[("exe_path", &detected)],
            )
            .expect("live Sotto CLI invocation failed");
            assert_eq!(eff, Effect::None);
            println!("LIVE_SOTTO_OK: detected={detected}");
        }
        passed += 1;

        // 16. PythonDictToJSON
        let b = load_bundle(&ext_root, "PythonDictToJSON.mioclipext");
        assert_eq!(
            run_paste_action(
                &b,
                0,
                "{'name': '张三', 'ok': True, 'off': False, 'empty': None, 'nums': (1, 2), # comment\n}",
                &[],
            ),
            "{\n  \"name\": \"张三\",\n  \"ok\": true,\n  \"off\": false,\n  \"empty\": null,\n  \"nums\": [\n    1,\n    2\n  ]\n}"
        );
        assert_eq!(
            run_paste_action(&b, 0, "{'a': [1]}", &[("indent", "4")]),
            "{\n    \"a\": [\n        1\n    ]\n}"
        );
        assert_eq!(
            run_paste_action(&b, 0, "{'a': [1, 2]}", &[("indent", "0")]),
            r#"{"a": [1, 2]}"#
        );
        assert_eq!(
            run_paste_action(
                &b,
                0,
                "{'name': '张三', 'emoji': '😀'}",
                &[("indent", "0"), ("escapeNonAscii", "1")],
            ),
            r#"{"name": "\u5f20\u4e09", "emoji": "\ud83d\ude00"}"#
        );
        assert_eq!(
            run_paste_action(
                &b,
                0,
                "{'name': '张三', 'emoji': '😀'}",
                &[("indent", "0"), ("escapeNonAscii", "0")],
            ),
            r#"{"name": "张三", "emoji": "😀"}"#
        );
        assert_eq!(
            run_paste_action(
                &b,
                0,
                "{'big': 9007199254740993123456, 'hex': 0xFF, 'oct': 0o10, 'bin': 0b1010, 'under': 1_000, 'f1': 1.0, 'f2': -0.0, 'raw': r'C:\\new\\test', 'tri': '''a\nb'''}",
                &[("indent", "0")],
            ),
            r#"{"big": 9007199254740993123456, "hex": 255, "oct": 8, "bin": 10, "under": 1000, "f1": 1.0, "f2": -0.0, "raw": "C:\\new\\test", "tri": "a\nb"}"#
        );
        assert_eq!(
            run_paste_action(&b, 0, "{True: 'a', 1: 'b'}", &[("indent", "0")]),
            r#"{"true": "b"}"#
        );
        assert!(
            matches!(exec_action(&b, 0, "   \n  ", &[]), Err(ExecError::JavaScript(m)) if m.contains("没有选中"))
        );
        assert!(
            matches!(exec_action(&b, 0, "{1, 2}", &[]), Err(ExecError::JavaScript(m)) if m.contains("set"))
        );
        assert!(
            matches!(exec_action(&b, 0, "{'a': f'{x}'}", &[]), Err(ExecError::JavaScript(m)) if m.contains("f-string"))
        );
        assert!(
            matches!(exec_action(&b, 0, "{'a': b'x'}", &[]), Err(ExecError::JavaScript(m)) if m.contains("bytes"))
        );
        assert!(
            matches!(exec_action(&b, 0, "{'a': foo}", &[]), Err(ExecError::JavaScript(m)) if m.contains("不支持的标识符"))
        );
        assert!(
            matches!(exec_action(&b, 0, "{'a': 1", &[]), Err(ExecError::JavaScript(m)) if m.contains("字典没有闭合"))
        );
        assert!(
            matches!(exec_action(&b, 0, "{'a': 1} extra", &[]), Err(ExecError::JavaScript(m)) if m.contains("结尾有多余内容"))
        );
        passed += 1;
    } // end if !no_clipboard (suites 1..=16)

    // 17. PreviewImage (inline SVG + base64 data URI)
    let b = load_bundle(&ext_root, "PreviewImage.mioclipext");
    let svg_eff = exec_action(
        &b,
        1,
        r##"<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="#000"/></svg>"##,
        &[],
    )
    .expect("PreviewImage inline SVG failed");
    assert!(matches!(svg_eff, Effect::ShowImage { svg: Some(_), .. }));
    let uri_eff = exec_action(
        &b,
        2,
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
        &[],
    )
    .expect("PreviewImage data URI failed");
    assert!(matches!(
        uri_eff,
        Effect::ShowImage {
            data_uri: Some(_),
            ..
        }
    ));
    passed += 1;

    // 18. Barcode (Code 128B & EAN-13 SVG ShowImage)
    let b = load_bundle(&ext_root, "Barcode.mioclipext");
    let bc128 = exec_action(&b, 0, "MIOCLIP-123", &[]).expect("Barcode Code128 failed");
    assert!(
        matches!(bc128, Effect::ShowImage { svg: Some(s), caption, .. } if s.contains("<rect") && caption.contains("Code 128"))
    );
    let bcean = exec_action(&b, 0, "690123456789", &[]).expect("Barcode EAN-13 failed");
    assert!(
        matches!(bcean, Effect::ShowImage { svg: Some(s), caption, .. } if s.contains("<rect") && caption.contains("EAN-13 · 6901234567892"))
    );
    passed += 1;

    // 19–22 require live clipboard writes
    if !no_clipboard {
        // 19. PanguSpacing (CJK/ASCII spacing + URL/code preservation)
        let b = load_bundle(&ext_root, "PanguSpacing.mioclipext");
        assert_eq!(
            run_paste_action(
                &b,
                0,
                "使用MioClip在Windows11上运行`fooBar`和https://example.com/a中文",
                &[],
            ),
            "使用 MioClip 在 Windows11 上运行 `fooBar` 和 https://example.com/a 中文"
        );
        passed += 1;

        // 20. MakeLink (Markdown & HTML, forward & reverse)
        let b = load_bundle(&ext_root, "MakeLink.mioclipext");
        assert!(clipboard::write_text("https://mioclip.github.io"));
        assert_eq!(
            run_paste_action(&b, 0, "MioClip", &[]),
            "[MioClip](https://mioclip.github.io)"
        );
        assert_eq!(
            run_paste_action(&b, 0, "MioClip", &[("format", "html")]),
            r#"<a href="https://mioclip.github.io">MioClip</a>"#
        );
        assert!(clipboard::write_text("官网"));
        assert_eq!(
            run_paste_action(&b, 0, "https://mioclip.github.io", &[]),
            "[官网](https://mioclip.github.io)"
        );
        passed += 1;

        // 21. QuickGenerators (UUID, NanoID, password, ISO, Unix)
        let b = load_bundle(&ext_root, "QuickGenerators.mioclipext");
        let uuid = run_paste_action(&b, 0, "", &[]);
        assert_eq!(uuid.len(), 36);
        assert_eq!(uuid.chars().nth(14), Some('4'));
        let nid = run_paste_action(&b, 1, "", &[]);
        assert_eq!(nid.len(), 21);
        let pwd = run_paste_action(&b, 2, "", &[("password_length", "20")]);
        assert_eq!(pwd.len(), 20);
        // Index 3 is separator
        let iso = run_paste_action(&b, 4, "", &[]);
        assert!(iso.ends_with('Z') && iso.contains('T'));
        let unix = run_paste_action(&b, 5, "", &[]);
        assert!(unix.parse::<u64>().unwrap_or(0) > 1_700_000_000);
        passed += 1;

        // 22. TableToMarkdown (TSV & CSV)
        let b = load_bundle(&ext_root, "TableToMarkdown.mioclipext");
        assert_eq!(
            run_paste_action(&b, 0, "Name\tScore\nAlice\t100", &[]),
            "| Name | Score |\n| --- | --- |\n| Alice | 100 |"
        );
        assert_eq!(
            run_paste_action(&b, 0, "\"A, B\",C|D\n1,2", &[("alignment", "center")],),
            "| A, B | C\\|D |\n| :---: | :---: |\n| 1 | 2 |"
        );
        passed += 1;
    } // end if !no_clipboard (suites 19..=22)

    // 23. CronExplain
    let b = load_bundle(&ext_root, "CronExplain.mioclipext");
    let eff = exec_action(&b, 0, "0 9 * * 1-5", &[]).expect("CronExplain failed");
    assert!(
        matches!(eff, Effect::ShowResult { text, preview: true, .. } if text.contains("09:00") && text.contains("• "))
    );
    let eff_alias = exec_action(&b, 0, "@daily", &[]).expect("CronExplain @daily failed");
    assert!(
        matches!(eff_alias, Effect::ShowResult { text, preview: true, .. } if text.contains("0 0 * * *"))
    );
    passed += 1;

    // 24. JSONConvert (JSON->TS, JSON->YAML, YAML->JSON using default preview mode)
    let b = load_bundle(&ext_root, "JSONConvert.mioclipext");
    let ts_eff = exec_action(
        &b,
        0,
        r#"{"id":1,"name":"Mio"}"#,
        &[("outputMode", "preview"), ("rootName", "User")],
    )
    .expect("JSONConvert to TS failed");
    assert!(
        matches!(ts_eff, Effect::ShowResult { text, preview: true, .. } if text.contains("export interface User") && text.contains("id: number;"))
    );
    let yaml_eff = exec_action(
        &b,
        1,
        r#"{"name":"Mio","tags":["rust","nsh"]}"#,
        &[("outputMode", "preview")],
    )
    .expect("JSONConvert to YAML failed");
    assert!(
        matches!(yaml_eff, Effect::ShowResult { text, preview: true, .. } if text.contains("name: Mio") && text.contains("- rust"))
    );
    let json_eff = exec_action(
        &b,
        2,
        "name: Mio\ncount: 3\nok: true\n",
        &[("outputMode", "preview")],
    )
    .expect("JSONConvert YAML to JSON failed");
    assert!(
        matches!(json_eff, Effect::ShowResult { text, preview: true, .. } if text.contains("\"name\": \"Mio\"") && text.contains("\"count\": 3"))
    );
    passed += 1;

    // 25. CurrencyConvert (mock HTTP endpoint)
    let b = load_bundle(&ext_root, "CurrencyConvert.mioclipext");
    let (port, srv) = spawn_mock_http(
        "200 OK",
        r#"{"rates":{"CNY":7.2,"EUR":0.92,"JPY":150},"time_last_update_utc":"Tue, 22 Dec 2026"}"#
            .to_owned(),
    );
    let api_base = format!("http://127.0.0.1:{port}");
    let fx_eff = exec_action(
        &b,
        0,
        "$10",
        &[("apiBase", &api_base), ("targetCurrency", "CNY")],
    )
    .expect("CurrencyConvert failed");
    let _ = srv.join();
    assert!(
        matches!(fx_eff, Effect::ShowResult { text, preview: true, .. } if text.contains("10.00 USD ≈ 72.00 CNY"))
    );
    passed += 1;

    // 26. TimezoneConvert & SubnetCalc (JS modules via populate_module)
    for (folder, sample, expect_sub) in [
        (
            "TimezoneConvert.mioclipext",
            "2026-12-22T13:00Z",
            "21:00 BJT",
        ),
        (
            "SubnetCalc.mioclipext",
            "192.168.1.0/24",
            "192.168.1.1 – 192.168.1.254",
        ),
    ] {
        let b = load_bundle(&ext_root, folder);
        let action = &b.actions[0];
        let CompiledKind::Module { source } = &action.kind else {
            panic!("{folder} expected Module");
        };
        let opts = b.defaults.clone();
        let inv = Invocation {
            full_text: sample,
            matched: sample,
            html: None,
            markdown: None,
            options: &opts,
            boolean_options: Some(&b.boolean_options),
            number_options: None,
            item: None,
            modifiers: Modifiers::default(),
            can_paste: false,
            can_cut: false,
            app_name: "SmokeTest",
            process: "smoke_test.exe",
            copy_shortcut: Default::default(),
            paste_shortcut: Default::default(),
            paste_settle_ms: None,
        };
        let dyn_actions = mioclip_exec::module_rt::populate_module(source, Some(&b.dir), &inv, 500)
            .unwrap_or_else(|e| panic!("{folder} populate_module failed: {e}"));
        assert_eq!(dyn_actions.len(), 1, "{folder} should return 1 top action");
        let joined: String = dyn_actions[0]
            .submenu
            .iter()
            .map(|a| a.title.as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            joined.contains(expect_sub),
            "{folder} expected '{expect_sub}' in '{joined}'"
        );
        passed += 1;
    }

    println!("SMOKE_EXTENSIONS_OK: {passed} extension suites passed end-to-end.");
}
