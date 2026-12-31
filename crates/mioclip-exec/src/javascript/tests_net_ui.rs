use super::super::*;
use super::test_inv;
use crate::javascript::download::TEST_DATA_DIR_QUOTA_OVERRIDE;
use std::collections::HashMap;

#[test]
fn show_card_patch_card_and_concurrent_fetch_all_work() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 512];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            let body = if req.contains("/b") { "beta" } else { "alpha" };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let script = format!(
        r#"
const ui = mioclip.ui;
mioclip.showUI({{
  title: "Multi",
  frameless: true,
  header: ui.row([
    ui.select("to", "zh-CN", [{{ label: "中文", value: "zh-CN" }}]),
    ui.toggle("speak", true)
  ]),
  blocks: [
    ui.group("a", "A", {{ status: "loading" }}, []),
    ui.group("b", "B", {{ status: "loading" }}, []),
    ui.tabs("mode", "dict", [
      {{ id: "dict", label: "Dict", children: [ui.listItem({{ id: "li1", title: "Hello", subtitle: "Sub", trailing: "1x", copy: "Hello" }})] }},
      {{ id: "ai", label: "AI", children: [ui.spacer({{ id: "sp", hidden: true }})] }}
    ])
  ]
}});
const seen = [];
const all = mioclip.fetchAll([
  {{ url: "http://{addr}/a" }},
  {{ url: "http://{addr}/b" }}
], (idx, res) => {{
  seen.push(idx + ":" + res.text());
  mioclip.patchUI(idx === 0 ? "a" : "b", {{
    status: "ok",
    children: [ui.markdown("**" + res.text() + "**")]
  }});
}});
return seen.length + "|" + all.map(r => r.text()).join(",");
"#
    );
    let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let ev_cb = std::sync::Arc::clone(&events);
    let opts = HashMap::new();
    let inv = test_inv("hello", "hello", &opts);
    let out = crate::with_live_ui(
        std::sync::Arc::new(move |u, _ign| ev_cb.lock().unwrap().push(u)),
        || run_outcome(&ScriptSource::Inline(script), None, None, &inv).expect("card script"),
    );
    server.join().unwrap();
    assert_eq!(out.text.as_deref(), Some("2|alpha,beta"));
    // Single-authority commit: when live channel is active, no duplicate Effect::ShowUi snapshot.
    assert!(out.show_ui.is_none());
    let evs = events.lock().unwrap();
    assert_eq!(evs.len(), 3); // 1 replace + 2 atomic mixed patches
    assert!(matches!(evs[0], crate::ui::UiUpdate::Replace { .. }));
    assert!(matches!(evs[1], crate::ui::UiUpdate::Batch { .. }));
    assert!(matches!(evs[2], crate::ui::UiUpdate::Batch { .. }));
    // Verify offline run populates show_ui via the same pure-Rust UiModel.
    let offline = run_outcome(
            &ScriptSource::Inline(
                r#"
const ui = mioclip.ui;
mioclip.showUI({ title: "Offline", frameless: true, blocks: [ui.group("a", "A", { status: "loading" }, []), ui.tabs("mode", "dict", [{ id: "dict", label: "Dict", children: [] }])] });
mioclip.patchUI("a", { status: "ok", children: [ui.markdown("**ok**")] });
"#
                .into(),
            ),
            None,
            None,
            &inv,
        )
        .expect("offline card script");
    let doc = offline.show_ui.expect("offline show_ui doc");
    assert!(doc.frameless);
    assert_eq!(doc.blocks.len(), 2);
    assert!(matches!(doc.blocks[0], crate::ui::UiNode::Group { .. }));
    assert!(matches!(doc.blocks[1], crate::ui::UiNode::Tabs { .. }));
}

#[test]
fn show_text_image_and_card_forward_window_opts() {
    let opts = HashMap::new();
    let inv = test_inv("hello", "hello", &opts);

    let txt = run_outcome(
            &ScriptSource::Inline(
                r#"mioclip.showText("detached note", { preview: true, window: { closeOnBlur: false, showCopy: false } });"#.into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
    assert!(txt.explicit_show && txt.show_preview);
    assert!(txt.show_window.is_movable());
    assert!(!txt.show_window.is_close_on_blur());
    assert!(!txt.show_window.is_always_on_top());
    assert_eq!(txt.show_window.show_copy, Some(false));

    let img = run_outcome(
            &ScriptSource::Inline(
                r#"mioclip.showImage('<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>', { window: { alwaysOnTop: true, showPin: false } });"#.into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
    let img_payload = img.show_image.expect("image payload");
    assert!(img_payload.window.is_movable());
    assert!(!img_payload.window.is_close_on_blur());
    assert!(img_payload.window.is_always_on_top());
    assert_eq!(img_payload.window.show_pin, Some(false));

    let card = run_outcome(
            &ScriptSource::Inline(
                r#"mioclip.showUI({ window: { movable: true, closeOnBlur: false, alwaysOnTop: false, showCopy: false }, blocks: [] });"#.into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
    let doc = card.show_ui.expect("card doc");
    assert!(doc.window.is_movable());
    assert!(!doc.window.is_close_on_blur());
    assert!(!doc.window.is_always_on_top());
    assert_eq!(doc.window.show_copy, Some(false));

    let rem_txt = run_outcome(
            &ScriptSource::Inline(
                r#"mioclip.showText("remembered", { preview: true, window: { rememberPosition: "main" } });"#.into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
    assert_eq!(rem_txt.show_window.remember_position_key(), Some("main"));

    let img_rem = run_outcome(
            &ScriptSource::Inline(
                r#"mioclip.showImage('<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>', { window: { rememberPosition: true } });"#.into(),
            ),
            None,
            None,
            &inv,
        )
        .unwrap();
    let img_p = img_rem.show_image.expect("remembered image");
    assert_eq!(img_p.window.remember_position_key(), Some("default"));
}

#[test]
fn fetch_enforces_timeout_on_stalled_server() {
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind stalled server");
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        if let Ok((_stream, _)) = listener.accept() {
            std::thread::sleep(Duration::from_secs(3));
        }
    });

    let opts = HashMap::new();
    let inv = test_inv("hello", "hello", &opts);
    let src = format!(
        r#"
            try {{
                await mioclip.fetch("http://{addr}/stall", {{ timeout: 150 }});
                return "unexpected-ok";
            }} catch (e) {{
                return "ERR:" + String(e);
            }}
            "#
    );
    let t0 = Instant::now();
    let out = run_outcome(&ScriptSource::Inline(src), None, None, &inv).unwrap();
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "expected prompt timeout, took {elapsed:?}"
    );
    assert!(
        out.text.as_deref().unwrap_or("").starts_with("ERR:"),
        "expected timeout error, got {:?}",
        out.text
    );
    drop(handle);
}

#[test]
fn fetch_stream_enforces_idle_timeout_after_initial_chunk() {
    use std::io::Write as _;
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind stream stall server");
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req = [0u8; 1024];
            let _ = std::io::Read::read(&mut stream, &mut req);
            let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n",
                );
            let _ = stream.flush();
            std::thread::sleep(Duration::from_secs(3));
        }
    });

    let opts = HashMap::new();
    let inv = test_inv("hello", "hello", &opts);
    let src = format!(
        r#"
            var got = "";
            try {{
                await mioclip.fetch("http://{addr}/stream", {{
                    timeout: 1500,
                    idleTimeout: 180,
                    onChunk: function(c) {{ got += c; }}
                }});
                return "unexpected-ok:" + got;
            }} catch (e) {{
                return got + "|" + String(e);
            }}
            "#
    );
    let t0 = Instant::now();
    let out = run_outcome(&ScriptSource::Inline(src), None, None, &inv).unwrap();
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "expected prompt idle timeout, took {elapsed:?}"
    );
    let text = out.text.unwrap_or_default();
    assert!(
        text.starts_with("hello|") && text.contains("Stream idle timeout"),
        "unexpected result: {text}"
    );
    drop(handle);
}

#[test]
fn fetch_stream_resets_idle_timeout_on_each_chunk() {
    use std::io::Write as _;
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind chunked server");
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req = [0u8; 1024];
            let _ = std::io::Read::read(&mut stream, &mut req);
            let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\n\r\n",
                );
            let _ = stream.flush();
            for part in ["a", "b", "c", "d"] {
                let _ = stream.write_all(format!("1\r\n{part}\r\n").as_bytes());
                let _ = stream.flush();
                std::thread::sleep(Duration::from_millis(80));
            }
            let _ = stream.write_all(b"0\r\n\r\n");
            let _ = stream.flush();
        }
    });

    let opts = HashMap::new();
    let inv = test_inv("hello", "hello", &opts);
    let src = format!(
        r#"
            var got = "";
            var res = await mioclip.fetch("http://{addr}/chunks", {{
                timeout: 1500,
                idleTimeout: 200,
                onChunk: function(c) {{ got += c; }}
            }});
            return got + ":" + res.status;
            "#
    );
    let out = run_outcome(&ScriptSource::Inline(src), None, None, &inv).unwrap();
    assert_eq!(out.text.as_deref(), Some("abcd:200"));
    handle.join().unwrap();
}

#[test]
fn fetch_stream_honors_cancel_promptly() {
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind cancel server");
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        if let Ok((_stream, _)) = listener.accept() {
            std::thread::sleep(Duration::from_secs(3));
        }
    });

    let flag = Arc::new(AtomicBool::new(false));
    let flag_flip = Arc::clone(&flag);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        flag_flip.store(true, Ordering::Release);
    });

    let opts = HashMap::new();
    let inv = test_inv("hello", "hello", &opts);
    let src = format!(
        r#"await mioclip.fetch("http://{addr}/cancel", {{ timeout: 5000, onChunk: function() {{}} }});"#
    );
    let t0 = Instant::now();
    let err = crate::with_cancel(flag, || {
        run_outcome(&ScriptSource::Inline(src), None, None, &inv)
    })
    .err()
    .expect("expected Cancelled error");
    let elapsed = t0.elapsed();
    assert!(
        matches!(err, ExecError::Cancelled),
        "expected Cancelled, got {err:?}"
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "expected prompt cancel, took {elapsed:?}"
    );
    drop(handle);
}

#[test]
fn js_console_log_enforces_per_run_quota_against_flood() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let log_path = std::env::temp_dir()
        .join(format!("mioclip_js_quota_{nanos}"))
        .join("diagnostic.log");
    mioclip_core::diag_log::init_for_path(log_path.clone());
    mioclip_core::diag_log::set_verbose(true);

    let opts = HashMap::new();
    let inv = test_inv("hello", "hello", &opts);
    let src = r#"
            for (var i = 0; i < 300; i++) {
                console.log("loop-msg-" + i);
            }
            return "done";
        "#;
    let out = run_outcome(
        &ScriptSource::Inline(src.into()),
        None,
        Some("flood.ext"),
        &inv,
    )
    .unwrap();
    assert_eq!(out.text.as_deref(), Some("done"));
    mioclip_core::diag_log::flush_log_file(&log_path);
    mioclip_core::diag_log::set_verbose(false);

    let content = std::fs::read_to_string(&log_path).unwrap();
    assert!(content.contains("console log quota exceeded for this run"));
    let logged = content.matches("loop-msg-").count();
    assert!(
        logged <= MAX_JS_LOG_ENTRIES_PER_RUN,
        "expected <= {MAX_JS_LOG_ENTRIES_PER_RUN} logged lines, got {logged}"
    );
    if let Some(parent) = log_path.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
}

#[test]
fn ui_engine_js_apis_batch_state_toast_progress_and_view_stack() {
    let opts = HashMap::new();
    let inv = test_inv("hello", "hello", &opts);
    let script = r#"
const ui = mioclip.ui;
mioclip.showUI({
  title: "UI Engine",
  state: { turn: 0 },
  blocks: [
    ui.col([], { id: "chat" }),
    ui.input("prompt", "hi"),
    ui.progress(0.25, { id: "prog", label: "25%" })
  ]
});
// Atomic failure rolls back prompt + turn.
const failAccepted = mioclip.patchUI([
  { op: "patchNode", id: "prompt", patch: { value: "" } },
  { op: "setState", value: { turn: 1 }, merge: true },
  { op: "patchNode", id: "missing", patch: { text: "boom" } }
]);
// BestEffort skips missing op and commits valid ones.
const beAccepted = mioclip.patchUI([
  { op: "appendChildren", id: "chat", children: [ui.text("msg1", { id: "m1" })] },
  { op: "patchNode", id: "missing", patch: { text: "skip" } },
  { op: "patchNode", id: "prog", patch: { value: null } }
], { mode: "bestEffort" });
const stOk = mioclip.setUIState({ turn: 2, tag: "ok" });
const toastOk = mioclip.toast("已保存", "success", 1200);
const pushOk = mioclip.pushUI({ title: "Detail", blocks: [ui.text("subpage")] });
const popOk = mioclip.popUI();
return [failAccepted, beAccepted, stOk, toastOk, pushOk, popOk].join(",");
"#;
    // Offline mode: executes directly through pure-Rust UiModel.
    let offline = run_outcome(&ScriptSource::Inline(script.into()), None, None, &inv).unwrap();
    assert_eq!(
        offline.text.as_deref(),
        Some("false,true,true,true,true,true")
    );
    let doc = offline.show_ui.expect("offline show_ui");
    assert_eq!(doc.state["turn"], 2);
    assert_eq!(doc.state["tag"], "ok");
    // Prompt was NOT cleared by the failed atomic batch!
    let crate::ui::UiNode::Input { value, .. } = &doc.blocks[1] else {
        panic!("expected input");
    };
    assert_eq!(value, "hi");
    // Progress value was cleared to None (indeterminate) by bestEffort patch.
    let crate::ui::UiNode::Progress { value: pv, .. } = &doc.blocks[2] else {
        panic!("expected progress");
    };
    assert_eq!(*pv, None);

    // Online live mode: emits strictly via live channel with NO duplicate show_ui snapshot.
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_cb = std::sync::Arc::clone(&seen);
    let live = crate::with_live_ui(
        std::sync::Arc::new(move |u, _ign| seen_cb.lock().unwrap().push(u)),
        || run_outcome(&ScriptSource::Inline(script.into()), None, None, &inv).unwrap(),
    );
    assert!(live.show_ui.is_none());
    let evs = seen.lock().unwrap();
    assert_eq!(evs.len(), 7); // showUI + 2 batches + setState + toast + pushUI + popUI
    assert!(matches!(evs[0], crate::ui::UiUpdate::Replace { .. }));
    assert!(matches!(evs[4], crate::ui::UiUpdate::Batch { .. }));
}

#[test]
fn javascript_download_caches_binary_image_and_enforces_limits() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    // Valid 1x1 transparent PNG (67 bytes).
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().unwrap();
    let img_hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&img_hits);
    let server = std::thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let first_line = req.lines().next().unwrap_or("");
            if first_line.starts_with("GET /img.png ") {
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    PNG_1X1.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(PNG_1X1);
            } else if first_line.starts_with("GET /missing ") {
                let body = b"not found";
                let hdr = format!(
                    "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(body);
            } else if first_line.starts_with("GET /big.bin ") {
                let body = vec![0u8; 2048];
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(&body);
            }
            let _ = stream.flush();
        }
    });

    let root = std::env::temp_dir().join(format!("mioclip_js_dl_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data_root = root.join("local-data");
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let script = format!(
        r#"const dir = mioclip.context.dataDir;
            const imgPath = dir + "/a.png";
            const r1 = await mioclip.download("{base_url}/img.png", imgPath, {{ overwrite: false }});
            const r2 = await mioclip.download("{base_url}/img.png", imgPath, {{ overwrite: false }});
            const rMiss = await mioclip.download("{base_url}/missing", dir + "/miss.png");
            let bigErr = "";
            try {{
                await mioclip.download("{base_url}/big.bin", dir + "/big.bin", {{ maxBytes: 512 }});
            }} catch (e) {{
                bigErr = String(e.message || e);
            }}
            let schemeErr = "";
            try {{
                await mioclip.download("file:///etc/passwd", dir + "/bad.txt");
            }} catch (e) {{
                schemeErr = String(e.message || e);
            }}
            mioclip.showUI({{ blocks: [mioclip.ui.image(r1.path)] }});
            return JSON.stringify({{ r1, r2, rMiss, bigErr, schemeErr }});"#
    );

    let outcome = crate::with_extension_scope(
        None,
        None,
        Some(data_root.clone()),
        "com.example.dl".into(),
        || run_outcome(&ScriptSource::Inline(script), None, None, &inv).unwrap(),
    );
    let _ = server.join();

    let v: serde_json::Value = serde_json::from_str(outcome.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["r1"]["ok"], true);
    assert_eq!(v["r1"]["status"], 200);
    assert_eq!(v["r1"]["cached"], false);
    assert_eq!(v["r1"]["contentType"], "image/png");
    assert_eq!(v["r1"]["bytes"], PNG_1X1.len() as u64);

    assert_eq!(v["r2"]["ok"], true);
    assert_eq!(v["r2"]["status"], 0);
    assert_eq!(v["r2"]["cached"], true);
    assert_eq!(v["r2"]["bytes"], PNG_1X1.len() as u64);
    assert_eq!(
        img_hits.load(Ordering::SeqCst),
        1,
        "second download with overwrite: false must hit local cache"
    );

    let saved_path = v["r1"]["path"].as_str().unwrap();
    assert_eq!(std::fs::read(saved_path).unwrap(), PNG_1X1);

    assert_eq!(v["rMiss"]["ok"], false);
    assert_eq!(v["rMiss"]["status"], 404);
    assert_eq!(v["rMiss"]["bytes"], 0);

    assert!(v["bigErr"].as_str().unwrap().contains("exceeds"));
    assert!(v["schemeErr"].as_str().unwrap().contains("http"));

    let ext_dir = crate::storage::extension_data_dir(&data_root, "com.example.dl");
    assert!(!ext_dir.join("miss.png").exists());
    assert!(!ext_dir.join("big.bin").exists());
    let leftovers: Vec<_> = std::fs::read_dir(&ext_dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".mioclip-dl-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "no leftover temp download files allowed"
    );

    let card = outcome.show_ui.expect("expected ShowUi");
    assert!(matches!(
        &card.blocks[0],
        crate::ui::UiNode::Image {
            file_path: Some(_),
            ..
        }
    ));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn javascript_download_all_concurrent_pool_and_cache() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().unwrap();
    let img_hits = Arc::new(AtomicUsize::new(0));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&img_hits);
    let cur_srv = Arc::clone(&in_flight);
    let max_srv = Arc::clone(&max_in_flight);

    let server = std::thread::spawn(move || {
        let mut workers = Vec::new();
        for _ in 0..5 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let hits_w = Arc::clone(&hits_srv);
            let cur_w = Arc::clone(&cur_srv);
            let max_w = Arc::clone(&max_srv);
            workers.push(std::thread::spawn(move || {
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    if first_line.starts_with("GET /img/") {
                        hits_w.fetch_add(1, Ordering::SeqCst);
                        let now = cur_w.fetch_add(1, Ordering::SeqCst) + 1;
                        max_w.fetch_max(now, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(60));
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            PNG_1X1.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(PNG_1X1);
                        let _ = stream.flush();
                        cur_w.fetch_sub(1, Ordering::SeqCst);
                    } else {
                        let body = b"missing";
                        let hdr = format!(
                            "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(body);
                        let _ = stream.flush();
                    }
                }));
        }
        for w in workers {
            let _ = w.join();
        }
    });

    let root = std::env::temp_dir().join(format!("mioclip_js_dl_all_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data_root = root.join("local-data");
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let script = format!(
        r#"const dir = mioclip.context.dataDir;
            const tasks = [
                {{ url: "{base_url}/img/1.png", path: dir + "/1.png" }},
                {{ url: "{base_url}/img/2.png", path: dir + "/2.png" }},
                {{ url: "{base_url}/img/3.png", path: dir + "/3.png" }},
                {{ url: "{base_url}/img/4.png", path: dir + "/4.png" }},
                {{ url: "{base_url}/missing", path: dir + "/miss.png" }}
            ];
            const cbIdx = [];
            const first = mioclip.downloadAll(tasks, function(idx, res) {{
                cbIdx.push({{ idx, ok: res.ok, status: res.status }});
            }}, {{ concurrency: 2, overwrite: false }});
            const second = mioclip.downloadAll(tasks.slice(0, 4), {{ concurrency: 2, overwrite: false }});
            return JSON.stringify({{ cbCount: cbIdx.length, first, second }});"#
    );

    let outcome = crate::with_extension_scope(
        None,
        None,
        Some(data_root.clone()),
        "com.example.dlall".into(),
        || run_outcome(&ScriptSource::Inline(script), None, None, &inv).unwrap(),
    );
    let _ = server.join();

    let v: serde_json::Value = serde_json::from_str(outcome.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["cbCount"], 5);
    assert_eq!(img_hits.load(Ordering::SeqCst), 4);
    assert!(
        max_in_flight.load(Ordering::SeqCst) <= 2,
        "concurrency cap 2 must be respected"
    );
    assert_eq!(
        max_in_flight.load(Ordering::SeqCst),
        2,
        "expected real parallel downloads (max_in_flight=2)"
    );

    let ext_dir = crate::storage::extension_data_dir(&data_root, "com.example.dlall");
    for i in 0..4 {
        assert_eq!(v["first"][i]["ok"], true);
        assert_eq!(v["first"][i]["cached"], false);
        assert_eq!(v["first"][i]["status"], 200);
        assert_eq!(
            std::fs::read(ext_dir.join(format!("{}.png", i + 1))).unwrap(),
            PNG_1X1
        );

        assert_eq!(v["second"][i]["ok"], true);
        assert_eq!(v["second"][i]["cached"], true);
        assert_eq!(v["second"][i]["status"], 0);
    }
    assert_eq!(v["first"][4]["ok"], false);
    assert_eq!(v["first"][4]["status"], 404);
    assert!(!ext_dir.join("miss.png").exists());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn javascript_promise_all_and_race_run_fetch_download_sleep_concurrently() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().unwrap();
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let cur_srv = Arc::clone(&in_flight);
    let max_srv = Arc::clone(&max_in_flight);

    let _server = std::thread::spawn(move || {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let cur_w = Arc::clone(&cur_srv);
            let max_w = Arc::clone(&max_srv);
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                if first_line.starts_with("GET /slow ") {
                    std::thread::sleep(Duration::from_millis(1200));
                    let body = b"slow";
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(body);
                } else if first_line.starts_with("GET /img.png ") {
                    let now = cur_w.fetch_add(1, Ordering::SeqCst) + 1;
                    max_w.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(80));
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        PNG_1X1.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(PNG_1X1);
                    cur_w.fetch_sub(1, Ordering::SeqCst);
                } else {
                    let now = cur_w.fetch_add(1, Ordering::SeqCst) + 1;
                    max_w.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(80));
                    let body = if first_line.starts_with("GET /f1 ") {
                        b"one"
                    } else {
                        b"two"
                    };
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(body);
                    cur_w.fetch_sub(1, Ordering::SeqCst);
                }
                let _ = stream.flush();
            });
        }
    });

    let root = std::env::temp_dir().join(format!("mioclip_js_promise_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data_root = root.join("local-data");
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let options = HashMap::new();
    let inv = test_inv("test", "test", &options);
    let script = format!(
        r#"const imgPath = mioclip.context.dataDir + "/p.png";
            const [r1, r2, dl] = await Promise.all([
                mioclip.fetch("{base_url}/f1"),
                mioclip.fetch("{base_url}/f2"),
                mioclip.download("{base_url}/img.png", imgPath, {{ overwrite: false }})
            ]);
            const raceStart = Date.now();
            const winner = await Promise.race([
                mioclip.fetch("{base_url}/slow").then(function() {{ return "slow"; }}),
                sleep(60).then(function() {{ return "timeout"; }})
            ]);
            const raceMs = Date.now() - raceStart;
            return JSON.stringify({{
                t1: r1.text(),
                t2: r2.text(),
                dlOk: dl.ok,
                dlBytes: dl.bytes,
                winner,
                raceMs
            }});"#
    );

    let outcome = crate::with_extension_scope(
        None,
        None,
        Some(data_root.clone()),
        "com.example.promise".into(),
        || run_outcome(&ScriptSource::Inline(script), None, None, &inv).unwrap(),
    );
    let v: serde_json::Value = serde_json::from_str(outcome.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["t1"], "one");
    assert_eq!(v["t2"], "two");
    assert_eq!(v["dlOk"], true);
    assert_eq!(v["dlBytes"], PNG_1X1.len() as u64);
    assert_eq!(v["winner"], "timeout");
    assert!(
        v["raceMs"].as_u64().unwrap_or(9999) < 700,
        "Promise.race should finish quickly without waiting for slow fetch, got {}ms",
        v["raceMs"]
    );
    assert!(
        max_in_flight.load(Ordering::SeqCst) >= 2,
        "expected Promise.all to execute fetch/download in parallel (max_in_flight={})",
        max_in_flight.load(Ordering::SeqCst)
    );
    let ext_dir = crate::storage::extension_data_dir(&data_root, "com.example.promise");
    assert_eq!(std::fs::read(ext_dir.join("p.png")).unwrap(), PNG_1X1);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn download_enforces_extension_data_dir_quota_and_cleans_temp_file() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let body = vec![0xABu8; 48];
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        }
    });

    let root = std::env::temp_dir().join(format!("mioclip_dl_quota_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data_root = root.join("data");
    let options = HashMap::new();
    let inv = test_inv("hi", "hi", &options);
    let script = format!(
        r#"
var dir = mioclip.context.dataDir;
var r1 = await mioclip.download("http://{addr}/1.bin", dir + "/1.bin");
var r2 = null;
try {{
    r2 = await mioclip.download("http://{addr}/2.bin", dir + "/2.bin");
}} catch (e) {{
    r2 = {{ ok: false, error: String(e && e.message ? e.message : e) }};
}}
return JSON.stringify({{ r1, r2 }});
"#
    );

    TEST_DATA_DIR_QUOTA_OVERRIDE.with(|c| c.set(Some(64)));
    let outcome = crate::with_extension_scope(
        None,
        None,
        Some(data_root.clone()),
        "com.example.quota".into(),
        || run_outcome(&ScriptSource::Inline(script), None, None, &inv).unwrap(),
    );
    TEST_DATA_DIR_QUOTA_OVERRIDE.with(|c| c.set(None));
    let _ = server.join();

    let v: serde_json::Value = serde_json::from_str(outcome.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["r1"]["ok"], true);
    assert_eq!(v["r1"]["bytes"], 48);
    assert_eq!(v["r2"]["ok"], false);
    assert!(
        v["r2"]["error"]
            .as_str()
            .unwrap_or("")
            .contains("dataDir quota exceeded"),
        "expected quota exceeded error, got {}",
        v["r2"]
    );

    let ext_dir = crate::storage::extension_data_dir(&data_root, "com.example.quota");
    let names: Vec<String> = std::fs::read_dir(&ext_dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["1.bin".to_string()]);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn javascript_secret_storage_isolated_and_encrypted_and_fs_blocked() {
    let root = std::env::temp_dir().join(format!("mioclip_js_secret_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let local_root = root.join("local");
    let storage_dir = local_root.join("storage");
    let secret_dir = local_root.join("secret_storage");
    let secrets_json = local_root.join("secrets.json");
    std::fs::create_dir_all(&local_root).unwrap();
    std::fs::write(&secrets_json, r#"{"host":{"apiKey":"host-secret"}}"#).unwrap();

    let options = HashMap::new();
    let inv = test_inv("hi", "hi", &options);
    let target_a = secret_dir
        .join("com.example.a.json")
        .to_string_lossy()
        .replace('\\', "\\\\");
    let host_secrets = secrets_json.to_string_lossy().replace('\\', "\\\\");

    let write_a = format!(
        r#"
mioclip.storage.secret.set("creds", {{ token: "tok-alpha-999" }});
const got = mioclip.storage.secret.get("creds");
const keys = mioclip.storage.secret.keys();
let errReadSecret = "", errExistsSecret = "", errWriteHost = "";
try {{ mioclip.fs.readText("{target_a}"); }} catch (e) {{ errReadSecret = String(e.message || e); }}
try {{ mioclip.fs.exists("{target_a}"); }} catch (e) {{ errExistsSecret = String(e.message || e); }}
try {{ mioclip.fs.writeText("{host_secrets}", "x"); }} catch (e) {{ errWriteHost = String(e.message || e); }}
return JSON.stringify({{ got, keys, errReadSecret, errExistsSecret, errWriteHost }});
"#
    );
    let out_a = crate::with_extension_scope_full(
        Some(storage_dir.clone()),
        None,
        Some(secret_dir.clone()),
        Some(local_root.join("data")),
        "com.example.a".into(),
        || run_outcome(&ScriptSource::Inline(write_a), None, None, &inv).unwrap(),
    );
    let va: serde_json::Value = serde_json::from_str(out_a.text.as_deref().unwrap()).unwrap();
    assert_eq!(va["got"]["token"], "tok-alpha-999");
    assert_eq!(va["keys"], serde_json::json!(["creds"]));
    assert!(
        va["errReadSecret"]
            .as_str()
            .unwrap_or("")
            .contains("protected secret storage is denied")
    );
    assert!(
        va["errExistsSecret"]
            .as_str()
            .unwrap_or("")
            .contains("protected secret storage is denied")
    );
    assert!(
        va["errWriteHost"]
            .as_str()
            .unwrap_or("")
            .contains("protected secret storage is denied")
    );

    #[cfg(target_os = "windows")]
    {
        let raw = std::fs::read_to_string(secret_dir.join("com.example.a.json")).unwrap();
        assert!(!raw.contains("tok-alpha-999"));
        assert!(raw.contains(mioclip_core::secret::DPAPI_SCOPED_PREFIX));
    }

    // Extension B cannot read Extension A's secret via API or fs.
    let read_b = format!(
        r#"
const got = mioclip.storage.secret.get("creds");
let errReadA = "";
try {{ mioclip.fs.readText("{target_a}"); }} catch (e) {{ errReadA = String(e.message || e); }}
return JSON.stringify({{ got, errReadA }});
"#
    );
    let out_b = crate::with_extension_scope_full(
        Some(storage_dir),
        None,
        Some(secret_dir.clone()),
        Some(local_root.join("data")),
        "com.example.b".into(),
        || run_outcome(&ScriptSource::Inline(read_b), None, None, &inv).unwrap(),
    );
    let vb: serde_json::Value = serde_json::from_str(out_b.text.as_deref().unwrap()).unwrap();
    assert!(vb["got"].is_null());
    assert!(
        vb["errReadA"]
            .as_str()
            .unwrap_or("")
            .contains("protected secret storage is denied")
    );

    // Worker-thread download and downloadAll MUST also reject protected secret paths.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        for _ in 0..2 {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 512];
                let _ = std::io::Read::read(&mut s, &mut buf);
                let _ = std::io::Write::write_all(
                    &mut s,
                    b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nevil",
                );
            }
        }
    });
    let secret_file_path = secret_dir.join("com.example.a.json");
    let before_bytes = std::fs::read(&secret_file_path).unwrap();
    let target_escaped = target_a.clone();
    let host_escaped = host_secrets.replace('\\', "/");
    let dl_script = format!(
        r#"
let errOne = "";
try {{ await mioclip.download("http://{addr}/x", "{target_escaped}", {{ overwrite: true }}); }} catch (e) {{ errOne = String(e.message || e); }}
const batch = mioclip.downloadAll([
  {{ url: "http://{addr}/y", path: "{target_escaped}", overwrite: true }},
  {{ url: "http://{addr}/z", path: "{host_escaped}", overwrite: true }}
]);
return JSON.stringify({{ errOne, b0: batch[0], b1: batch[1] }});
"#
    );
    let dl_out = crate::with_extension_scope_full(
        Some(local_root.join("storage")),
        None,
        Some(secret_dir.clone()),
        Some(local_root.join("data")),
        "com.example.a".into(),
        || run_outcome(&ScriptSource::Inline(dl_script), None, None, &inv).unwrap(),
    );
    drop(srv);
    let vd: serde_json::Value = serde_json::from_str(dl_out.text.as_deref().unwrap()).unwrap();
    assert!(
        vd["errOne"]
            .as_str()
            .unwrap_or("")
            .contains("protected secret storage is denied")
    );
    assert_eq!(vd["b0"]["ok"], false);
    assert!(
        vd["b0"]["error"]
            .as_str()
            .unwrap_or("")
            .contains("protected secret storage is denied")
    );
    assert_eq!(vd["b1"]["ok"], false);
    assert!(
        vd["b1"]["error"]
            .as_str()
            .unwrap_or("")
            .contains("protected secret storage is denied")
    );
    assert_eq!(std::fs::read(&secret_file_path).unwrap(), before_bytes);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn download_idle_timeout_fails_over_to_next_mirror_and_cleans_temp_file() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    struct StaticMirrorBridge(Vec<String>);
    impl crate::host_bridge::HostActionBridge for StaticMirrorBridge {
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
            self.0.clone()
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stall-body ") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\nConnection: close\r\n\r\n0123456789abcdef",
                    );
                    let _ = stream.flush();
                    std::thread::sleep(Duration::from_secs(5));
                } else {
                    let body = b"recovered-payload";
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(body);
                    let _ = stream.flush();
                }
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-idle-failover-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("out.bin");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();

    let bridge = Arc::new(StaticMirrorBridge(vec![
        format!("http://{addr}/stall-body"),
        format!("http://{addr}/good"),
    ]));
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"
const dl = await mioclip.download("https://github.com/example/repo/releases/download/v1/a.zip", {dest_js}, {{
  useMirror: true,
  threads: 1,
  idleTimeout: 250,
  timeout: 5000
}});
return JSON.stringify(dl);
"#
    ));
    let started = Instant::now();
    let out = crate::host_bridge::with_host_action_bridge(bridge, || {
        run_outcome(&script, None, None, &inv).unwrap()
    });
    let elapsed = started.elapsed();
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert!(
        elapsed < Duration::from_secs(3),
        "expected fast failover under 3s, got {elapsed:?}"
    );
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "recovered-payload");
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".mioclip-dl-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "expected no leftover temp files, got {leftovers:?}"
    );
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_trickle_slower_than_idle_timeout_still_succeeds() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n");
            let _ = stream.flush();
            for _ in 0..10 {
                let _ = stream.write_all(b"0123456789");
                let _ = stream.flush();
                std::thread::sleep(Duration::from_millis(70));
            }
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-trickle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("trickle.bin");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"
const dl = await mioclip.download("http://{addr}/trickle", {dest_js}, {{
  threads: 1,
  idleTimeout: 250,
  timeout: 5000
}});
return JSON.stringify(dl);
"#
    ));
    let out = run_outcome(&script, None, None, &inv).unwrap();
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(std::fs::read(&dest).unwrap().len(), 100);
    let _ = server.join();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_chunked_resumes_from_part_file_and_cleans_meta() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let payload: Vec<u8> = (0..65_536u32)
        .map(|i| (i.wrapping_mul(17).wrapping_add(13) % 251) as u8)
        .collect();
    let payload_srv = payload.clone();
    let fail_phase = Arc::new(AtomicBool::new(true));
    let fail_phase_srv = Arc::clone(&fail_phase);
    let chunk0_served = Arc::new(AtomicBool::new(false));
    let chunk0_served_srv = Arc::clone(&chunk0_served);
    let chunk_reqs_attempt2 = Arc::new(AtomicUsize::new(0));
    let chunk_reqs_attempt2_srv = Arc::clone(&chunk_reqs_attempt2);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let p_clone = payload_srv.clone();
            let fp = Arc::clone(&fail_phase_srv);
            let c0 = Arc::clone(&chunk0_served_srv);
            let cr2 = Arc::clone(&chunk_reqs_attempt2_srv);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stop ") {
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
                    if !fp.load(Ordering::Acquire) && !(start == 0 && end == 0) {
                        cr2.fetch_add(1, Ordering::Relaxed);
                    }
                    // On attempt 1, wait until chunk 0 is served and saved before rejecting chunk 1.
                    if fp.load(Ordering::Acquire) && start >= 32_768 {
                        let wait_start = std::time::Instant::now();
                        while !c0.load(Ordering::Acquire)
                            && wait_start.elapsed() < std::time::Duration::from_millis(500)
                        {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\ngone",
                        );
                        return;
                    }
                    let slice = &p_clone[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"m1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                    let _ = stream.flush();
                    if fp.load(Ordering::Acquire) && start == 0 && end >= 16_383 {
                        c0.store(true, Ordering::Release);
                    }
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"m1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&p_clone);
                }
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-chunk-resume-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("model.bin");
    let part = dir.join(".model.bin.mioclip.part");
    let meta = dir.join(".model.bin.mioclip.part.json");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let url = format!("http://{addr}/model.bin");
    let script1 = ScriptSource::Inline(format!(
        r#"
let err = "";
try {{
  await mioclip.download("{url}", {dest_js}, {{ threads: 2, timeout: 10000 }});
}} catch (e) {{
  err = String(e.message || e);
}}
return err;
"#
    ));
    let script2 = ScriptSource::Inline(format!(
        r#"
const events = [];
const dl = await mioclip.download("{url}", {dest_js}, {{
  threads: 2,
  timeout: 10000,
  onProgress: (p) => events.push(p)
}});
return JSON.stringify({{ dl, events }});
"#
    ));

    let _seg = crate::javascript::download::override_min_segment_bytes(16 * 1024);
    let out1 = run_outcome(&script1, None, None, &inv).unwrap();
    assert!(!out1.text.as_deref().unwrap_or("").is_empty());
    assert!(!dest.exists(), "partial download must not create dest");
    assert!(part.exists(), "partial data file should be retained");
    assert!(meta.exists(), "resume metadata file should be retained");
    let meta_json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
    assert_eq!(meta_json["state"], "downloading");
    assert!(
        !meta_json["completedChunks"].as_array().unwrap().is_empty(),
        "expected completed chunks recorded in meta: {meta_json}"
    );

    fail_phase.store(false, Ordering::Release);
    let out2 = run_outcome(&script2, None, None, &inv).unwrap();
    drop(_seg);

    let v: serde_json::Value = serde_json::from_str(out2.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["dl"]["ok"], true);
    assert_eq!(v["dl"]["resumed"], true);
    assert_eq!(v["dl"]["bytes"], payload.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert!(!part.exists(), ".part should be removed after completion");
    assert!(
        !meta.exists(),
        ".part.json should be removed after completion"
    );
    assert_eq!(
        chunk_reqs_attempt2.load(Ordering::Relaxed),
        1,
        "only the missing chunk should be fetched on resume"
    );

    let _ = std::net::TcpStream::connect(addr)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    drop(srv);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_etag_change_invalidates_stale_part_and_redownloads() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let new_body = b"fresh-v2-model-payload-0123456789abcdef".to_vec();
    let body_srv = new_body.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            if req.starts_with("GET /stop ") {
                break;
            }
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"v2\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body_srv.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(&body_srv);
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-etag-change-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("model.bin");
    let part = dir.join(".model.bin.mioclip.part");
    let meta = dir.join(".model.bin.mioclip.part.json");
    let url = format!("http://{addr}/model.bin");
    std::fs::write(&part, b"stale-v1").unwrap();
    std::fs::write(
        &meta,
        serde_json::json!({
            "version": 1,
            "state": "downloading",
            "url": url,
            "total": new_body.len(),
            "etag": "\"v1\"",
            "chunkSize": 0,
            "completedChunks": [],
            "downloadedBytes": 8,
            "updatedAtMs": 1
        })
        .to_string(),
    )
    .unwrap();

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();
    let script = ScriptSource::Inline(format!(
        r#"return JSON.stringify(await mioclip.download("{url}", {dest_js}, {{ threads: 1, timeout: 5000 }}));"#
    ));
    let out = run_outcome(&script, None, None, &inv).unwrap();
    let _ = std::net::TcpStream::connect(addr)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    let _ = srv.join();

    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["resumed"], false);
    assert_eq!(std::fs::read(&dest).unwrap(), new_body);
    assert!(!part.exists());
    assert!(!meta.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_chunk_transient_503_retries_and_succeeds() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let payload: Vec<u8> = (0..65_536u32)
        .map(|i| (i.wrapping_mul(29) % 251) as u8)
        .collect();
    let payload_srv = payload.clone();
    let injected_503 = Arc::new(AtomicBool::new(false));
    let injected_srv = Arc::clone(&injected_503);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let p_clone = payload_srv.clone();
            let inj = Arc::clone(&injected_srv);
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            if req.starts_with("GET /stop ") {
                break;
            }
            std::thread::spawn(move || {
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
                    if start >= 16_384 && !inj.swap(true, Ordering::AcqRel) {
                        let _ = stream.write_all(
                            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy",
                        );
                        return;
                    }
                    let slice = &p_clone[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"r1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"r1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&p_clone);
                }
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-chunk-retry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("retry.bin");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"return JSON.stringify(await mioclip.download("http://{addr}/retry.bin", {dest_js}, {{ threads: 4, timeout: 10000 }}));"#
    ));

    let _seg = crate::javascript::download::override_min_segment_bytes(16 * 1024);
    let out = run_outcome(&script, None, None, &inv).unwrap();
    drop(_seg);
    let _ = std::net::TcpStream::connect(addr)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    let _ = srv.join();

    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert!(injected_503.load(Ordering::Acquire));
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_single_stream_resumes_after_mid_body_truncation() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let payload: Vec<u8> = (0..4096u32)
        .map(|i| (i.wrapping_mul(11).wrapping_add(3) % 251) as u8)
        .collect();
    let payload_srv = payload.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        // Attempt 1: declare 4096 bytes, send only 1500 and close.
        if let Ok((mut s1, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = s1.read(&mut buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"s1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload_srv.len()
            );
            let _ = s1.write_all(hdr.as_bytes());
            let _ = s1.write_all(&payload_srv[..1500]);
            let _ = s1.flush();
        }
        // Attempt 2: serve Range: bytes=1500-.
        if let Ok((mut s2, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let n = s2.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req.to_ascii_lowercase().contains("range: bytes=1500-"),
                "expected Range resume header, got: {req}"
            );
            let rem = &payload_srv[1500..];
            let end = payload_srv.len() - 1;
            let hdr = format!(
                "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"s1\"\r\nContent-Range: bytes 1500-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload_srv.len(),
                rem.len()
            );
            let _ = s2.write_all(hdr.as_bytes());
            let _ = s2.write_all(rem);
            let _ = s2.flush();
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-single-resume-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("single.bin");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let url = format!("http://{addr}/single.bin");

    let script1 = ScriptSource::Inline(format!(
        r#"
let err = "";
try {{
  await mioclip.download("{url}", {dest_js}, {{ threads: 1, timeout: 5000 }});
}} catch (e) {{
  err = String(e.message || e);
}}
return err;
"#
    ));
    let out1 = run_outcome(&script1, None, None, &inv).unwrap();
    let err1 = out1.text.as_deref().unwrap_or("").to_ascii_lowercase();
    assert!(
        err1.contains("truncated") || err1.contains("peer disconnected"),
        "expected truncated/disconnect error, got: {:?}",
        out1.text
    );
    assert!(!dest.exists());

    let script2 = ScriptSource::Inline(format!(
        r#"
const events = [];
const dl = await mioclip.download("{url}", {dest_js}, {{
  threads: 1,
  timeout: 5000,
  onProgress: (p) => events.push(p)
}});
return JSON.stringify({{ dl, events }});
"#
    ));
    let out2 = run_outcome(&script2, None, None, &inv).unwrap();
    let _ = srv.join();

    let v: serde_json::Value = serde_json::from_str(out2.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["dl"]["ok"], true);
    assert_eq!(v["dl"]["resumed"], true);
    assert_eq!(v["dl"]["bytes"], payload.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    let last_ev = v["events"].as_array().unwrap().last().unwrap();
    assert_eq!(last_ev["resumed"], true);
    assert!(last_ev["speed"].is_number());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_cross_mirror_resumes_remaining_chunks() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
        .map(|i| (i.wrapping_mul(23).wrapping_add(7) % 251) as u8)
        .collect();
    let p1 = payload.clone();
    let p2 = payload.clone();
    let c0_done = Arc::new(AtomicBool::new(false));
    let c0_srv = Arc::clone(&c0_done);
    let m2_data_chunks = Arc::new(AtomicUsize::new(0));
    let m2_chunks_srv = Arc::clone(&m2_data_chunks);

    let l1 = TcpListener::bind("127.0.0.1:0").unwrap();
    let a1 = l1.local_addr().unwrap();
    let s1 = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = l1.accept() {
            let p_clone = p1.clone();
            let c0 = Arc::clone(&c0_srv);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stop ") {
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
                    if start >= 32_768 {
                        let wait_start = std::time::Instant::now();
                        while !c0.load(Ordering::Acquire)
                            && wait_start.elapsed() < std::time::Duration::from_millis(500)
                        {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\ngone",
                        );
                        return;
                    }
                    let slice = &p_clone[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"cm1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                    let _ = stream.flush();
                    c0.store(true, Ordering::Release);
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"cm1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&p_clone);
                }
            });
        }
    });

    let l2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let a2 = l2.local_addr().unwrap();
    let s2 = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = l2.accept() {
            let p_clone = p2.clone();
            let mc = Arc::clone(&m2_chunks_srv);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stop ") {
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
                    if !(start == 0 && end == 0) {
                        mc.fetch_add(1, Ordering::Relaxed);
                    }
                    let slice = &p_clone[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"cm1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                }
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-cross-mirror-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("cm.bin");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();
    let bridge = Arc::new(MirrorBridge {
        urls: vec![format!("http://{a1}/cm.bin"), format!("http://{a2}/cm.bin")],
    });
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"return JSON.stringify(await mioclip.download("http://{a2}/cm.bin", {dest_js}, {{ useMirror: true, threads: 2, timeout: 10000 }}));"#
    ));
    let out = crate::host_bridge::with_host_action_bridge(bridge, || {
        let _seg = crate::javascript::download::override_min_segment_bytes(16 * 1024);
        run_outcome(&script, None, None, &inv).unwrap()
    });
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["resumed"], true);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert_eq!(m2_data_chunks.load(Ordering::Relaxed), 1);

    let _ = std::net::TcpStream::connect(a1)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    let _ = std::net::TcpStream::connect(a2)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    drop(s1);
    drop(s2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_resume_false_discards_existing_part() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let body = b"brand-new-payload-no-resume".to_vec();
    let body_srv = body.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(
                !req.to_ascii_lowercase().contains("range:"),
                "resume:false must not send Range header, got: {req}"
            );
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"nr1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body_srv.len()
            );
            let _ = s.write_all(hdr.as_bytes());
            let _ = s.write_all(&body_srv);
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-no-resume-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("nr.bin");
    let part = dir.join(".nr.bin.mioclip.part");
    let meta = dir.join(".nr.bin.mioclip.part.json");
    let url = format!("http://{addr}/nr.bin");
    std::fs::write(&part, b"old-partial").unwrap();
    std::fs::write(
        &meta,
        serde_json::json!({
            "version": 1,
            "state": "downloading",
            "url": url,
            "total": body.len(),
            "etag": "\"nr1\"",
            "chunkSize": 0,
            "downloadedBytes": 11,
            "updatedAtMs": 1
        })
        .to_string(),
    )
    .unwrap();

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();
    let script = ScriptSource::Inline(format!(
        r#"return JSON.stringify(await mioclip.download("{url}", {dest_js}, {{ resume: false, threads: 1, timeout: 5000 }}));"#
    ));
    let out = run_outcome(&script, None, None, &inv).unwrap();
    let _ = srv.join();
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["resumed"], false);
    assert_eq!(std::fs::read(&dest).unwrap(), body);
    assert!(!part.exists() && !meta.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_redirect_reuses_direct_url_strips_cross_origin_auth_and_recovers_403() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let payload: Vec<u8> = (0..65_536u32)
        .map(|i| (i.wrapping_mul(37).wrapping_add(5) % 251) as u8)
        .collect();
    let p_cdn = payload.clone();
    let origin_hits = Arc::new(AtomicUsize::new(0));
    let origin_hits_srv = Arc::clone(&origin_hits);
    let cdn_auth_leaked = Arc::new(AtomicBool::new(false));
    let cdn_auth_srv = Arc::clone(&cdn_auth_leaked);
    let injected_403 = Arc::new(AtomicBool::new(false));
    let inj_srv = Arc::clone(&injected_403);

    let l_cdn = TcpListener::bind("127.0.0.1:0").unwrap();
    let a_cdn = l_cdn.local_addr().unwrap();
    let l_origin = TcpListener::bind("127.0.0.1:0").unwrap();
    let a_origin = l_origin.local_addr().unwrap();

    let s_origin = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = l_origin.accept() {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            if req.starts_with("GET /stop ") {
                break;
            }
            origin_hits_srv.fetch_add(1, Ordering::Relaxed);
            let hdr = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://{a_cdn}/signed/model.bin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(hdr.as_bytes());
        }
    });

    let s_cdn = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = l_cdn.accept() {
            let p_clone = p_cdn.clone();
            let auth_flag = Arc::clone(&cdn_auth_srv);
            let inj = Arc::clone(&inj_srv);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stop ") {
                    return;
                }
                if req.to_ascii_lowercase().contains("authorization:") {
                    auth_flag.store(true, Ordering::Release);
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
                    if start >= 32_768 && !inj.swap(true, Ordering::AcqRel) {
                        let _ = stream.write_all(
                            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\nConnection: close\r\n\r\nexpire",
                        );
                        return;
                    }
                    let slice = &p_clone[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"cd1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"cd1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&p_clone);
                }
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-redirect-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("redir.bin");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"return JSON.stringify(await mioclip.download("http://{a_origin}/model.bin", {dest_js}, {{ threads: 2, headers: {{ Authorization: "Bearer secret" }}, timeout: 10000 }}));"#
    ));
    let _seg = crate::javascript::download::override_min_segment_bytes(16 * 1024);
    let out = run_outcome(&script, None, None, &inv).unwrap();
    drop(_seg);

    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert!(injected_403.load(Ordering::Acquire));
    assert!(!cdn_auth_leaked.load(Ordering::Acquire));
    assert_eq!(
        origin_hits.load(Ordering::Relaxed),
        2,
        "expected initial redirect + 1 recovery redirect after 403"
    );

    let _ = std::net::TcpStream::connect(a_origin)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    let _ = std::net::TcpStream::connect(a_cdn)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    drop(s_origin);
    drop(s_cdn);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_concurrent_same_dest_rejects_second_without_corruption() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let body = b"concurrent-safe-download-body".to_vec();
    let body_srv = body.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        while let Ok((mut s, _)) = listener.accept() {
            let b = body_srv.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stop ") {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(180));
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    b.len()
                );
                let _ = s.write_all(hdr.as_bytes());
                let _ = s.write_all(&b);
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-same-dest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("same.bin");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"
const raw = await Promise.allSettled([
  mioclip.download("http://{addr}/same.bin", {dest_js}, {{ threads: 1, timeout: 5000 }}),
  mioclip.download("http://{addr}/same.bin", {dest_js}, {{ threads: 1, timeout: 5000 }})
]);
const norm = (r) => r.status === "fulfilled"
  ? {{ status: "fulfilled", value: r.value }}
  : {{ status: "rejected", reason: String((r.reason && r.reason.message) || r.reason || "") }};
return JSON.stringify({{ a: norm(raw[0]), b: norm(raw[1]) }});
"#
    ));
    let out = run_outcome(&script, None, None, &inv).unwrap();
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    let a_ok = v["a"]["status"] == "fulfilled";
    let b_ok = v["b"]["status"] == "fulfilled";
    assert!(a_ok ^ b_ok, "exactly one should win the dest lock: {v}");
    let loser = if a_ok { &v["b"] } else { &v["a"] };
    let reason = loser["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("already in progress"),
        "expected lock error, got: {loser}"
    );
    assert_eq!(std::fs::read(&dest).unwrap(), body);

    let _ = std::net::TcpStream::connect(addr)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    drop(srv);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_resume_does_not_double_count_part_against_quota() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let payload: Vec<u8> = vec![0x42u8; 65_536];
    let p_srv = payload.clone();
    let fail_phase = Arc::new(AtomicBool::new(true));
    let fp_srv = Arc::clone(&fail_phase);
    let c0_done = Arc::new(AtomicBool::new(false));
    let c0_srv = Arc::clone(&c0_done);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let p_clone = p_srv.clone();
            let fp = Arc::clone(&fp_srv);
            let c0 = Arc::clone(&c0_srv);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stop ") {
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
                    if fp.load(Ordering::Acquire) && start >= 32_768 {
                        let wait_start = std::time::Instant::now();
                        while !c0.load(Ordering::Acquire)
                            && wait_start.elapsed() < std::time::Duration::from_millis(500)
                        {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\ngone",
                        );
                        return;
                    }
                    let slice = &p_clone[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"q1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                    let _ = stream.flush();
                    if fp.load(Ordering::Acquire) && start == 0 && end >= 16_383 {
                        c0.store(true, Ordering::Release);
                    }
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"q1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&p_clone);
                }
            });
        }
    });

    let root = std::env::temp_dir().join(format!("mioclip-dl-quota-resume-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data_root = root.join("data");
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let url = format!("http://{addr}/q.bin");
    let s1 = ScriptSource::Inline(format!(
        r#"
let err = "";
try {{
  await mioclip.download("{url}", mioclip.context.dataDir + "/q.bin", {{ threads: 2, timeout: 10000 }});
}} catch (e) {{ err = String(e.message || e); }}
return err;
"#
    ));
    let s2 = ScriptSource::Inline(format!(
        r#"return JSON.stringify(await mioclip.download("{url}", mioclip.context.dataDir + "/q.bin", {{ threads: 2, timeout: 10000 }}));"#
    ));

    TEST_DATA_DIR_QUOTA_OVERRIDE.with(|c| c.set(Some(80_000)));
    let _seg = crate::javascript::download::override_min_segment_bytes(16 * 1024);
    let _ = crate::with_extension_scope(
        None,
        None,
        Some(data_root.clone()),
        "com.example.qresume".into(),
        || run_outcome(&s1, None, None, &inv).unwrap(),
    );
    fail_phase.store(false, Ordering::Release);
    let out2 = crate::with_extension_scope(
        None,
        None,
        Some(data_root.clone()),
        "com.example.qresume".into(),
        || run_outcome(&s2, None, None, &inv).unwrap(),
    );
    drop(_seg);
    TEST_DATA_DIR_QUOTA_OVERRIDE.with(|c| c.set(None));

    let v: serde_json::Value = serde_json::from_str(out2.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["resumed"], true);
    let ext_dir = crate::storage::extension_data_dir(&data_root, "com.example.qresume");
    assert_eq!(std::fs::read(ext_dir.join("q.bin")).unwrap(), payload);

    let _ = std::net::TcpStream::connect(addr)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    drop(srv);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn download_zero_byte_file_and_206_without_content_range_fallback() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let payload: Vec<u8> = vec![0x55u8; 32_768];
    let p_srv = payload.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        while let Ok((mut s, _)) = listener.accept() {
            let p_clone = p_srv.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stop ") {
                    return;
                }
                if req.starts_with("GET /empty.bin ") {
                    let _ = s.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return;
                }
                if req.to_ascii_lowercase().contains("range:") {
                    // Malformed 206 missing Content-Range must fall back to single stream.
                    let _ = s.write_all(
                        b"HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nConnection: close\r\n\r\nbad",
                    );
                    return;
                }
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    p_clone.len()
                );
                let _ = s.write_all(hdr.as_bytes());
                let _ = s.write_all(&p_clone);
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-edge-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let empty_js =
        serde_json::to_string(&dir.join("empty.bin").to_string_lossy().into_owned()).unwrap();
    let bad206_js =
        serde_json::to_string(&dir.join("bad206.bin").to_string_lossy().into_owned()).unwrap();
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"
const rEmpty = await mioclip.download("http://{addr}/empty.bin", {empty_js}, {{ timeout: 5000 }});
const rFallback = await mioclip.download("http://{addr}/bad206.bin", {bad206_js}, {{ threads: 2, timeout: 5000 }});
return JSON.stringify({{ rEmpty, rFallback }});
"#
    ));
    let _seg = crate::javascript::download::override_min_segment_bytes(16 * 1024);
    let out = run_outcome(&script, None, None, &inv).unwrap();
    drop(_seg);
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["rEmpty"]["ok"], true);
    assert_eq!(v["rEmpty"]["bytes"], 0);
    assert_eq!(std::fs::read(dir.join("empty.bin")).unwrap().len(), 0);
    assert_eq!(v["rFallback"]["ok"], true);
    assert_eq!(std::fs::read(dir.join("bad206.bin")).unwrap(), payload);

    let _ = std::net::TcpStream::connect(addr)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    drop(srv);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fs_remove_cleans_sibling_unfinished_part_files() {
    let root = std::env::temp_dir().join(format!("mioclip-fs-rm-part-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data_root = root.join("data");
    let ext_dir = crate::storage::extension_data_dir(&data_root, "com.example.rmpart");
    std::fs::create_dir_all(&ext_dir).unwrap();
    let part = ext_dir.join(".model.bin.mioclip.part");
    let meta = ext_dir.join(".model.bin.mioclip.part.json");
    std::fs::write(&part, b"half").unwrap();
    std::fs::write(&meta, b"{}").unwrap();

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(
        r#"return JSON.stringify(mioclip.fs.remove(mioclip.context.dataDir + "/model.bin"));"#
            .into(),
    );
    let out = crate::with_extension_scope(
        None,
        None,
        Some(data_root.clone()),
        "com.example.rmpart".into(),
        || run_outcome(&script, None, None, &inv).unwrap(),
    );
    assert_eq!(out.text.as_deref(), Some("true"));
    assert!(!part.exists() && !meta.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn download_large_70mib_streamed_chunked_and_verified() {
    use sha2::{Digest as _, Sha256};
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    struct RemoveDirGuard(std::path::PathBuf);
    impl Drop for RemoveDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const BLOCK_LEN: usize = 64 * 1024;
    const NUM_BLOCKS: usize = 70 * 16; // 70 MiB (73,400,320 bytes > 64 MiB)
    const TOTAL_LEN: usize = BLOCK_LEN * NUM_BLOCKS;

    let block: Vec<u8> = (0..BLOCK_LEN)
        .map(|i| ((i.wrapping_mul(31).wrapping_add(17)) & 0xff) as u8)
        .collect();
    let mut hasher = Sha256::new();
    for _ in 0..NUM_BLOCKS {
        hasher.update(&block);
    }
    let expected_sha256: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let block_arc = std::sync::Arc::new(block);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let blk = std::sync::Arc::clone(&block_arc);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stop ") {
                    return;
                }
                let range_hdr = req.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("range")
                        .then(|| v.trim().strip_prefix("bytes="))
                        .flatten()
                });
                let (status_line, start, end, is_range) = if let Some(spec) = range_hdr
                    && let Some((s_str, e_str)) = spec.split_once('-')
                    && let (Ok(s), Ok(e)) =
                        (s_str.trim().parse::<usize>(), e_str.trim().parse::<usize>())
                {
                    ("206 Partial Content", s, e.min(TOTAL_LEN - 1), true)
                } else {
                    ("200 OK", 0, TOTAL_LEN - 1, false)
                };
                let body_len = end - start + 1;
                let mut hdr = format!(
                    "HTTP/1.1 {status_line}\r\nAccept-Ranges: bytes\r\nETag: \"70m\"\r\nContent-Length: {body_len}\r\nConnection: close\r\n"
                );
                if is_range {
                    hdr.push_str(&format!(
                        "Content-Range: bytes {start}-{end}/{TOTAL_LEN}\r\n"
                    ));
                }
                hdr.push_str("\r\n");
                if stream.write_all(hdr.as_bytes()).is_err() {
                    return;
                }
                let mut pos = start;
                while pos <= end {
                    let off = pos % BLOCK_LEN;
                    let take = (BLOCK_LEN - off).min(end - pos + 1);
                    if stream.write_all(&blk[off..off + take]).is_err() {
                        break;
                    }
                    pos += take;
                }
                let _ = stream.flush();
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-70mib-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = RemoveDirGuard(dir.clone());
    let dest = dir.join("model-70mib.bin");
    let part = dir.join(".model-70mib.bin.mioclip.part");
    let meta = dir.join(".model-70mib.bin.mioclip.part.json");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"
const dl = await mioclip.download("http://{addr}/model-70mib.bin", {dest_js}, {{ threads: 4, timeout: 60000 }});
const hash = mioclip.crypto.hashFile("sha256", {dest_js});
return JSON.stringify({{ dl, hash }});
"#
    ));
    let out = run_outcome(&script, None, None, &inv).unwrap();
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["dl"]["ok"], true);
    assert_eq!(v["dl"]["bytes"], TOTAL_LEN as u64);
    assert_eq!(v["hash"], expected_sha256);
    assert!(!part.exists() && !meta.exists());

    let _ = std::net::TcpStream::connect(addr)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    drop(srv);
}

#[test]
fn download_cancel_mid_flight_preserves_part_and_resumes_cleanly() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let payload: Vec<u8> = (0..65_536u32)
        .map(|i| (i.wrapping_mul(41).wrapping_add(9) % 251) as u8)
        .collect();
    let p_srv = payload.clone();
    let cancel_phase = Arc::new(AtomicBool::new(true));
    let cp_srv = Arc::clone(&cancel_phase);
    let c0_done = Arc::new(AtomicBool::new(false));
    let c0_srv = Arc::clone(&c0_done);
    let stop_stall = Arc::new(AtomicBool::new(false));
    let ss_srv = Arc::clone(&stop_stall);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let p_clone = p_srv.clone();
            let cp = Arc::clone(&cp_srv);
            let c0 = Arc::clone(&c0_srv);
            let ss = Arc::clone(&ss_srv);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stop ") {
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
                    if cp.load(Ordering::Acquire) && start >= 32_768 {
                        let t0 = std::time::Instant::now();
                        while !ss.load(Ordering::Acquire)
                            && t0.elapsed() < std::time::Duration::from_secs(3)
                        {
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                        return;
                    }
                    let slice = &p_clone[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"cx1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                    let _ = stream.flush();
                    if cp.load(Ordering::Acquire) && start == 0 && end >= 16_383 {
                        c0.store(true, Ordering::Release);
                    }
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"cx1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&p_clone);
                }
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-cancel-resume-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("cancel.bin");
    let part = dir.join(".cancel.bin.mioclip.part");
    let meta = dir.join(".cancel.bin.mioclip.part.json");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let url = format!("http://{addr}/cancel.bin");
    let script = ScriptSource::Inline(format!(
        r#"return JSON.stringify(await mioclip.download("{url}", {dest_js}, {{ threads: 2, timeout: 10000 }}));"#
    ));

    let _seg = crate::javascript::download::override_min_segment_bytes(16 * 1024);
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cf_watcher = Arc::clone(&cancel_flag);
    let c0_watcher = Arc::clone(&c0_done);
    let ss_watcher = Arc::clone(&stop_stall);
    let watcher = std::thread::spawn(move || {
        let t0 = std::time::Instant::now();
        while !c0_watcher.load(Ordering::Acquire)
            && t0.elapsed() < std::time::Duration::from_secs(2)
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
        cf_watcher.store(true, Ordering::Release);
        ss_watcher.store(true, Ordering::Release);
    });
    let res1 = crate::with_cancel(Arc::clone(&cancel_flag), || {
        run_outcome(&script, None, None, &inv)
    });
    let _ = watcher.join();
    assert!(
        matches!(res1, Err(crate::ExecError::Cancelled)),
        "expected Cancelled, got: {:?}",
        res1.as_ref().err()
    );
    assert!(!dest.exists());
    assert!(part.exists() && meta.exists());
    let meta_json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
    assert_eq!(meta_json["state"], "downloading");
    assert!(
        meta_json["completedChunks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_u64() == Some(0)),
        "expected chunk 0 saved before cancel: {meta_json}"
    );

    // Wait briefly for cancelled worker thread to release ActiveDownloadGuard.
    std::thread::sleep(std::time::Duration::from_millis(150));
    cancel_phase.store(false, Ordering::Release);
    let out2 = run_outcome(&script, None, None, &inv).unwrap();
    drop(_seg);
    let v: serde_json::Value = serde_json::from_str(out2.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["resumed"], true);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert!(!part.exists() && !meta.exists());

    let _ = std::net::TcpStream::connect(addr)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    drop(srv);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_overwrite_true_replaces_existing_and_preserves_on_failure() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        while let Ok((mut s, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            if req.starts_with("GET /stop ") {
                break;
            }
            if req.starts_with("GET /fail-500 ") {
                let _ = s.write_all(
                    b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 3\r\nConnection: close\r\n\r\nerr",
                );
            } else {
                let body = b"updated-v2-content";
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(hdr.as_bytes());
                let _ = s.write_all(body);
            }
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-overwrite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("cfg.bin");
    let part = dir.join(".cfg.bin.mioclip.part");
    std::fs::write(&dest, b"original-v1-content").unwrap();
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"
const r1 = await mioclip.download("http://{addr}/fail-500", {dest_js}, {{ overwrite: true, timeout: 5000 }});
const afterFail = mioclip.fs.readText({dest_js});
const r2 = await mioclip.download("http://{addr}/ok-v2", {dest_js}, {{ overwrite: true, timeout: 5000 }});
const afterOk = mioclip.fs.readText({dest_js});
return JSON.stringify({{ r1, afterFail, r2, afterOk }});
"#
    ));
    let out = run_outcome(&script, None, None, &inv).unwrap();
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["r1"]["ok"], false);
    assert_eq!(v["afterFail"], "original-v1-content");
    assert_eq!(v["r2"]["ok"], true);
    assert_eq!(v["afterOk"], "updated-v2-content");
    assert!(!part.exists());

    let _ = std::net::TcpStream::connect(addr)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    drop(srv);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_cdn_short_range_206_continues_without_burning_retries() {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    let payload: Vec<u8> = (0..65_536u32)
        .map(|i| (i.wrapping_mul(13).wrapping_add(19) % 251) as u8)
        .collect();
    let p_srv = payload.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let srv = std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let p_clone = p_srv.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /stop ") {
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
                    // Cap every 206 response to 4096 bytes -> 8 valid short responses per 32 KiB chunk.
                    let actual_end = end.min(start + 4095).min(p_clone.len() - 1);
                    let slice = &p_clone[start..=actual_end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"short1\"\r\nContent-Range: bytes {start}-{actual_end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len(),
                        slice.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(slice);
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"short1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        p_clone.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    let _ = stream.write_all(&p_clone);
                }
            });
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-short-range-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("short.bin");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"return JSON.stringify(await mioclip.download("http://{addr}/short.bin", {dest_js}, {{ threads: 2, timeout: 10000 }}));"#
    ));
    let _seg = crate::javascript::download::override_min_segment_bytes(16 * 1024);
    let out = run_outcome(&script, None, None, &inv).unwrap();
    drop(_seg);
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["bytes"], payload.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);

    let _ = std::net::TcpStream::connect(addr)
        .and_then(|mut s| s.write_all(b"GET /stop HTTP/1.1\r\n\r\n"));
    drop(srv);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "requires live network access to modelscope.cn"]
fn live_modelscope_73mib_interrupt_resume_and_sha256() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    struct RemoveDirGuard(std::path::PathBuf);
    impl Drop for RemoveDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const URL: &str = "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.1/onnx/PP-OCRv6/rec/PP-OCRv6_rec_medium.onnx";
    const EXPECTED_BYTES: u64 = 76_629_984;
    const EXPECTED_SHA256: &str =
        "eef444829dbbe18d7fea59a3f6eb75647518d2b3a9568d27c92e42940204894b";

    let dir = std::env::temp_dir().join(format!("mioclip-live-ms-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = RemoveDirGuard(dir.clone());
    let dest = dir.join("PP-OCRv6_rec_medium.onnx");
    let part = dir.join(".PP-OCRv6_rec_medium.onnx.mioclip.part");
    let meta = dir.join(".PP-OCRv6_rec_medium.onnx.mioclip.part.json");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cf_w = Arc::clone(&cancel_flag);
    let meta_w = meta.clone();
    let watcher = std::thread::spawn(move || {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(120) {
            if let Ok(raw) = std::fs::read(&meta_w)
                && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&raw)
                && v["completedChunks"]
                    .as_array()
                    .is_some_and(|arr| arr.len() >= 2)
            {
                cf_w.store(true, Ordering::Release);
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });

    let script1 = ScriptSource::Inline(format!(
        r#"return JSON.stringify(await mioclip.download("{URL}", {dest_js}, {{ threads: 4, timeout: 300000, idleTimeout: 15000 }}));"#
    ));
    let t1 = Instant::now();
    let res1 = crate::with_cancel(Arc::clone(&cancel_flag), || {
        run_outcome(&script1, None, None, &inv)
    });
    let phase1_ms = t1.elapsed().as_millis();
    let _ = watcher.join();
    assert!(
        matches!(res1, Err(crate::ExecError::Cancelled)),
        "phase 1 expected Cancelled, got: {:?}",
        res1.as_ref().err()
    );
    assert!(!dest.exists(), "phase 1 must not leave final dest");
    assert!(
        part.exists() && meta.exists(),
        "phase 1 must persist .part + .part.json"
    );
    let meta_json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
    let saved_chunks = meta_json["completedChunks"].as_array().unwrap().len();
    let saved_bytes = meta_json["downloadedBytes"].as_u64().unwrap_or(0);
    println!(
        "[live-ms] phase1 cancelled in {phase1_ms}ms: saved_chunks={saved_chunks}, saved_bytes={saved_bytes}"
    );
    assert!(saved_chunks >= 2);

    std::thread::sleep(Duration::from_millis(250));
    let script2 = ScriptSource::Inline(format!(
        r#"
let maxSpeed = 0;
let sawResumed = false;
const dl = await mioclip.download("{URL}", {dest_js}, {{
  threads: 4,
  timeout: 300000,
  idleTimeout: 15000,
  onProgress: (p) => {{
    if (p && p.speed > maxSpeed) maxSpeed = p.speed;
    if (p && p.resumed) sawResumed = true;
  }}
}});
const sha256 = mioclip.crypto.hashFile("sha256", {dest_js});
return JSON.stringify({{ dl, maxSpeed, sawResumed, sha256 }});
"#
    ));
    let t2 = Instant::now();
    let out2 = run_outcome(&script2, None, None, &inv).unwrap();
    let phase2_ms = t2.elapsed().as_millis();
    let v: serde_json::Value = serde_json::from_str(out2.text.as_deref().unwrap()).unwrap();
    let max_speed_mb = v["maxSpeed"].as_f64().unwrap_or(0.0) / (1024.0 * 1024.0);
    let rem_bytes = EXPECTED_BYTES.saturating_sub(saved_bytes) as f64;
    let avg_mb = (rem_bytes / (1024.0 * 1024.0)) / (phase2_ms.max(1) as f64 / 1000.0);
    println!(
        "[live-ms] phase2 resumed in {phase2_ms}ms: avg={avg_mb:.2} MiB/s, peak={max_speed_mb:.2} MiB/s, resumed={}, sha256={}",
        v["dl"]["resumed"], v["sha256"]
    );
    assert_eq!(v["dl"]["ok"], true);
    assert_eq!(v["dl"]["resumed"], true);
    assert_eq!(v["sawResumed"], true);
    assert_eq!(v["dl"]["bytes"], EXPECTED_BYTES);
    assert_eq!(v["sha256"], EXPECTED_SHA256);
    assert!(!part.exists() && !meta.exists());
}

#[cfg(windows)]
#[test]
fn js_taskkill_and_unzip_replaces_running_cli_exe() {
    use std::io::Write as _;
    use std::process::{Child, Command, Stdio};

    struct ChildGuard(Option<Child>);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    let root = std::env::temp_dir().join(format!("mioclip-js-taskkill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let exe_name = "mioclip-test-daemon-lock.exe";
    let exe_path = bin_dir.join(exe_name);
    let cmd_src = std::env::var_os("COMSPEC")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows\System32\cmd.exe"));
    std::fs::copy(&cmd_src, &exe_path).unwrap();

    let zip_path = root.join("update.zip");
    {
        let f = std::fs::File::create(&zip_path).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        zw.start_file(exe_name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"updated-cli-binary-v2").unwrap();
        zw.finish().unwrap();
    }

    let child = Command::new(&exe_path)
        .args(["/C", "ping", "-n", "15", "127.0.0.1"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut guard = ChildGuard(Some(child));
    std::thread::sleep(std::time::Duration::from_millis(120));
    assert!(guard.0.as_mut().unwrap().try_wait().unwrap().is_none());

    let zip_js = serde_json::to_string(&zip_path.to_string_lossy().into_owned()).unwrap();
    let bin_js = serde_json::to_string(&bin_dir.to_string_lossy().into_owned()).unwrap();
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"
const killRes = mioclip.run("taskkill", ["/F", "/IM", "{exe_name}"], {{ hideWindow: true, timeout: 3000 }});
mioclip.sleep(150);
const unzipRes = mioclip.archive.unzip({zip_js}, {bin_js}, {{ overwrite: true }});
return JSON.stringify({{ killRes, unzipRes }});
"#
    ));
    let out = run_outcome(&script, None, None, &inv).unwrap();
    let v: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(v["killRes"]["code"], 0, "expected taskkill exit 0: {v}");
    let status = guard.0.as_mut().unwrap().wait().unwrap();
    assert!(!status.success() || status.code() == Some(1));
    guard.0 = None;
    assert_eq!(std::fs::read(&exe_path).unwrap(), b"updated-cli-binary-v2");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn download_content_length_fail_fast_respects_max_bytes_over_64mib() {
    use std::io::Write as _;
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 2048];
            let _ = std::io::Read::read(&mut stream, &mut buf);
            let hdr = "HTTP/1.1 200 OK\r\nContent-Length: 209715200\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.flush();
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-cl-failfast-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("model.onnx");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"
let err = "";
try {{
  await mioclip.download("http://{addr}/large.onnx", {dest_js}, {{
    threads: 1,
    maxBytes: 150 * 1024 * 1024,
    timeout: 5000
  }});
}} catch (e) {{
  err = String(e.message || e);
}}
return err;
"#
    ));
    let out = run_outcome(&script, None, None, &inv).unwrap();
    let _ = server.join();
    let err = out.text.as_deref().unwrap_or("");
    let expected_limit = (150u64 * 1024 * 1024).to_string();
    assert!(
        err.contains(&expected_limit),
        "expected fail-fast error mentioning 150 MiB ({expected_limit}), got: {err}"
    );
    assert!(
        !dest.exists(),
        "destination file should not be created on Content-Length rejection"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn download_header_stall_times_out_at_idle_timeout() {
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let _server = std::thread::spawn(move || {
        if let Ok((_stream, _)) = listener.accept() {
            std::thread::sleep(Duration::from_secs(5));
        }
    });

    let dir = std::env::temp_dir().join(format!("mioclip-dl-hdr-stall-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("stall.bin");
    let dest_js = serde_json::to_string(&dest.to_string_lossy().into_owned()).unwrap();

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let script = ScriptSource::Inline(format!(
        r#"
let err = "";
try {{
  await mioclip.download("http://{addr}/stall-headers", {dest_js}, {{
    threads: 1,
    idleTimeout: 250,
    timeout: 5000
  }});
}} catch (e) {{
  err = String(e.message || e);
}}
return err;
"#
    ));
    let started = Instant::now();
    let out = run_outcome(&script, None, None, &inv).unwrap();
    let elapsed = started.elapsed();
    let err = out.text.as_deref().unwrap_or("");
    assert!(!err.is_empty(), "expected timeout error");
    assert!(
        elapsed < Duration::from_millis(2500),
        "expected header stall timeout under 2.5s, got {elapsed:?} (err={err})"
    );
    assert!(
        err.to_ascii_lowercase().contains("timeout"),
        "expected timeout message, got: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ui_menu_helper_emits_valid_card_menu_json() {
    let opts = HashMap::new();
    let inv = test_inv("hi", "hi", &opts);
    let code = ScriptSource::Inline(
            r#"
const m1 = mioclip.ui.menu([
  { id: "a", label: "复制", copy: "hi" },
  { divider: true },
  { id: "b", label: "上拉", action: "do_b" }
], { id: "more", placement: "top" });
const m2 = mioclip.ui.menu({ id: "more2", label: "更多", items: [{ id: "c", label: "项", action: "do_c" }] });
return JSON.stringify({ blocks: [m1, m2] });
"#
            .to_owned(),
        );
    let out = run_outcome(&code, None, None, &inv).unwrap();
    let doc = crate::ui::parse_ui_doc_json(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(doc.blocks.len(), 2);
    assert!(matches!(doc.blocks[0], crate::ui::UiNode::Menu { .. }));
    assert!(matches!(doc.blocks[1], crate::ui::UiNode::Menu { .. }));
}

#[test]
fn async_pending_task_cap_rejects_excess_without_spawning() {
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let code = ScriptSource::Inline(
            r#"
const tasks = [];
for (let i = 0; i < 70; i++) {
  tasks.push(sleep(30));
}
const settled = await Promise.allSettled(tasks);
const fulfilled = settled.filter(r => r.status === "fulfilled").length;
const rejected = settled.filter(r => r.status === "rejected");
const sampleError = rejected.length > 0 ? String(rejected[0].reason.message || rejected[0].reason) : "";
return JSON.stringify({ fulfilled, rejectedCount: rejected.length, sampleError });
"#
            .to_owned(),
        );
    let out = run_outcome(&code, None, None, &inv).unwrap();
    let val: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(val["fulfilled"], 64);
    assert_eq!(val["rejectedCount"], 6);
    assert!(
        val["sampleError"]
            .as_str()
            .unwrap_or("")
            .contains("Too many pending async tasks (limit: 64)")
    );
}

#[test]
fn dialog_open_file_single_multiple_and_cancel() {
    use crate::dialog::{FileDialogKind, FileDialogResponse, with_file_dialog_handler};
    use std::sync::{Arc, Mutex};

    let calls = Arc::new(Mutex::new(Vec::<(FileDialogKind, bool)>::new()));
    let calls_c = Arc::clone(&calls);
    let handler = Arc::new(
        move |req: crate::dialog::FileDialogRequest, done: crate::dialog::FileDialogDone| {
            calls_c.lock().unwrap().push((req.kind, req.multiple));
            let resp = match req.title.as_deref() {
                Some("single") => FileDialogResponse::ok(vec!["/a/one.txt".into()]),
                Some("multi") => FileDialogResponse::ok(vec!["/a/1.png".into(), "/a/2.png".into()]),
                _ => FileDialogResponse::ok(Vec::new()),
            };
            done(resp);
        },
    );

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let code = ScriptSource::Inline(
        r#"
const single = await mioclip.dialog.openFile({ title: "single", filters: ["txt"] });
const multi = await popclip.dialog.openFile({ title: "multi", multiple: true, filters: [{ name: "Images", extensions: ["png"] }] });
const cancelled = await mioclip.dialog.openFile({ title: "cancel" });
return JSON.stringify({ single, multi, cancelled });
"#
        .to_owned(),
    );

    let out = with_file_dialog_handler(handler, || run_outcome(&code, None, None, &inv)).unwrap();
    let val: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(val["single"], "/a/one.txt");
    assert_eq!(val["multi"], serde_json::json!(["/a/1.png", "/a/2.png"]));
    assert!(val["cancelled"].is_null());
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            (FileDialogKind::OpenFile, false),
            (FileDialogKind::OpenFile, true),
            (FileDialogKind::OpenFile, false),
        ]
    );
}

#[test]
fn dialog_open_folder_and_save_file_pass_sanitized_options() {
    use crate::dialog::{FileDialogKind, FileDialogResponse, with_file_dialog_handler};
    use std::sync::{Arc, Mutex};

    let seen = Arc::new(Mutex::new(Vec::<crate::dialog::FileDialogRequest>::new()));
    let seen_c = Arc::clone(&seen);
    let handler = Arc::new(
        move |req: crate::dialog::FileDialogRequest, done: crate::dialog::FileDialogDone| {
            let out = match req.kind {
                FileDialogKind::OpenFolder => "/work/notes".to_owned(),
                FileDialogKind::SaveFile => "/work/notes/export.md".to_owned(),
                FileDialogKind::OpenFile => "/unused".to_owned(),
            };
            seen_c.lock().unwrap().push(req);
            done(FileDialogResponse::ok(vec![out]));
        },
    );

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let tmp = std::env::temp_dir().to_string_lossy().into_owned();
    let code = ScriptSource::Inline(format!(
        r#"
const dir = await mioclip.dialog.openFolder({{ title: "Select Dir", defaultPath: {}, filters: ["png"] }});
const save = await mioclip.dialog.saveFile({{ title: "Export", defaultName: "a/b\\export.md", filters: [{{ name: "MD", extensions: [".MD", "bad!"] }}] }});
return JSON.stringify({{ dir, save }});
"#,
        serde_json::to_string(&tmp).unwrap()
    ));

    let out = with_file_dialog_handler(handler, || run_outcome(&code, None, None, &inv)).unwrap();
    let val: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(val["dir"], "/work/notes");
    assert_eq!(val["save"], "/work/notes/export.md");

    let reqs = seen.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].kind, FileDialogKind::OpenFolder);
    assert!(reqs[0].directory.is_some());
    assert!(reqs[0].filters.is_empty());
    assert_eq!(reqs[1].kind, FileDialogKind::SaveFile);
    assert_eq!(reqs[1].file_name.as_deref(), Some("abexport.md"));
    assert_eq!(reqs[1].filters[0].extensions, vec!["md"]);
}

#[test]
fn dialog_single_flight_rejects_parallel_and_recovers() {
    use crate::dialog::{FileDialogResponse, with_file_dialog_handler};
    use std::sync::Arc;

    let handler = Arc::new(
        |_req: crate::dialog::FileDialogRequest, done: crate::dialog::FileDialogDone| {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(80));
                done(FileDialogResponse::ok(vec!["/ok.txt".into()]));
            });
        },
    );

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let code = ScriptSource::Inline(
        r#"
const [a, b] = await Promise.allSettled([
  mioclip.dialog.openFile({ title: "first" }),
  mioclip.dialog.openFile({ title: "second" }),
]);
const after = await mioclip.dialog.openFile({ title: "after" });
return JSON.stringify({
  aStatus: a.status,
  aVal: a.status === "fulfilled" ? a.value : null,
  bStatus: b.status,
  bErr: b.status === "rejected" ? String(b.reason && b.reason.message || b.reason) : "",
  after,
});
"#
        .to_owned(),
    );

    let out = with_file_dialog_handler(handler, || run_outcome(&code, None, None, &inv)).unwrap();
    let val: serde_json::Value = serde_json::from_str(out.text.as_deref().unwrap()).unwrap();
    assert_eq!(val["aStatus"], "fulfilled");
    assert_eq!(val["aVal"], "/ok.txt");
    assert_eq!(val["bStatus"], "rejected");
    assert!(val["bErr"].as_str().unwrap_or("").contains("already open"));
    assert_eq!(val["after"], "/ok.txt");
}

#[test]
fn dialog_wait_honors_cancel_and_does_not_leak_lock() {
    use crate::dialog::{FileDialogDone, FileDialogResponse, with_file_dialog_handler};
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };

    let held: Arc<Mutex<Option<FileDialogDone>>> = Arc::new(Mutex::new(None));
    let held_c = Arc::clone(&held);
    let handler = Arc::new(
        move |_req: crate::dialog::FileDialogRequest, done: FileDialogDone| {
            *held_c.lock().unwrap() = Some(done);
        },
    );

    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_t = Arc::clone(&cancel);
    let canceler = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(80));
        cancel_t.store(true, Ordering::Release);
    });

    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let code = ScriptSource::Inline(
        r#"return await mioclip.dialog.openFile({ title: "wait" });"#.to_owned(),
    );
    let res = with_file_dialog_handler(handler.clone(), || {
        let first = crate::with_cancel(cancel, || run_outcome(&code, None, None, &inv));
        assert!(matches!(first, Err(crate::ExecError::Cancelled)));

        // Drop the stale callback; subsequent call must succeed immediately.
        drop(held.lock().unwrap().take());

        let ok_handler = Arc::new(
            |_req: crate::dialog::FileDialogRequest, done: FileDialogDone| {
                done(FileDialogResponse::ok(vec!["/recovered.txt".into()]));
            },
        );
        with_file_dialog_handler(ok_handler, || run_outcome(&code, None, None, &inv))
    })
    .unwrap();
    canceler.join().unwrap();
    assert_eq!(res.text.as_deref(), Some("/recovered.txt"));
}

#[test]
fn dialog_unavailable_without_handler_rejects_cleanly() {
    let opts = HashMap::new();
    let inv = test_inv("", "", &opts);
    let code = ScriptSource::Inline(
        r#"
try {
  await mioclip.dialog.openFile({});
  return "unexpected";
} catch (e) {
  return String(e && e.message || e);
}
"#
        .to_owned(),
    );
    let out = run_outcome(&code, None, None, &inv).unwrap();
    assert!(
        out.text
            .as_deref()
            .is_some_and(|m| m.contains("unavailable"))
    );
}

#[test]
fn show_diff_emits_initial_replace_and_streams_patches() {
    let opts = HashMap::new();
    let inv = test_inv("old text", "old text", &opts);
    let script = r#"
mioclip.showDiff("old text", "new", { mode: "split", title: "Rewrite" });
mioclip.showDiff("old text", "new text!", { mode: "split", title: "Rewrite" });
return "ok";
"#;
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_cb = std::sync::Arc::clone(&seen);
    let live = crate::with_live_ui(
        std::sync::Arc::new(move |u, _ign| seen_cb.lock().unwrap().push(u)),
        || run_outcome(&ScriptSource::Inline(script.into()), None, None, &inv).unwrap(),
    );
    assert!(live.show_ui.is_none());
    let evs = seen.lock().unwrap();
    assert_eq!(evs.len(), 2, "expected Replace + atomic Patch batch");
    match &evs[0] {
        crate::ui::UiUpdate::Replace { doc } => {
            assert_eq!(doc.title.as_deref(), Some("Rewrite"));
            assert_eq!(doc.width, Some(680.0));
            match &doc.blocks[0] {
                crate::ui::UiNode::Diff {
                    original,
                    modified,
                    mode,
                    ..
                } => {
                    assert_eq!(original, "old text");
                    assert_eq!(modified, "new");
                    assert_eq!(mode.as_deref(), Some("split"));
                }
                other => panic!("expected UiNode::Diff, got {other:?}"),
            }
        }
        other => panic!("expected Replace, got {other:?}"),
    }
    assert!(matches!(evs[1], crate::ui::UiUpdate::Batch { .. }));
}

#[test]
fn show_diff_omits_mode_when_unspecified() {
    let opts = HashMap::new();
    let inv = test_inv("old text", "old text", &opts);
    let script = r#"
mioclip.showDiff("old text", "new text", { title: "Rewrite" });
return "ok";
"#;
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_cb = std::sync::Arc::clone(&seen);
    let live = crate::with_live_ui(
        std::sync::Arc::new(move |u, _ign| seen_cb.lock().unwrap().push(u)),
        || run_outcome(&ScriptSource::Inline(script.into()), None, None, &inv).unwrap(),
    );
    assert!(live.show_ui.is_none());
    let evs = seen.lock().unwrap();
    assert_eq!(evs.len(), 1, "expected initial Replace");
    match &evs[0] {
        crate::ui::UiUpdate::Replace { doc } => {
            assert_eq!(doc.width, Some(560.0));
            match &doc.blocks[0] {
                crate::ui::UiNode::Diff {
                    original,
                    modified,
                    mode,
                    ..
                } => {
                    assert_eq!(original, "old text");
                    assert_eq!(modified, "new text");
                    assert_eq!(mode.as_deref(), None);
                }
                other => panic!("expected UiNode::Diff, got {other:?}"),
            }
        }
        other => panic!("expected Replace, got {other:?}"),
    }
}
