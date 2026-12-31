//! Live desktop `AppBackend` implementation wired to `MODEL` and host hooks.

#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

use super::*;

#[allow(dead_code)]
pub(super) fn macos_choose_file_script(filters: &str) -> String {
    let exts: Vec<String> = parse_filter_extensions(filters)
        .into_iter()
        .filter(|e| !e.eq_ignore_ascii_case("exe"))
        .filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .collect();
    if exts.len() == 1 && exts[0] == "app" {
        return r#"POSIX path of (choose file of type {"com.apple.application-bundle"} default location (POSIX file "/Applications"))"#.to_owned();
    }
    if exts.is_empty() {
        return "POSIX path of (choose file)".to_owned();
    }
    let list = exts
        .into_iter()
        .map(|e| format!("\"{e}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!("POSIX path of (choose file of type {{{list}}})")
}

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
pub(crate) fn parse_filter_extensions(filters: &str) -> Vec<String> {
    let raw: Vec<String> = serde_json::from_str::<Vec<String>>(filters)
        .unwrap_or_else(|_| filters.split(',').map(str::to_owned).collect());
    raw.into_iter()
        .map(|s| {
            s.trim()
                .trim_matches(|c| matches!(c, '"' | '\'' | '[' | ']'))
                .trim_start_matches("*.")
                .trim_start_matches('.')
                .to_ascii_lowercase()
        })
        .filter(|s| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
        .collect()
}

/// Live Windows desktop backend connected to `MODEL` and Win32 hooks.
#[derive(Debug, Default, Clone, Copy)]
pub struct LiveBackend;

impl AppBackend for LiveBackend {
    fn snapshot(&self) -> AppSnapshot {
        ensure_host_bridge_and_events();
        MODEL.lock().unwrap().snapshot()
    }

    fn change(&self, key: &str, value: &str, enabled: bool) -> String {
        MODEL
            .lock()
            .unwrap()
            .change(key, value, enabled)
            .err()
            .unwrap_or_default()
    }

    fn trigger(&self) -> bool {
        let mut m = MODEL.lock().unwrap();
        if !m.started {
            if capture::spawn(m.shared.clone(), deliver).is_err() {
                return false;
            }
            m.started = true;
        }
        tracing::debug!("hotkey capture requested");
        m.shared.request_hotkey_capture();
        true
    }

    fn trigger_tools_bar(&self) -> bool {
        dispatch_tools_bar_trigger(mioclip_core::manifest::ToolsBarTriggerSource::Hotkey, true)
    }

    fn trigger_clipboard_bar(&self) -> bool {
        let Some(raw_text) = mioclip_core::read_clipboard_text() else {
            return false;
        };
        if raw_text.trim().is_empty() {
            return false;
        }
        let html = mioclip_core::read_clipboard_html();
        let point = win::cursor_pos();
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        let actual_fg = win::foreground_window();
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        let actual_fg: Option<win::NativeWindow> = None;
        let (target_hwnd, process) = {
            let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
            if !m.started && capture::spawn(m.shared.clone(), deliver).is_ok() {
                m.started = true;
            }
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            #[allow(clippy::unnecessary_cast)]
            let hwnd = actual_fg.map_or(m.last_source, |h| h.0 as isize);
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            let hwnd = m.last_source;
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            let proc_name = actual_fg
                .filter(|&h| !win::is_current_process_window(h))
                .and_then(win::process_name)
                .unwrap_or_default();
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            let proc_name = String::new();
            (hwnd, proc_name)
        };
        let sel = mioclip_core::Selection {
            text: raw_text,
            html,
            deferred: false,
            method: mioclip_core::CaptureMethod::Clipboard,
            pos_level: mioclip_core::PosLevel::MouseSingle,
            mouse_start: point,
            mouse_end: point,
            process,
            hwnd: target_hwnd,
            trigger_kind: Some(mioclip_core::TriggerKind::Drag),
            is_editable: false,
            from_clipboard_fallback: true,
            ..Default::default()
        };
        tracing::debug!(
            hwnd = target_hwnd,
            chars = sel.text.chars().count(),
            "clipboard bar hotkey triggered"
        );
        deliver(mioclip_runtime::capture::Message::Show(Box::new(sel), true));
        true
    }

    fn poll(&self) -> String {
        let mut m = MODEL.lock().unwrap();
        let mut bar_alive = !m.buttons.is_empty();
        if m.source != 0 {
            #[cfg(target_os = "macos")]
            let fg = win::foreground_window_no_pump();
            #[cfg(not(target_os = "macos"))]
            let fg = win::foreground_window();
            #[cfg(target_os = "linux")]
            let fg_changed = fg
                .is_some_and(|w| w != win::to_hwnd(m.source) && !win::is_current_process_window(w));
            #[cfg(not(target_os = "linux"))]
            let fg_changed = fg != Some(win::to_hwnd(m.source));
            if fg_changed {
                tracing::debug!(
                    source = m.source,
                    fg = ?fg,
                    "poll dismissing bar: foreground window changed"
                );
                m.dismiss();
                bar_alive = false;
            }
        }
        if bar_alive && m.shared.bar_hwnd.load(Ordering::Acquire) == 0 {
            #[cfg(windows)]
            // SAFETY: only register our own non-activating tool window.
            unsafe {
                if let Ok(hwnd) = FindWindowW(None, windows::core::w!("MioClip Actions")) {
                    let mut pid = 0;
                    GetWindowThreadProcessId(hwnd, Some(&mut pid));
                    if pid == std::process::id() {
                        m.shared.set_bar_hwnd(hwnd.0 as isize);
                    }
                }
            }
        }
        m.take_next_event()
    }

    fn dismiss(&self) {
        MODEL.lock().unwrap().dismiss();
    }

    fn dismiss_overlay_card(&self) -> bool {
        MODEL.lock().unwrap().dismiss_overlay_card()
    }

    fn dismiss_bar_keep_stream(&self, bubble_id: u64) {
        MODEL.lock().unwrap().dismiss_bar_keep_stream(bubble_id);
    }

    fn cancel_ui_stream(&self, bubble_id: u64) {
        MODEL
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel_ui_stream(bubble_id);
    }

    fn cancel_running(&self) {
        let mut m = MODEL.lock().unwrap();
        if let Some(flag) = m.active_cancel.take() {
            flag.store(true, Ordering::Release);
        }
        m.dismiss();
    }

    fn cursor_pos_dip(&self) -> Option<(f32, f32)> {
        #[cfg(windows)]
        {
            let pt = win::cursor_pos();
            if let Some((x, y)) =
                screens::ScreenLayout::current_cached().phys_point_to_logical((pt.x, pt.y))
            {
                return Some((x as f32, y as f32));
            }
            let scale = MODEL
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_scale
                .max(1.0);
            Some(((pt.x as f64 / scale) as f32, (pt.y as f64 / scale) as f32))
        }
        #[cfg(target_os = "macos")]
        {
            let pt = win::cursor_pos();
            let scale = MODEL
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_scale
                .max(1.0);
            Some(((pt.x as f64 / scale) as f32, (pt.y as f64 / scale) as f32))
        }
        #[cfg(target_os = "linux")]
        {
            let pt = win::cursor_pos_opt()?;
            let scale = MODEL
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_scale
                .max(1.0);
            Some(((pt.x as f64 / scale) as f32, (pt.y as f64 / scale) as f32))
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            None
        }
    }

    fn cursor_work_area_dip(&self) -> Option<[f32; 4]> {
        #[cfg(windows)]
        {
            let pt = win::cursor_pos();
            if let Some(sc) = screens::ScreenLayout::current().screen_for_point((pt.x, pt.y)) {
                return Some(sc.work_logical);
            }
            let scale = MODEL
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_scale
                .max(1.0);
            monitor_work_area((pt.x, pt.y), scale)
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let pt = win::cursor_pos();
            let scale = MODEL
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_scale
                .max(1.0);
            monitor_work_area((pt.x, pt.y), scale)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            None
        }
    }

    fn prepare_overlay_show(&self, x: f32, y: f32, w: f32, h: f32) {
        #[cfg(target_os = "linux")]
        {
            let scale = MODEL.lock().unwrap().last_scale.max(1.0);
            let _ = win::prepare_overlay_window_before_show("MioClip Actions", x, y, w, h, scale);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (x, y, w, h);
    }

    fn position_overlay(&self, x: f32, y: f32, w: f32, h: f32) {
        #[cfg(target_os = "linux")]
        {
            static POSITION_GEN: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            let pos_gen = POSITION_GEN.fetch_add(1, Ordering::AcqRel) + 1;
            let (scale, source, shared) = {
                let m = MODEL.lock().unwrap();
                (m.last_scale.max(1.0), m.source, m.shared.clone())
            };
            if let Some(res) =
                win::position_overlay_window("MioClip Actions", x, y, w, h, scale, source)
            {
                shared.set_bar_hwnd(res.xid);
            }
            // Retry briefly while GTK 4 maps the window and Mutter settles its coordinates.
            std::thread::spawn(move || {
                let mut seen_window = false;
                for delay_ms in [8u64, 16, 24, 32, 48, 64, 90] {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                    if POSITION_GEN.load(Ordering::Acquire) != pos_gen {
                        return;
                    }
                    if seen_window && shared.bar_hwnd.load(Ordering::Acquire) == 0 {
                        return;
                    }
                    if let Some(res) =
                        win::position_overlay_window("MioClip Actions", x, y, w, h, scale, source)
                    {
                        seen_window = true;
                        shared.set_bar_hwnd(res.xid);
                        if res.settled {
                            // One final settle pass in case the WM re-centers right after map.
                            std::thread::sleep(std::time::Duration::from_millis(40));
                            if POSITION_GEN.load(Ordering::Acquire) != pos_gen
                                || shared.bar_hwnd.load(Ordering::Acquire) == 0
                            {
                                return;
                            }
                            let _ = win::position_overlay_window(
                                "MioClip Actions",
                                x,
                                y,
                                w,
                                h,
                                scale,
                                source,
                            );
                            return;
                        }
                    }
                }
            });
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (x, y, w, h);
    }

    fn set_overlay_visual_rect(&self, rect: Option<[f32; 4]>) {
        #[cfg(target_os = "macos")]
        {
            let r = rect.map(|[l, t, r, b]| mioclip_core::Rect {
                left: l.floor() as i32,
                top: t.floor() as i32,
                right: r.ceil() as i32,
                bottom: b.ceil() as i32,
            });
            win::set_overlay_visual_rect(r);
        }
        #[cfg(target_os = "linux")]
        if rect.is_none() {
            MODEL
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .shared
                .set_bar_hwnd(0);
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let _ = rect;
    }

    fn needs_accessibility_permission(&self) -> bool {
        #[cfg(all(target_os = "macos", debug_assertions))]
        if std::env::var_os("MIOCLIP_DEBUG_AX_UNTRUSTED").is_some() {
            return true;
        }
        #[cfg(target_os = "macos")]
        {
            !win::accessibility_trusted()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    fn open_accessibility_settings(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            std::thread::spawn(|| {
                let _ = win::open_accessibility_settings();
            });
            true
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    fn set_tutorial_stage(&self, stage: TutorialStage) {
        tutorial::set_stage(stage);
        let (mode, sens, has_cmds) = {
            let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
            if !m.started
                && matches!(
                    stage,
                    TutorialStage::Select | TutorialStage::Paste | TutorialStage::Tools
                )
                && capture::spawn(m.shared.clone(), deliver).is_ok()
            {
                m.started = true;
            }
            m.dismiss();
            (
                m.prefs.tools_extra_trigger,
                m.prefs.tools_middle_hold_sensitivity,
                tools_layout::has_enabled_tools_commands(&m.entries, &m.prefs),
            )
        };
        sync_tools_extra_trigger(mode, sens, has_cmds);
    }

    fn reset_tutorial_session(&self) {
        tutorial::reset_session();
    }

    fn tutorial_progress(&self) -> TutorialProgress {
        tutorial::progress()
    }

    fn trigger_tutorial_tools_bar(&self) -> bool {
        if tutorial::stage() != TutorialStage::Tools {
            return false;
        }
        dispatch_tools_bar_trigger(mioclip_core::manifest::ToolsBarTriggerSource::Hotkey, true)
    }

    fn has_middle_button_mouse(&self) -> bool {
        mioclip_core::tools_trigger::has_middle_button_mouse()
    }

    fn copy_text(&self, text: &str) -> bool {
        mioclip_core::capture::clipboard::write_text(text)
    }

    fn copy_image(
        &self,
        svg: Option<&str>,
        data_uri: Option<&str>,
        file_path: Option<&str>,
        size: Option<(f32, f32)>,
    ) -> bool {
        let svg = svg.map(str::to_owned);
        let data_uri = data_uri.map(str::to_owned);
        let file_path = file_path.map(str::to_owned);
        std::thread::spawn(move || {
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            if let Some(p) = file_path.as_deref()
                && is_gif_file(std::path::Path::new(p))
            {
                let path = std::path::Path::new(p);
                let _ = mioclip_core::capture::clipboard::write_file_drop(&[path]);
                return;
            }
            if let Some(uri) = data_uri.as_deref()
                && let Some(gif_bytes) = decode_gif_data_uri(uri)
            {
                #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
                {
                    if let Some(path) = stage_gif_for_clipboard(&gif_bytes) {
                        let _ =
                            mioclip_core::capture::clipboard::write_file_drop(&[path.as_path()]);
                    }
                    return;
                }
                #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
                {
                    let _ = gif_bytes;
                    return;
                }
            }
            let Some((rgba, w, h, png)) = rasterize_image_for_clipboard(
                svg.as_deref(),
                data_uri.as_deref(),
                file_path.as_deref(),
                size,
            ) else {
                return;
            };
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            {
                let _ = mioclip_core::capture::clipboard::write_image(&rgba, w, h, png.as_deref());
            }
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            {
                let _ = (rgba, w, h, png);
            }
        });
        true
    }

    fn paste_text(&self, text: &str) -> bool {
        let owned = text.to_owned();
        let (policy, source_hwnd) = {
            let mut m = MODEL.lock().unwrap();
            let src = if m.source != 0 {
                m.source
            } else {
                m.last_source
            };
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            let policy = if src != 0 {
                let snap = win::window_snapshot(win::to_hwnd(src), None);
                m.compiled_rules.action_policy_for_window(&snap)
            } else {
                mioclip_core::manifest::ProcessActionPolicy::default()
            };
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            let policy = mioclip_core::manifest::ProcessActionPolicy::default();
            m.dismiss();
            (policy, src)
        };
        std::thread::spawn(move || {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            {
                let target = win::to_hwnd(source_hwnd);
                if source_hwnd > 0 && !win::is_current_process_window(target) {
                    let _ = win::activate_window(target);
                    let deadline =
                        std::time::Instant::now() + std::time::Duration::from_millis(150);
                    while std::time::Instant::now() < deadline {
                        if win::foreground_window() == Some(target) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(30));
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(40));
                }
            }
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            {
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            #[cfg(windows)]
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            let _ = source_hwnd;
            let empty_opts = std::collections::HashMap::new();
            let inv = mioclip_exec::Invocation {
                full_text: &owned,
                matched: &owned,
                html: None,
                markdown: None,
                options: &empty_opts,
                boolean_options: None,
                number_options: None,
                item: None,
                modifiers: mioclip_ext::keycombo::Modifiers::default(),
                can_paste: true,
                can_cut: false,
                app_name: "",
                process: "",
                copy_shortcut: policy.copy_shortcut,
                paste_shortcut: policy.paste_shortcut,
                paste_settle_ms: policy.paste_settle_ms,
            };
            if let Err(e) =
                mioclip_exec::steps::after(mioclip_ext::Step::PasteResult, Some(&owned), &inv, true)
            {
                tracing::error!(error = %e, "click-to-paste from preview bubble failed");
            }
        });
        true
    }

    fn run(&self, revision: u32, index: u32) -> String {
        let tutorial_outcome = {
            let (anchor, english) = {
                let m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
                (m.last_anchor, m.is_english())
            };
            tutorial::try_handle_run(revision, index, anchor, english)
        };
        if let Some(outcome) = tutorial_outcome {
            return match outcome {
                tutorial::TutorialRunOutcome::Done => "done".into(),
                tutorial::TutorialRunOutcome::ShowResult { text, anchor } => {
                    if let Some((x, y, place, source_hwnd, work_area)) = anchor {
                        let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
                        let next_rev = m.revision.wrapping_add(1);
                        m.revision = next_rev;
                        m.buttons.clear();
                        m.button_roots.clear();
                        m.current_labels.clear();
                        m.source = source_hwnd;
                        m.event = serde_json::json!({
                            "kind": "result",
                            "x": x,
                            "y": y,
                            "place": place,
                            "rev": next_rev,
                            "text": text,
                            "pastable": false,
                            "large": false,
                            "preview": false,
                            "workArea": work_area,
                        })
                        .to_string();
                        mioclip_core::hook::MouseHook::set_bar_active(true);
                        m.shared.mark_bar_shown(mioclip_core::win::tick_count());
                        EVENT_WAITER.notify();
                    }
                    "stay".into()
                }
            };
        }
        let (prepared, cancel) = {
            let mut m = MODEL.lock().unwrap();
            let Some(prep) = m.prepare_action(revision, index) else {
                return "ignored".into();
            };
            let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
            m.active_cancel = Some(Arc::clone(&flag));
            (prep, flag)
        };
        match prepared {
            PreparedAction::RunJob {
                job,
                modifiers,
                stay,
                anchor,
                prev_view,
                parent_index,
                ..
            } => {
                std::thread::spawn(move || {
                    let pv = Some(prev_view);
                    let c_fb = Arc::clone(&cancel);
                    let c_live = Arc::clone(&cancel);
                    let live_cb: mioclip_exec::LiveShowCallback =
                        Arc::new(move |text, pastable, large, preview, window| {
                            let _ = deliver_feedback(
                                anchor,
                                None,
                                parent_index,
                                &c_live,
                                action_runner::ActionFeedback::Result {
                                    text,
                                    pastable,
                                    large,
                                    preview,
                                    window,
                                },
                            );
                        });
                    mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                        mioclip_exec::with_live_show(live_cb, || {
                            action_runner::run_job_with_callbacks(
                                job,
                                modifiers,
                                |_| {},
                                move |fb| {
                                    let _ = deliver_feedback(anchor, pv, parent_index, &c_fb, fb);
                                },
                            );
                        });
                    });
                });
                if stay { "stay".into() } else { "done".into() }
            }
            PreparedAction::InstallSnippet => "done".into(),
            PreparedAction::RunExtensionCommand {
                extension_id,
                command_id,
                item_id,
                target_hwnd,
            } => {
                let _ = self.run_extension_command_with_item(
                    &extension_id,
                    &command_id,
                    item_id.as_deref(),
                    target_hwnd,
                );
                "close".into()
            }
            PreparedAction::RunModule {
                target,
                full_text,
                matched,
                html,
                can_paste,
                can_cut,
                process,
                policy,
                modifiers,
                stay,
                anchor,
                prev_view,
                parent_index,
            } => {
                std::thread::spawn(move || {
                    let pv = Some(prev_view);
                    let c_fb = Arc::clone(&cancel);
                    let c_live = Arc::clone(&cancel);
                    let live_cb: mioclip_exec::LiveShowCallback =
                        Arc::new(move |text, pastable, large, preview, window| {
                            let _ = deliver_feedback(
                                anchor,
                                None,
                                parent_index,
                                &c_live,
                                action_runner::ActionFeedback::Result {
                                    text,
                                    pastable,
                                    large,
                                    preview,
                                    window,
                                },
                            );
                        });
                    mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                        mioclip_exec::with_live_show(live_cb, || {
                            action_runner::run_module_action_with_callbacks(
                                &target,
                                &full_text,
                                &matched,
                                html.as_deref(),
                                can_paste,
                                can_cut,
                                &process,
                                policy,
                                modifiers,
                                move |fb| {
                                    let _ = deliver_feedback(anchor, pv, parent_index, &c_fb, fb);
                                },
                            );
                        });
                    });
                });
                if stay { "stay".into() } else { "done".into() }
            }
        }
    }

    fn run_async(&self, revision: u32, index: u32) -> LocalBoxFuture<'static, String> {
        let prepared = {
            let mut m = MODEL.lock().unwrap();
            m.prepare_action(revision, index).map(|prep| {
                let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
                m.active_cancel = Some(Arc::clone(&flag));
                m.next_bubble_id = m.next_bubble_id.wrapping_add(1).max(1);
                let bubble_id = m.next_bubble_id;
                let maybe_ctx = match &prep {
                    PreparedAction::RunModule {
                        target,
                        full_text,
                        matched,
                        can_paste,
                        can_cut,
                        process,
                        policy,
                        anchor,
                        ..
                    } => {
                        let raw_hwnd = anchor.map_or(0, |a| a.3);
                        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
                        let target_hwnd = if raw_hwnd != 0
                            && !win::is_current_process_window(win::to_hwnd(raw_hwnd))
                        {
                            raw_hwnd
                        } else if m.last_source != 0
                            && !win::is_current_process_window(win::to_hwnd(m.last_source))
                        {
                            m.last_source
                        } else {
                            0
                        };
                        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
                        let target_hwnd = if raw_hwnd != 0 {
                            raw_hwnd
                        } else {
                            m.last_source
                        };
                        Some(action_runner::UiExecContext {
                            extension_id: target.extension_id.clone(),
                            base_dir: target.base.clone(),
                            script_source: target.source.clone(),
                            is_module: true,
                            options: Arc::clone(&target.offer.options),
                            boolean_options: Arc::clone(&target.offer.boolean_options),
                            number_options: Arc::clone(&target.offer.number_options),
                            secret_options: Arc::clone(&target.offer.secret_options),
                            item: target.offer.item.as_deref().cloned(),
                            full_text: full_text.clone(),
                            matched: matched.clone(),
                            can_paste: *can_paste,
                            can_cut: *can_cut,
                            process: process.clone(),
                            policy: *policy,
                            target_hwnd,
                            command_id: None,
                        })
                    }
                    PreparedAction::RunJob { job, anchor, .. } => {
                        let raw_hwnd = anchor.map_or(0, |a| a.3);
                        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
                        let target_hwnd = if raw_hwnd != 0
                            && !win::is_current_process_window(win::to_hwnd(raw_hwnd))
                        {
                            raw_hwnd
                        } else if m.last_source != 0
                            && !win::is_current_process_window(win::to_hwnd(m.last_source))
                        {
                            m.last_source
                        } else {
                            0
                        };
                        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
                        let target_hwnd = if raw_hwnd != 0 {
                            raw_hwnd
                        } else {
                            m.last_source
                        };
                        job.active_offer()
                            .and_then(|offer| match &offer.action.kind {
                                mioclip_ext::runtime::CompiledKind::JavaScript { source } => {
                                    let opts = if !offer.options.is_empty() {
                                        Arc::clone(&offer.options)
                                    } else {
                                        Arc::clone(&job.options)
                                    };
                                    Some(action_runner::UiExecContext {
                                        extension_id: offer.extension_id.clone(),
                                        base_dir: offer.action.base.clone(),
                                        script_source: source.clone(),
                                        is_module: false,
                                        options: opts,
                                        boolean_options: Arc::clone(&offer.boolean_options),
                                        number_options: Arc::clone(&offer.number_options),
                                        secret_options: Arc::clone(&offer.secret_options),
                                        item: offer.item.as_deref().cloned(),
                                        full_text: job.full_text.clone(),
                                        matched: job.text.clone(),
                                        can_paste: job.can_paste,
                                        can_cut: job.can_cut,
                                        process: job.process.clone(),
                                        policy: job.policy,
                                        target_hwnd,
                                        command_id: None,
                                    })
                                }
                                mioclip_ext::runtime::CompiledKind::Module { source } => {
                                    Some(action_runner::UiExecContext {
                                        extension_id: offer.extension_id.clone(),
                                        base_dir: offer.action.base.clone(),
                                        script_source: source.clone(),
                                        is_module: true,
                                        options: Arc::clone(&offer.options),
                                        boolean_options: Arc::clone(&offer.boolean_options),
                                        number_options: Arc::clone(&offer.number_options),
                                        secret_options: Arc::clone(&offer.secret_options),
                                        item: offer.item.as_deref().cloned(),
                                        full_text: job.full_text.clone(),
                                        matched: job.text.clone(),
                                        can_paste: job.can_paste,
                                        can_cut: job.can_cut,
                                        process: job.process.clone(),
                                        policy: job.policy,
                                        target_hwnd,
                                        command_id: None,
                                    })
                                }
                                _ => None,
                            })
                    }
                    PreparedAction::InstallSnippet | PreparedAction::RunExtensionCommand { .. } => {
                        None
                    }
                };
                if let Some(ctx) = maybe_ctx {
                    m.ui_contexts.push((bubble_id, ctx));
                    while m.ui_contexts.len() > 16 {
                        let Some(evict_idx) = m
                            .ui_contexts
                            .iter()
                            .position(|(id, _)| !m.pinned_ui_ids.contains(id))
                        else {
                            break;
                        };
                        let (evicted, _) = m.ui_contexts.remove(evict_idx);
                        if let Some(flag) = m.ui_cancels.remove(&evicted) {
                            flag.store(true, Ordering::Release);
                        }
                        m.pending_ui_envelopes.retain(|(bid, _, _)| *bid != evicted);
                        m.pending_ui_bytes =
                            m.pending_ui_envelopes.iter().map(|(_, b, _)| *b).sum();
                    }
                }
                (prep, flag, bubble_id)
            })
        };
        Box::pin(async move {
            let Some((prepared, cancel, bubble_id)) = prepared else {
                return "ignored".into();
            };
            match prepared {
                PreparedAction::InstallSnippet => "done".into(),
                PreparedAction::RunExtensionCommand {
                    extension_id,
                    command_id,
                    item_id,
                    target_hwnd,
                } => {
                    let _ = LiveBackend.run_extension_command_with_item(
                        &extension_id,
                        &command_id,
                        item_id.as_deref(),
                        target_hwnd,
                    );
                    "close".into()
                }
                PreparedAction::RunModule {
                    target,
                    full_text,
                    matched,
                    html,
                    can_paste,
                    can_cut,
                    process,
                    policy,
                    modifiers,
                    stay,
                    anchor,
                    prev_view,
                    parent_index,
                } => {
                    let (tx, rx) = async_channel::bounded::<&'static str>(1);
                    std::thread::spawn(move || {
                        let pv = Some(prev_view);
                        let c_fb = Arc::clone(&cancel);
                        let c_done = Arc::clone(&cancel);
                        let feedback_delivered =
                            Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let fb_flag = Arc::clone(&feedback_delivered);
                        let c_live = Arc::clone(&cancel);
                        let fb_live = Arc::clone(&feedback_delivered);
                        let live_cb: mioclip_exec::LiveShowCallback =
                            Arc::new(move |text, pastable, large, preview, window| {
                                if deliver_feedback_with_bubble(
                                    anchor,
                                    None,
                                    parent_index,
                                    bubble_id,
                                    &c_live,
                                    action_runner::ActionFeedback::Result {
                                        text,
                                        pastable,
                                        large,
                                        preview,
                                        window,
                                    },
                                ) {
                                    fb_live.store(true, Ordering::Release);
                                }
                            });
                        let c_card = Arc::clone(&cancel);
                        let fb_card = Arc::clone(&feedback_delivered);
                        let exec_id = {
                            let mut m = MODEL.lock().unwrap();
                            let id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
                            m.next_exec_id = m.next_exec_id.saturating_add(1);
                            id
                        };
                        let seq_card = std::sync::atomic::AtomicU64::new(1);
                        let live_card_cb: mioclip_exec::LiveUiCallback =
                            Arc::new(move |upd, ign| {
                                let seq = seq_card.fetch_add(1, Ordering::AcqRel);
                                match upd {
                                    mioclip_exec::ui::UiUpdate::Replace { doc }
                                        if !fb_card.load(Ordering::Acquire) =>
                                    {
                                        if deliver_feedback_with_bubble(
                                            anchor,
                                            None,
                                            parent_index,
                                            bubble_id,
                                            &c_card,
                                            action_runner::ActionFeedback::Ui { doc },
                                        ) {
                                            fb_card.store(true, Ordering::Release);
                                        }
                                    }
                                    other => {
                                        let env = mioclip_exec::ui::UiEnvelope {
                                            window_id: mioclip_exec::ui::WindowId(bubble_id),
                                            view_id: mioclip_exec::ui::ViewId(1),
                                            generation: 1,
                                            execution_id: exec_id,
                                            sequence: seq,
                                            update: other,
                                            single_entry_ignore_missing: ign,
                                        };
                                        let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                                    }
                                }
                            });
                        mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                            mioclip_exec::with_live_show(live_cb, || {
                                mioclip_exec::with_live_ui(live_card_cb, || {
                                    action_runner::run_module_action_with_callbacks(
                                        &target,
                                        &full_text,
                                        &matched,
                                        html.as_deref(),
                                        can_paste,
                                        can_cut,
                                        &process,
                                        policy,
                                        modifiers,
                                        move |fb| {
                                            if deliver_feedback_with_bubble(
                                                anchor,
                                                pv,
                                                parent_index,
                                                bubble_id,
                                                &c_fb,
                                                fb,
                                            ) {
                                                fb_flag.store(true, Ordering::Release);
                                            }
                                        },
                                    );
                                });
                            });
                        });
                        if !feedback_delivered.load(Ordering::Acquire) && !stay {
                            let mut m = MODEL.lock().unwrap();
                            if m.active_cancel
                                .as_ref()
                                .is_some_and(|a| Arc::ptr_eq(a, &c_done))
                            {
                                m.active_cancel = None;
                            }
                            if m.source == 0 && m.buttons.is_empty() {
                                m.shared.set_bar_hwnd(0);
                                mioclip_core::hook::MouseHook::set_bar_active(false);
                            }
                        }
                        let code = if c_done.load(Ordering::Acquire) {
                            "cancelled"
                        } else if feedback_delivered.load(Ordering::Acquire) {
                            "feedback"
                        } else if stay {
                            "stay"
                        } else {
                            "done"
                        };
                        let _ = tx.send_blocking(code);
                    });
                    rx.recv().await.unwrap_or("done").to_owned()
                }
                PreparedAction::RunJob {
                    job,
                    modifiers,
                    stay,
                    needs_deferred_wait,
                    anchor,
                    prev_view,
                    parent_index,
                } => {
                    let is_async_job = job
                        .inline_offer
                        .as_deref()
                        .or_else(|| job.actions.get(job.index))
                        .is_some_and(|o| is_async_script_action(&o.action));
                    let wait_completion = needs_deferred_wait || is_async_job;
                    if !wait_completion {
                        std::thread::spawn(move || {
                            let pv = Some(prev_view);
                            let c_fb = Arc::clone(&cancel);
                            let c_live = Arc::clone(&cancel);
                            let live_cb: mioclip_exec::LiveShowCallback =
                                Arc::new(move |text, pastable, large, preview, window| {
                                    let _ = deliver_feedback_with_bubble(
                                        anchor,
                                        None,
                                        parent_index,
                                        bubble_id,
                                        &c_live,
                                        action_runner::ActionFeedback::Result {
                                            text,
                                            pastable,
                                            large,
                                            preview,
                                            window,
                                        },
                                    );
                                });
                            let c_card = Arc::clone(&cancel);
                            let delivered_init = std::sync::atomic::AtomicBool::new(false);
                            let exec_id = {
                                let mut m = MODEL.lock().unwrap();
                                let id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
                                m.next_exec_id = m.next_exec_id.saturating_add(1);
                                id
                            };
                            let seq_card = std::sync::atomic::AtomicU64::new(1);
                            let live_card_cb: mioclip_exec::LiveUiCallback =
                                Arc::new(move |upd, ign| {
                                    let seq = seq_card.fetch_add(1, Ordering::AcqRel);
                                    match upd {
                                        mioclip_exec::ui::UiUpdate::Replace { doc }
                                            if !delivered_init.load(Ordering::Acquire) =>
                                        {
                                            if deliver_feedback_with_bubble(
                                                anchor,
                                                None,
                                                parent_index,
                                                bubble_id,
                                                &c_card,
                                                action_runner::ActionFeedback::Ui { doc },
                                            ) {
                                                delivered_init.store(true, Ordering::Release);
                                            }
                                        }
                                        other => {
                                            let env = mioclip_exec::ui::UiEnvelope {
                                                window_id: mioclip_exec::ui::WindowId(bubble_id),
                                                view_id: mioclip_exec::ui::ViewId(1),
                                                generation: 1,
                                                execution_id: exec_id,
                                                sequence: seq,
                                                update: other,
                                                single_entry_ignore_missing: ign,
                                            };
                                            let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                                        }
                                    }
                                });
                            mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                                mioclip_exec::with_live_show(live_cb, || {
                                    mioclip_exec::with_live_ui(live_card_cb, || {
                                        action_runner::run_job_with_callbacks(
                                            job,
                                            modifiers,
                                            |_| {},
                                            move |fb| {
                                                let _ = deliver_feedback_with_bubble(
                                                    anchor,
                                                    pv,
                                                    parent_index,
                                                    bubble_id,
                                                    &c_fb,
                                                    fb,
                                                );
                                            },
                                        );
                                    });
                                });
                            });
                        });
                        return if stay { "stay".into() } else { "done".into() };
                    }
                    let (tx, rx) = async_channel::bounded::<&'static str>(1);
                    std::thread::spawn(move || {
                        let pv = Some(prev_view);
                        let c_fb = Arc::clone(&cancel);
                        let c_done = Arc::clone(&cancel);
                        let sent = Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let sent_ready = Arc::clone(&sent);
                        let tx_ready = tx.clone();
                        let feedback_delivered =
                            Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let fb_flag = Arc::clone(&feedback_delivered);
                        let c_live = Arc::clone(&cancel);
                        let fb_live = Arc::clone(&feedback_delivered);
                        let live_cb: mioclip_exec::LiveShowCallback =
                            Arc::new(move |text, pastable, large, preview, window| {
                                if deliver_feedback_with_bubble(
                                    anchor,
                                    None,
                                    parent_index,
                                    bubble_id,
                                    &c_live,
                                    action_runner::ActionFeedback::Result {
                                        text,
                                        pastable,
                                        large,
                                        preview,
                                        window,
                                    },
                                ) {
                                    fb_live.store(true, Ordering::Release);
                                }
                            });
                        let c_card = Arc::clone(&cancel);
                        let fb_card = Arc::clone(&feedback_delivered);
                        let exec_id = {
                            let mut m = MODEL.lock().unwrap();
                            let id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
                            m.next_exec_id = m.next_exec_id.saturating_add(1);
                            id
                        };
                        let seq_card = std::sync::atomic::AtomicU64::new(1);
                        let live_card_cb: mioclip_exec::LiveUiCallback =
                            Arc::new(move |upd, ign| {
                                let seq = seq_card.fetch_add(1, Ordering::AcqRel);
                                match upd {
                                    mioclip_exec::ui::UiUpdate::Replace { doc }
                                        if !fb_card.load(Ordering::Acquire) =>
                                    {
                                        if deliver_feedback_with_bubble(
                                            anchor,
                                            None,
                                            parent_index,
                                            bubble_id,
                                            &c_card,
                                            action_runner::ActionFeedback::Ui { doc },
                                        ) {
                                            fb_card.store(true, Ordering::Release);
                                        }
                                    }
                                    other => {
                                        let env = mioclip_exec::ui::UiEnvelope {
                                            window_id: mioclip_exec::ui::WindowId(bubble_id),
                                            view_id: mioclip_exec::ui::ViewId(1),
                                            generation: 1,
                                            execution_id: exec_id,
                                            sequence: seq,
                                            update: other,
                                            single_entry_ignore_missing: ign,
                                        };
                                        let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                                    }
                                }
                            });
                        mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                            mioclip_exec::with_live_show(live_cb, || {
                                mioclip_exec::with_live_ui(live_card_cb, || {
                                    action_runner::run_job_with_callbacks(
                                        job,
                                        modifiers,
                                        move |ok| {
                                            if !ok && !sent_ready.swap(true, Ordering::AcqRel) {
                                                let _ = tx_ready.send_blocking("empty");
                                            }
                                        },
                                        move |fb| {
                                            if deliver_feedback_with_bubble(
                                                anchor,
                                                pv,
                                                parent_index,
                                                bubble_id,
                                                &c_fb,
                                                fb,
                                            ) {
                                                fb_flag.store(true, Ordering::Release);
                                            }
                                        },
                                    );
                                });
                            });
                        });
                        if !feedback_delivered.load(Ordering::Acquire) && !stay {
                            let mut m = MODEL.lock().unwrap();
                            if m.active_cancel
                                .as_ref()
                                .is_some_and(|a| Arc::ptr_eq(a, &c_done))
                            {
                                m.active_cancel = None;
                            }
                            if m.source == 0 && m.buttons.is_empty() {
                                m.shared.set_bar_hwnd(0);
                                mioclip_core::hook::MouseHook::set_bar_active(false);
                            }
                        }
                        if !sent.swap(true, Ordering::AcqRel) {
                            let code = if c_done.load(Ordering::Acquire) {
                                "cancelled"
                            } else if feedback_delivered.load(Ordering::Acquire) {
                                "feedback"
                            } else if stay {
                                "stay"
                            } else {
                                "done"
                            };
                            let _ = tx.send_blocking(code);
                        }
                    });
                    rx.recv().await.unwrap_or("empty").to_owned()
                }
            }
        })
    }

    fn wait_event(&self) -> LocalBoxFuture<'static, Result<String, String>> {
        Box::pin(async move {
            loop {
                {
                    let mut m = MODEL.lock().unwrap();
                    let ev = m.take_next_event();
                    if !ev.is_empty() {
                        return Ok(ev);
                    }
                    if !m.pending_ui_envelopes.is_empty() {
                        return Ok(String::new());
                    }
                }
                EVENT_WAITER.wait().await;
            }
        })
    }

    fn open_folder(&self) -> bool {
        let Some(path) = settings::extensions_dir() else {
            return false;
        };
        mioclip_exec::open_dir_in_default_manager(path)
    }

    fn running_apps(&self, all: bool) -> Vec<String> {
        let mut names: Vec<_> = win::enumerate_running_gui_apps(all)
            .into_iter()
            .map(|app| app.process_name)
            .collect();
        names.sort_by_key(|s| s.to_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names
    }

    fn take_launch_args(&self) -> Vec<String> {
        protocol::take_initial_links()
    }

    fn trim_memory(&self) {
        event_bus::collect_garbage();
        mioclip_core::win::trim_working_set();
    }

    fn usage_stats(&self, range: &str) -> UsageReport {
        let val = MODEL
            .lock()
            .unwrap()
            .stats
            .query_range(range, stats::LocalNow::now());
        serde_json::from_value(val).unwrap_or_default()
    }

    fn pick_file_path(&self, filters: String) -> LocalBoxFuture<'static, String> {
        Box::pin(async move {
            #[cfg(windows)]
            {
                blocking(move || {
                    let exts = parse_filter_extensions(&filters);
                    let mut filter_utf16: Vec<u16> = Vec::new();
                    if !exts.is_empty() {
                        let pattern = exts
                            .iter()
                            .map(|e| format!("*.{e}"))
                            .collect::<Vec<_>>()
                            .join(";");
                        let label = format!("Files ({pattern})");
                        filter_utf16.extend(label.encode_utf16());
                        filter_utf16.push(0);
                        filter_utf16.extend(pattern.encode_utf16());
                        filter_utf16.push(0);
                    }
                    filter_utf16.extend("All Files (*.*)\0*.*\0".encode_utf16());
                    filter_utf16.push(0);

                    let mut file_buf = vec![0u16; 4096];
                    let mut ofn = windows::Win32::UI::Controls::Dialogs::OPENFILENAMEW {
                        lStructSize: std::mem::size_of::<
                            windows::Win32::UI::Controls::Dialogs::OPENFILENAMEW,
                        >() as u32,
                        lpstrFilter: windows::core::PCWSTR(filter_utf16.as_ptr()),
                        lpstrFile: windows::core::PWSTR(file_buf.as_mut_ptr()),
                        nMaxFile: file_buf.len() as u32,
                        Flags: windows::Win32::UI::Controls::Dialogs::OFN_FILEMUSTEXIST
                            | windows::Win32::UI::Controls::Dialogs::OFN_PATHMUSTEXIST
                            | windows::Win32::UI::Controls::Dialogs::OFN_NOCHANGEDIR,
                        ..Default::default()
                    };
                    // SAFETY: filter_utf16 and file_buf outlive synchronous GetOpenFileNameW.
                    let ok = unsafe {
                        windows::Win32::UI::Controls::Dialogs::GetOpenFileNameW(&mut ofn).as_bool()
                    };
                    if ok {
                        let len = file_buf
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(file_buf.len());
                        String::from_utf16_lossy(&file_buf[..len])
                    } else {
                        String::new()
                    }
                })
                .await
                .unwrap_or_default()
            }
            #[cfg(target_os = "macos")]
            {
                blocking(move || {
                    let script = macos_choose_file_script(&filters);
                    let out = std::process::Command::new("osascript")
                        .args(["-e", &script])
                        .output()
                        .ok()?;
                    if !out.status.success() {
                        return None;
                    }
                    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    (!path.is_empty()).then_some(path)
                })
                .await
                .ok()
                .flatten()
                .unwrap_or_default()
            }
            #[cfg(target_os = "linux")]
            {
                blocking(move || {
                    let exts = parse_filter_extensions(&filters);
                    let mut zenity = std::process::Command::new("zenity");
                    zenity.arg("--file-selection");
                    if !exts.is_empty() {
                        let pattern = exts
                            .iter()
                            .map(|e| format!("*.{e}"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        zenity.arg(format!("--file-filter=Files ({pattern}) | {pattern}"));
                        zenity.arg("--file-filter=All files | *");
                    }
                    if let Ok(out) = zenity.output()
                        && out.status.success()
                    {
                        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if !path.is_empty() {
                            return Some(path);
                        }
                    }
                    let mut kdialog = std::process::Command::new("kdialog");
                    kdialog.arg("--getopenfilename").arg(".");
                    if !exts.is_empty() {
                        let pattern = exts
                            .iter()
                            .map(|e| format!("*.{e}"))
                            .collect::<Vec<_>>()
                            .join(" ");
                        kdialog.arg(pattern);
                    }
                    let out = kdialog.output().ok()?;
                    if !out.status.success() {
                        return None;
                    }
                    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    (!path.is_empty()).then_some(path)
                })
                .await
                .ok()
                .flatten()
                .unwrap_or_default()
            }
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            {
                let _ = filters;
                String::new()
            }
        })
    }

    fn prepare_install(
        &self,
        kind: String,
        value: String,
    ) -> LocalBoxFuture<'static, Result<InstallPreview, String>> {
        Box::pin(async move {
            let raw =
                blocking(move || install::prepare(&kind, value).map_err(|e| format!("{e:#}")))
                    .await
                    .map_err(|e| e.to_string())??;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        })
    }

    fn finish_install(
        &self,
        ticket: String,
        confirm: bool,
    ) -> LocalBoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            blocking(move || install::finish(&ticket, confirm).map_err(|e| format!("{e:#}")))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn prepare_update_all(&self) -> LocalBoxFuture<'static, Result<BatchUpdatePreview, String>> {
        Box::pin(async move {
            let raw = blocking(|| install::prepare_update_all().map_err(|e| format!("{e:#}")))
                .await
                .map_err(|e| e.to_string())??;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        })
    }

    fn finish_update_all(
        &self,
        ticket: String,
        confirm: bool,
        selected_ids: Vec<String>,
    ) -> LocalBoxFuture<'static, Result<BatchUpdateResult, String>> {
        Box::pin(async move {
            let raw = blocking(move || {
                install::finish_update_all(&ticket, confirm, &selected_ids)
                    .map_err(|e| format!("{e:#}"))
            })
            .await
            .map_err(|e| e.to_string())??;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        })
    }

    fn uninstall_extension(&self, id: String) -> LocalBoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            blocking(move || install::uninstall(&id).map_err(|e| format!("{e:#}")))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn fetch_store_catalog(
        &self,
        force: bool,
    ) -> LocalBoxFuture<'static, Result<StoreCatalog, String>> {
        let (priority, custom_sources) = {
            let m = MODEL.lock().unwrap();
            let priority = m
                .prefs
                .extra
                .get("update priority")
                .and_then(|v| v.as_str())
                .filter(|s| *s == "official")
                .unwrap_or("mirror")
                .to_owned();
            (priority, m.prefs.store_sources.clone())
        };
        Box::pin(async move {
            blocking(move || store::fetch_catalog(force, &priority, &custom_sources))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn save_store_source(
        &self,
        id: Option<String>,
        name: String,
        url: String,
        enabled: Option<bool>,
    ) -> Result<String, String> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err("请输入源名称 / Please enter a source name".to_owned());
        }
        let normalized_url = store::validate_store_url(&url)?;
        let mut m = MODEL.lock().unwrap();
        let mut next = m.prefs.clone();
        let editing_id = id.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        if editing_id
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case(store::OFFICIAL_SOURCE_ID))
        {
            return Err("官方源不可修改 / Official source cannot be modified".to_owned());
        }
        if next
            .store_sources
            .iter()
            .any(|s| s.url == normalized_url && editing_id.as_deref() != Some(&s.id))
        {
            return Err("该商店源 URL 已存在 / Source URL already exists".to_owned());
        }
        let saved_id = if let Some(eid) = editing_id {
            let target = next
                .store_sources
                .iter_mut()
                .find(|s| s.id == eid)
                .ok_or_else(|| "找不到该商店源 / Store source not found".to_owned())?;
            target.name = name;
            if target.url != normalized_url {
                store::delete_source_cache(&eid);
            }
            target.url = normalized_url;
            if let Some(en) = enabled {
                target.enabled = en;
            }
            eid
        } else {
            let base_id = store::make_source_id(&normalized_url);
            let mut new_id = base_id.clone();
            let mut suffix = 2u32;
            while next.store_sources.iter().any(|s| s.id == new_id) {
                new_id = format!("{base_id}-{suffix}");
                suffix += 1;
            }
            next.store_sources
                .push(mioclip_runtime::settings::StoreSourceConfig {
                    id: new_id.clone(),
                    name,
                    url: normalized_url,
                    enabled: enabled.unwrap_or(true),
                });
            new_id
        };
        next.save(&settings::config_path().ok_or("找不到配置目录")?)
            .map_err(|e| e.to_string())?;
        m.prefs = next;
        store::invalidate_memory_cache();
        Ok(saved_id)
    }

    fn toggle_store_source(&self, id: String, enabled: bool) -> Result<(), String> {
        let mut m = MODEL.lock().unwrap();
        let mut next = m.prefs.clone();
        let target = next
            .store_sources
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| "找不到该商店源 / Store source not found".to_owned())?;
        target.enabled = enabled;
        next.save(&settings::config_path().ok_or("找不到配置目录")?)
            .map_err(|e| e.to_string())?;
        m.prefs = next;
        store::invalidate_memory_cache();
        Ok(())
    }

    fn delete_store_source(&self, id: String) -> Result<(), String> {
        let mut m = MODEL.lock().unwrap();
        let mut next = m.prefs.clone();
        let before = next.store_sources.len();
        next.store_sources.retain(|s| s.id != id);
        if next.store_sources.len() == before {
            return Err("找不到该商店源 / Store source not found".to_owned());
        }
        next.save(&settings::config_path().ok_or("找不到配置目录")?)
            .map_err(|e| e.to_string())?;
        m.prefs = next;
        store::delete_source_cache(&id);
        store::invalidate_memory_cache();
        Ok(())
    }

    fn probe_store_source(
        &self,
        url: String,
    ) -> LocalBoxFuture<'static, Result<StoreSourceProbeResult, String>> {
        let priority = MODEL
            .lock()
            .unwrap()
            .prefs
            .extra
            .get("update priority")
            .and_then(|v| v.as_str())
            .filter(|s| *s == "official")
            .unwrap_or("mirror")
            .to_owned();
        Box::pin(async move {
            blocking(move || store::probe_source(&url, &priority))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn install_store_extension(
        &self,
        download_url: String,
        expected_id: String,
    ) -> LocalBoxFuture<'static, Result<StoreInstallResult, String>> {
        Box::pin(async move {
            blocking(move || {
                install::install_from_store(download_url, Some(expected_id))
                    .map_err(|e| format!("{e:#}"))
            })
            .await
            .map_err(|e| e.to_string())?
        })
    }

    fn probe_subscription(
        &self,
        kind: String,
        value: String,
    ) -> LocalBoxFuture<'static, Result<SubProbePreview, String>> {
        Box::pin(async move {
            let raw = sub_bridge::probe(kind, value).await?;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        })
    }

    fn confirm_subscription(&self, ticket: String, selected_json: String, confirm: bool) -> String {
        sub_bridge::confirm(ticket, selected_json, confirm)
    }

    fn sync_subscriptions(
        &self,
        id: String,
        force: bool,
    ) -> LocalBoxFuture<'static, Result<SyncResult, String>> {
        Box::pin(async move {
            let raw = sub_bridge::sync(id, force).await?;
            serde_json::from_str(&raw).map_err(|e| e.to_string())
        })
    }

    fn mutate_subscription(
        &self,
        action: String,
        id: String,
        value: String,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            let _ = sub_bridge::mutate(action, id, value, enabled).await?;
            Ok(())
        })
    }

    fn pick_save_backup_path(&self, default_name: String) -> LocalBoxFuture<'static, String> {
        Box::pin(async move {
            blocking(move || backup::pick_save_backup_path(&default_name))
                .await
                .unwrap_or_default()
        })
    }

    fn export_local_backup(
        &self,
        path: String,
        include_secrets: bool,
    ) -> LocalBoxFuture<'static, Result<BackupSummary, String>> {
        Box::pin(async move {
            blocking(move || backup::export_local(&path, include_secrets))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn inspect_local_backup(
        &self,
        path: String,
    ) -> LocalBoxFuture<'static, Result<BackupPreview, String>> {
        Box::pin(async move {
            blocking(move || backup::inspect_local(&path))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn restore_local_backup(
        &self,
        path: String,
    ) -> LocalBoxFuture<'static, Result<BackupRestoreReport, String>> {
        Box::pin(async move {
            blocking(move || backup::restore_local(&path))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn load_cloud_sync_config(&self) -> CloudSyncPublicConfig {
        backup::load_public_config()
    }

    fn save_cloud_sync_config(
        &self,
        input: SaveCloudSyncInput,
    ) -> LocalBoxFuture<'static, Result<CloudSyncPublicConfig, String>> {
        Box::pin(async move {
            blocking(move || backup::save_config(input))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn test_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<CloudTestReport, String>> {
        Box::pin(async move {
            blocking(move || backup::test_cloud(&provider))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn upload_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<CloudUploadReport, String>> {
        Box::pin(async move {
            blocking(move || backup::upload_cloud(&provider))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn inspect_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<BackupPreview, String>> {
        Box::pin(async move {
            blocking(move || backup::inspect_cloud(&provider))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn restore_cloud_sync(
        &self,
        provider: String,
    ) -> LocalBoxFuture<'static, Result<BackupRestoreReport, String>> {
        Box::pin(async move {
            blocking(move || backup::restore_cloud(&provider))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn clear_cloud_sync(&self, provider: String) -> LocalBoxFuture<'static, Result<(), String>> {
        Box::pin(async move {
            blocking(move || backup::clear_cloud(&provider))
                .await
                .map_err(|e| e.to_string())?
        })
    }

    fn open_data_dir(&self) -> Result<(), String> {
        backup::open_data_dir()
    }

    fn extension_data_bytes(&self, id: &str) -> u64 {
        let Some(cache_base) = settings::extension_cache_dir() else {
            return 0;
        };
        mioclip_exec::storage::extension_cache_bytes(&cache_base, id)
    }

    fn clear_extension_data(&self, id: &str) -> Result<u64, String> {
        let Some(cache_base) = settings::extension_cache_dir() else {
            return Err("找不到本地缓存目录".into());
        };
        mioclip_exec::storage::clear_extension_cache(&cache_base, id)
    }

    fn extension_local_data_bytes(&self, id: &str) -> u64 {
        let (Some(data_base), Some(storage_base)) =
            (settings::extension_data_dir(), settings::storage_dir())
        else {
            return 0;
        };
        mioclip_exec::storage::extension_local_bytes(&data_base, &storage_base, id)
    }

    fn clear_extension_local_data(&self, id: &str) -> Result<u64, String> {
        let (Some(data_base), Some(storage_base)) =
            (settings::extension_data_dir(), settings::storage_dir())
        else {
            return Err("找不到本地数据目录".into());
        };
        let freed =
            mioclip_exec::storage::clear_extension_local_data(&data_base, &storage_base, id)?;
        if freed > 0 {
            let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
            while m.pending_host_notifies.len() >= 64 {
                m.pending_host_notifies.pop_front();
            }
            m.pending_host_notifies.push_back((
                id.to_owned(),
                serde_json::json!({ "type": "localDataCleared" }),
            ));
            EVENT_WAITER.notify();
        }
        Ok(freed)
    }

    fn extension_source(&self, id: &str) -> Result<ExtensionSourceView, String> {
        let m = MODEL.lock().unwrap();
        let entry = m
            .entries
            .iter()
            .find(|e| entry_id(e) == id)
            .ok_or_else(|| "找不到该扩展".to_owned())?;
        extensions::read_extension_source(entry)
    }

    fn open_extension_folder(&self, id: &str) -> Result<(), String> {
        let dir = {
            let m = MODEL.lock().unwrap();
            let entry = m
                .entries
                .iter()
                .find(|e| entry_id(e) == id)
                .ok_or_else(|| "找不到该扩展".to_owned())?;
            extensions::extension_dir_path(entry)?
        };
        if mioclip_exec::open_dir_in_default_manager(dir) {
            Ok(())
        } else {
            Err("无法打开扩展目录".into())
        }
    }

    fn diagnostic_log_path(&self) -> String {
        mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn read_diagnostic_log(
        &self,
        max_bytes: usize,
        min_level: Option<&str>,
        scope: Option<&str>,
        query: Option<&str>,
    ) -> Result<mioclip_core::diag_log::DiagnosticLogPage, String> {
        let path = mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
            .ok_or_else(|| "找不到日志目录".to_owned())?;
        mioclip_core::diag_log::read_log_tail(&path, max_bytes, min_level, scope, query)
    }

    fn clear_diagnostic_log(&self) -> Result<(), String> {
        let path = mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
            .ok_or_else(|| "找不到日志目录".to_owned())?;
        mioclip_core::diag_log::clear_log_file(&path);
        Ok(())
    }

    fn open_diagnostic_log(&self) -> Result<(), String> {
        let path = mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
            .ok_or_else(|| "找不到日志目录".to_owned())?;
        let opened = if path.exists() {
            mioclip_exec::open_path_in_default_app(&path.to_string_lossy())
        } else if let Some(parent) = path.parent() {
            mioclip_exec::open_dir_in_default_manager(parent.to_path_buf())
        } else {
            false
        };
        if opened {
            Ok(())
        } else {
            Err("无法打开日志文件".into())
        }
    }

    fn has_previous_diagnostic_log(&self) -> bool {
        let Some(path) = mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
        else {
            return false;
        };
        let prev = mioclip_core::diag_log::previous_log_path(&path);
        prev.metadata().is_ok_and(|m| m.len() > 0)
    }

    fn read_previous_diagnostic_log(
        &self,
        max_bytes: usize,
        min_level: Option<&str>,
        scope: Option<&str>,
        query: Option<&str>,
    ) -> Result<mioclip_core::diag_log::DiagnosticLogPage, String> {
        let path = mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
            .ok_or_else(|| "找不到日志目录".to_owned())?;
        let prev = mioclip_core::diag_log::previous_log_path(&path);
        mioclip_core::diag_log::read_log_tail(&prev, max_bytes, min_level, scope, query)
    }

    fn clear_previous_diagnostic_log(&self) -> Result<(), String> {
        let path = mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
            .ok_or_else(|| "找不到日志目录".to_owned())?;
        let prev = mioclip_core::diag_log::previous_log_path(&path);
        mioclip_core::diag_log::clear_log_file(&prev);
        Ok(())
    }

    fn open_previous_diagnostic_log(&self) -> Result<(), String> {
        let path = mioclip_core::diag_log::primary_log_path()
            .or_else(|| settings::local_dir().map(|d| d.join("diagnostic.log")))
            .ok_or_else(|| "找不到日志目录".to_owned())?;
        let prev = mioclip_core::diag_log::previous_log_path(&path);
        let opened = if prev.exists() {
            mioclip_exec::open_path_in_default_app(&prev.to_string_lossy())
        } else if let Some(parent) = prev.parent() {
            mioclip_exec::open_dir_in_default_manager(parent.to_path_buf())
        } else {
            false
        };
        if opened {
            Ok(())
        } else {
            Err("无法打开日志文件".into())
        }
    }

    fn dispatch_ui_event(
        &self,
        bubble_id: u64,
        view_id: mioclip_exec::ui::ViewId,
        generation: u64,
        _source_key: Option<String>,
        event: mioclip_exec::ui::UiEventPayload,
    ) -> async_channel::Receiver<UiStreamEvent> {
        let (tx, rx) = async_channel::bounded(64);
        let entry = {
            let mut m = MODEL.lock().unwrap();
            let Some(pos) = m.ui_contexts.iter().position(|(id, _)| *id == bubble_id) else {
                return rx;
            };
            let (_, ctx) = m.ui_contexts.remove(pos);
            m.ui_contexts.push((bubble_id, ctx.clone()));
            if let Some(prev) = m.ui_cancels.remove(&bubble_id) {
                prev.store(true, Ordering::Release);
            }
            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
            m.ui_cancels.insert(bubble_id, Arc::clone(&cancel));
            let exec_id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
            m.next_exec_id = m.next_exec_id.saturating_add(1);
            Some((ctx, cancel, exec_id))
        };
        let Some((ctx, cancel, exec_id)) = entry else {
            return rx;
        };
        std::thread::spawn(move || {
            let tx_live = tx.clone();
            let c_live = Arc::clone(&cancel);
            let seq = std::sync::atomic::AtomicU64::new(1);
            let live_cb: mioclip_exec::LiveUiCallback = Arc::new(move |upd, ign| {
                let s = seq.fetch_add(1, Ordering::AcqRel);
                let env = mioclip_exec::ui::UiEnvelope {
                    window_id: mioclip_exec::ui::WindowId(bubble_id),
                    view_id,
                    generation,
                    execution_id: exec_id,
                    sequence: s,
                    update: upd,
                    single_entry_ignore_missing: ign,
                };
                let _ = send_ui_stream_cancelable(
                    &tx_live,
                    UiStreamEvent::Envelope(Box::new(env)),
                    &c_live,
                );
            });
            let tx_fb = tx.clone();
            let c_fb = Arc::clone(&cancel);
            let fb_seq = std::sync::atomic::AtomicU64::new(1_000_000);
            mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                mioclip_exec::with_live_ui(live_cb, || {
                    action_runner::run_ui_event_with_callbacks(&ctx, &event, move |fb| {
                        if c_fb.load(Ordering::Acquire) {
                            return;
                        }
                        match fb {
                            action_runner::ActionFeedback::Ui { doc } => {
                                let s = fb_seq.fetch_add(1, Ordering::AcqRel);
                                let env = mioclip_exec::ui::UiEnvelope {
                                    window_id: mioclip_exec::ui::WindowId(bubble_id),
                                    view_id,
                                    generation,
                                    execution_id: exec_id,
                                    sequence: s,
                                    update: mioclip_exec::ui::UiUpdate::Replace { doc },
                                    single_entry_ignore_missing: false,
                                };
                                let _ = send_ui_stream_cancelable(
                                    &tx_fb,
                                    UiStreamEvent::Envelope(Box::new(env)),
                                    &c_fb,
                                );
                            }
                            action_runner::ActionFeedback::Error { message } => {
                                let _ = send_ui_stream_cancelable(
                                    &tx_fb,
                                    UiStreamEvent::Error(message),
                                    &c_fb,
                                );
                            }
                            _ => {}
                        }
                    });
                });
            });
            let _ = tx.try_send(UiStreamEvent::Done);
            let mut m = MODEL.lock().unwrap();
            if m.ui_cancels
                .get(&bubble_id)
                .is_some_and(|cur| Arc::ptr_eq(cur, &cancel))
            {
                m.ui_cancels.remove(&bubble_id);
            }
        });
        rx
    }

    fn take_next_ui_envelope(&self) -> Option<mioclip_exec::ui::UiEnvelope> {
        MODEL.lock().unwrap().pop_next_ui_envelope()
    }

    fn take_next_host_notify(&self) -> Option<(String, serde_json::Value)> {
        MODEL
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_next_host_notify()
    }

    fn open_extension_settings_ui(
        &self,
        ext_id: &str,
        session_id: u64,
    ) -> async_channel::Receiver<UiStreamEvent> {
        run_settings_ui_channel(ext_id, session_id, mioclip_exec::ui::ViewId(1), 1, None)
    }

    fn reload_extension_settings_ui(
        &self,
        ext_id: &str,
        session_id: u64,
        view_id: mioclip_exec::ui::ViewId,
        generation: u64,
    ) -> async_channel::Receiver<UiStreamEvent> {
        run_settings_ui_channel(ext_id, session_id, view_id, generation, None)
    }

    fn dispatch_extension_settings_event(
        &self,
        ext_id: &str,
        session_id: u64,
        view_id: mioclip_exec::ui::ViewId,
        generation: u64,
        event: mioclip_exec::ui::UiEventPayload,
    ) -> async_channel::Receiver<UiStreamEvent> {
        run_settings_ui_channel(ext_id, session_id, view_id, generation, Some(event))
    }

    fn speak_text(&self, text: &str, lang: Option<&str>) -> Result<(), String> {
        let t = text.to_owned();
        let l = lang.map(str::to_owned);
        std::thread::spawn(move || {
            if let Err(e) = mioclip_exec::speak::speak_text(&t, l.as_deref()) {
                tracing::warn!(error = %e, "speak_text failed");
            }
        });
        Ok(())
    }

    fn play_audio_url(&self, url: &str) -> Result<(), String> {
        let u = url.to_owned();
        std::thread::spawn(move || {
            if let Err(e) = mioclip_exec::speak::play_audio_url(&u) {
                tracing::warn!(error = %e, "play_audio_url failed");
            }
        });
        Ok(())
    }

    fn open_external_url(&self, url: &str) -> bool {
        mioclip_exec::open_url(url).is_ok()
    }

    fn set_ui_pinned_alive(&self, bubble_id: u64, alive: bool) {
        if bubble_id == 0 {
            return;
        }
        let mut m = MODEL.lock().unwrap();
        if alive {
            m.pinned_ui_ids.insert(bubble_id);
        } else {
            m.pinned_ui_ids.remove(&bubble_id);
            m.detached_bubble_ids.remove(&bubble_id);
            if let Some(cancel) = m.ui_cancels.remove(&bubble_id) {
                cancel.store(true, Ordering::Release);
            }
            if let Some(pos) = m.ui_contexts.iter().position(|(id, _)| *id == bubble_id) {
                let item = m.ui_contexts.remove(pos);
                m.ui_contexts.push(item);
            }
            // Keep closed window context in the bounded LRU so tray recall stays interactive.
            while m.ui_contexts.len() > 16 {
                let Some(evict_idx) = m
                    .ui_contexts
                    .iter()
                    .position(|(id, _)| *id != bubble_id && !m.pinned_ui_ids.contains(id))
                    .or_else(|| {
                        m.ui_contexts
                            .iter()
                            .position(|(id, _)| !m.pinned_ui_ids.contains(id))
                    })
                else {
                    break;
                };
                let (evicted, _) = m.ui_contexts.remove(evict_idx);
                if let Some(flag) = m.ui_cancels.remove(&evicted) {
                    flag.store(true, Ordering::Release);
                }
                m.pending_ui_envelopes.retain(|(bid, _, _)| *bid != evicted);
                m.pending_ui_bytes = m.pending_ui_envelopes.iter().map(|(_, b, _)| *b).sum();
            }
        }
    }

    fn ui_extension_id(&self, bubble_id: u64) -> Option<String> {
        let m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
        m.ui_contexts
            .iter()
            .find(|(id, _)| *id == bubble_id)
            .map(|(_, ctx)| ctx.extension_id.clone())
    }

    fn effective_window_position_mode(
        &self,
        bubble_id: u64,
        window: &mioclip_exec::BubbleWindowOpts,
    ) -> mioclip_ext::WindowPositionMode {
        if bubble_id == 0 {
            return window.resolve_position_mode(None, false, None);
        }
        let m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
        let Some(ext_id) = m
            .ui_contexts
            .iter()
            .find(|(id, _)| *id == bubble_id)
            .map(|(_, ctx)| ctx.extension_id.as_str())
        else {
            return window.resolve_position_mode(None, false, None);
        };
        let (ext_default, ext_locked) = m
            .entries
            .iter()
            .find(|e| entry_id(e) == ext_id)
            .and_then(|e| e.extension.as_ref())
            .map_or((None, false), |ext| {
                (ext.position_mode, ext.lock_position_mode)
            });
        let user_override = m
            .prefs
            .extension_position_modes
            .get(ext_id)
            .and_then(|raw| mioclip_ext::WindowPositionMode::parse(raw));
        window.resolve_position_mode(ext_default, ext_locked, user_override)
    }

    fn ui_command_id(&self, bubble_id: u64) -> Option<String> {
        let m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
        m.ui_contexts
            .iter()
            .find(|(id, _)| *id == bubble_id)
            .and_then(|(_, ctx)| ctx.command_id.clone())
    }

    fn remembered_window_bounds(
        &self,
        bubble_id: u64,
        slot_key: &str,
    ) -> Option<RememberedWindowBounds> {
        let trimmed = slot_key.trim();
        if bubble_id == 0 || trimmed.is_empty() {
            return None;
        }
        let m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
        let ext_id = m
            .ui_contexts
            .iter()
            .find(|(id, _)| *id == bubble_id)
            .map(|(_, ctx)| ctx.extension_id.as_str())?;
        let key = format!("{ext_id}::{trimmed}");
        m.window_positions.get(&key).copied()
    }

    fn save_remembered_window_bounds(
        &self,
        bubble_id: u64,
        slot_key: &str,
        bounds: RememberedWindowBounds,
    ) {
        let trimmed = slot_key.trim();
        if bubble_id == 0
            || trimmed.is_empty()
            || !bounds.x.is_finite()
            || !bounds.y.is_finite()
            || bounds.w.is_some_and(|w| !w.is_finite())
            || bounds.h.is_some_and(|h| !h.is_finite())
        {
            return;
        }
        let snapshot = {
            let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
            let Some(ext_id) = m
                .ui_contexts
                .iter()
                .find(|(id, _)| *id == bubble_id)
                .map(|(_, ctx)| ctx.extension_id.clone())
            else {
                return;
            };
            let key = format!("{ext_id}::{trimmed}");
            if m.window_positions.len() >= MAX_WINDOW_POSITIONS
                && !m.window_positions.contains_key(&key)
                && let Some(evict) = m.window_positions.keys().next().cloned()
            {
                m.window_positions.remove(&evict);
            }
            let next = RememberedWindowBounds {
                x: bounds.x.clamp(-16384.0, 16384.0),
                y: bounds.y.clamp(-16384.0, 16384.0),
                w: bounds.w.map(|w| w.clamp(220.0, 1400.0)),
                h: bounds.h.map(|h| h.clamp(160.0, 1200.0)),
            };
            if m.window_positions.get(&key) == Some(&next) {
                return;
            }
            m.window_positions.insert(key, next);
            m.window_positions.clone()
        };
        if let Some(dir) = settings::local_dir() {
            enqueue_save_window_positions(dir.join("window_positions.json"), snapshot);
        }
    }

    fn duplicate_extension(&self, id: &str) -> Result<String, String> {
        let mut m = MODEL.lock().unwrap();
        let entry = m
            .entries
            .iter()
            .find(|e| entry_id(e) == id)
            .cloned()
            .ok_or_else(|| "找不到该扩展".to_owned())?;
        let mut next = m.prefs.clone();
        let en = m.is_english();
        let new_id = extensions::duplicate_extension_bundle(&entry, &m.entries, &mut next, en)?;
        if let Some(path) = settings::config_path() {
            next.save(&path).map_err(|e| e.to_string())?;
        }
        let prev = LayoutSnapshot::from_prefs(&m.prefs);
        m.undo_stack.push(prev);
        if m.undo_stack.len() > 30 {
            m.undo_stack.remove(0);
        }
        m.redo_stack.clear();
        m.prefs = next;
        m.reload_after_restore();
        Ok(new_id)
    }

    fn foreground_hwnd(&self) -> isize {
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            #[allow(clippy::unnecessary_cast)]
            win::foreground_window().map_or(0, |h| h.0 as isize)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            0
        }
    }

    fn run_extension_command(&self, ext_id: &str, command_id: &str, target_hwnd: isize) -> bool {
        self.run_extension_command_with_depth(ext_id, command_id, None, target_hwnd, 0, true)
    }
}

thread_local! {
    static CHILD_INVOKE_FLAG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn emit_standalone_pill(
    message: String,
    loading: bool,
    duration_ms: Option<u32>,
    anchor: PopupAnchor,
    cancel: &Arc<std::sync::atomic::AtomicBool>,
) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let (px, py) = LiveBackend
        .cursor_pos_dip()
        .map(|(cx, cy)| (cx as f64, cy as f64))
        .unwrap_or((anchor.0, anchor.1));
    let wa = LiveBackend.cursor_work_area_dip().or(anchor.4);
    let pill_y = if let Some([_wl, wt, _wr, wb]) = wa {
        let below = py + 14.0;
        if below + 35.0 > f64::from(wb) - 12.0 {
            (py - 14.0 - 35.0).max(f64::from(wt) + 12.0)
        } else {
            below
        }
    } else {
        py + 14.0
    };
    let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let next_rev = m.revision.wrapping_add(1);
    m.revision = next_rev;
    m.buttons.clear();
    m.button_roots.clear();
    m.current_labels.clear();
    m.source = 0;
    m.is_tools_bar = false;
    m.active_cancel = loading.then(|| Arc::clone(cancel));
    m.event = serde_json::json!({
        "kind": "pill",
        "x": px,
        "y": pill_y,
        "place": "below",
        "rev": next_rev,
        "text": message,
        "loading": loading,
        "durationMs": duration_ms,
        "workArea": wa,
    })
    .to_string();
    EVENT_WAITER.notify();
}

fn is_loading_toast_tone(tone: Option<&str>) -> bool {
    tone.map(str::trim).is_some_and(|t| {
        t.eq_ignore_ascii_case("loading")
            || t.eq_ignore_ascii_case("pending")
            || t.eq_ignore_ascii_case("progress")
    })
}

fn clear_standalone_loading_pill(cancel: &Arc<std::sync::atomic::AtomicBool>) {
    let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
    if m.active_cancel
        .as_ref()
        .is_some_and(|cur| Arc::ptr_eq(cur, cancel))
    {
        m.active_cancel = None;
    }
    if m.event.is_empty() {
        m.event = "hide".into();
        EVENT_WAITER.notify();
    }
}

impl LiveBackend {
    fn run_extension_command_with_item(
        &self,
        ext_id: &str,
        command_id: &str,
        item_id: Option<&str>,
        target_hwnd: isize,
    ) -> bool {
        self.run_extension_command_with_depth(ext_id, command_id, item_id, target_hwnd, 0, false)
    }

    fn run_extension_command_with_depth(
        &self,
        ext_id: &str,
        command_id: &str,
        item_id: Option<&str>,
        target_hwnd: isize,
        invoke_depth: u32,
        allow_disabled_command: bool,
    ) -> bool {
        ensure_host_bridge_and_events();
        let (x, y) = self
            .cursor_pos_dip()
            .map(|(cx, cy)| (cx as f64, cy as f64))
            .unwrap_or((320.0, 220.0));
        let work_area = self.cursor_work_area_dip();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let prepared = {
            let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = m
                .entries
                .iter()
                .find(|e| e.is_enabled() && entry_id(e) == ext_id)
            else {
                return false;
            };
            let Some(ext) = entry.extension.as_ref() else {
                return false;
            };
            let Some(cmd) = ext.commands.iter().find(|c| c.id == command_id) else {
                return false;
            };
            if !allow_disabled_command
                && !m
                    .prefs
                    .is_command_enabled(ext_id, command_id, cmd.default_enabled)
            {
                return false;
            }
            let Some(script_source) = find_module_script_source(&ext.actions) else {
                return false;
            };
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            let effective_target =
                if target_hwnd != 0 && !win::is_current_process_window(win::to_hwnd(target_hwnd)) {
                    target_hwnd
                } else if m.last_source != 0
                    && !win::is_current_process_window(win::to_hwnd(m.last_source))
                {
                    m.last_source
                } else {
                    0
                };
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            let effective_target = if target_hwnd != 0 {
                target_hwnd
            } else {
                m.last_source
            };
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            let (process, policy) = if effective_target != 0 {
                let snap = win::window_snapshot(win::to_hwnd(effective_target), None);
                let policy = m.compiled_rules.action_policy_for_window(&snap);
                (snap.process, policy)
            } else {
                (
                    String::new(),
                    mioclip_core::manifest::ProcessActionPolicy::default(),
                )
            };
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            let (process, policy) = (
                String::new(),
                mioclip_core::manifest::ProcessActionPolicy::default(),
            );
            let stored = m.prefs.merged_extension_options_for(ext_id);
            let options = catalog::resolve_extension_options(ext, stored.as_ref());
            let boolean_options = catalog::resolve_boolean_options(ext);
            let number_options = catalog::resolve_number_options(ext);
            let secret_options = catalog::resolve_secret_options(ext);
            let base_dir = (!entry.path.as_os_str().is_empty()).then(|| entry.path.clone());
            m.stats
                .record_extension(ext_id, crate::backend::stats::LocalNow::now());
            m.next_bubble_id = m.next_bubble_id.wrapping_add(1).max(1);
            let bid = m.next_bubble_id;
            m.next_exec_id = m.next_exec_id.wrapping_add(1).max(1);
            let exec_id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
            let ctx = action_runner::UiExecContext {
                extension_id: ext_id.to_owned(),
                base_dir,
                script_source,
                is_module: true,
                options,
                boolean_options,
                number_options,
                secret_options,
                item: None,
                full_text: String::new(),
                matched: String::new(),
                can_paste: true,
                can_cut: false,
                process,
                policy,
                target_hwnd: effective_target,
                command_id: Some(command_id.to_owned()),
            };
            tracing::debug!(
                ext = %ext_id,
                command_id = %command_id,
                target_hwnd = effective_target,
                process = %ctx.process,
                paste_shortcut = ?ctx.policy.paste_shortcut,
                "running extension command"
            );
            m.ui_contexts.push((bid, ctx.clone()));
            m.detached_bubble_ids.insert(bid);
            m.ui_cancels.insert(bid, Arc::clone(&cancel));
            (bid, exec_id, ctx, effective_target, command_id.to_owned())
        };
        let (bubble_id, exec_id, ctx, effective_target, cmd_id) = prepared;
        let item_owned = item_id.map(str::to_owned);
        let anchor: PopupAnchor = (x, y, "below", effective_target, work_area);
        let _ = std::thread::Builder::new()
            .name("mioclip-ext-cmd".into())
            .spawn(move || {
                CHILD_INVOKE_FLAG.with(|f| f.set(false));
                let show_delivered_live = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let ui_delivered_live = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let emitted_card = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let pill_loading = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let show_live_flag = Arc::clone(&show_delivered_live);
                let show_fb_flag = Arc::clone(&show_delivered_live);
                let ui_live_flag = Arc::clone(&ui_delivered_live);
                let ui_fb_flag = Arc::clone(&ui_delivered_live);
                let emitted_card_live = Arc::clone(&emitted_card);
                let emitted_fb = Arc::clone(&emitted_card);
                let pill_loading_show = Arc::clone(&pill_loading);
                let pill_loading_card = Arc::clone(&pill_loading);
                let pill_loading_fb = Arc::clone(&pill_loading);
                let c_fb = Arc::clone(&cancel);
                let c_live = Arc::clone(&cancel);
                let c_card = Arc::clone(&cancel);
                let live_cb: mioclip_exec::LiveShowCallback =
                    Arc::new(move |text, pastable, large, preview, window| {
                        if deliver_feedback_with_bubble(
                            Some(anchor),
                            None,
                            0,
                            bubble_id,
                            &c_live,
                            action_runner::ActionFeedback::Result {
                                text,
                                pastable,
                                large,
                                preview,
                                window,
                            },
                        ) {
                            show_live_flag.store(true, Ordering::Release);
                            pill_loading_show.store(false, Ordering::Release);
                        }
                    });
                let seq_card = std::sync::atomic::AtomicU64::new(1);
                let live_card_cb: mioclip_exec::LiveUiCallback = Arc::new(move |upd, ign| {
                    let seq = seq_card.fetch_add(1, Ordering::AcqRel);
                    match upd {
                        mioclip_exec::ui::UiUpdate::Replace { doc }
                            if !ui_live_flag.load(Ordering::Acquire) =>
                        {
                            if deliver_feedback_with_bubble(
                                Some(anchor),
                                None,
                                0,
                                bubble_id,
                                &c_card,
                                action_runner::ActionFeedback::Ui { doc },
                            ) {
                                ui_live_flag.store(true, Ordering::Release);
                                emitted_card_live.store(true, Ordering::Release);
                                pill_loading_card.store(false, Ordering::Release);
                            }
                        }
                        mioclip_exec::ui::UiUpdate::Batch { ops, .. }
                            if !ui_live_flag.load(Ordering::Acquire) && ops.len() == 1 =>
                        {
                            match &ops[0] {
                                mioclip_exec::ui::UiOp::Toast {
                                    message,
                                    tone,
                                    duration_ms,
                                } => {
                                    let trimmed = message.trim().to_owned();
                                    let is_loading = is_loading_toast_tone(tone.as_deref());
                                    if !trimmed.is_empty() {
                                        pill_loading_card.store(is_loading, Ordering::Release);
                                        emit_standalone_pill(
                                            trimmed,
                                            is_loading,
                                            *duration_ms,
                                            anchor,
                                            &c_card,
                                        );
                                    }
                                }
                                mioclip_exec::ui::UiOp::Close => {
                                    if pill_loading_card.swap(false, Ordering::AcqRel) {
                                        clear_standalone_loading_pill(&c_card);
                                    }
                                }
                                _ => {
                                    let env = mioclip_exec::ui::UiEnvelope {
                                        window_id: mioclip_exec::ui::WindowId(bubble_id),
                                        view_id: mioclip_exec::ui::ViewId(1),
                                        generation: 1,
                                        execution_id: exec_id,
                                        sequence: seq,
                                        update: mioclip_exec::ui::UiUpdate::Batch {
                                            ops,
                                            mode: mioclip_exec::ui::BatchMode::Atomic,
                                        },
                                        single_entry_ignore_missing: ign,
                                    };
                                    let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                                }
                            }
                        }
                        other => {
                            let env = mioclip_exec::ui::UiEnvelope {
                                window_id: mioclip_exec::ui::WindowId(bubble_id),
                                view_id: mioclip_exec::ui::ViewId(1),
                                generation: 1,
                                execution_id: exec_id,
                                sequence: seq,
                                update: other,
                                single_entry_ignore_missing: ign,
                            };
                            let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                        }
                    }
                });
                mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                    mioclip_exec::host_bridge::with_invoke_depth(invoke_depth, || {
                        mioclip_exec::with_live_show(live_cb, || {
                            mioclip_exec::with_live_ui(live_card_cb, || {
                                action_runner::run_module_command_with_callbacks(
                                    &ctx,
                                    &cmd_id,
                                    item_owned.as_deref(),
                                    move |fb| {
                                        let is_ui =
                                            matches!(fb, action_runner::ActionFeedback::Ui { .. });
                                        let is_result = matches!(
                                            fb,
                                            action_runner::ActionFeedback::Result { .. }
                                        );
                                        if (is_ui && ui_fb_flag.load(Ordering::Acquire))
                                            || (is_result && show_fb_flag.load(Ordering::Acquire))
                                        {
                                            return;
                                        }
                                        if deliver_feedback_with_bubble(
                                            Some(anchor),
                                            None,
                                            0,
                                            bubble_id,
                                            &c_fb,
                                            fb,
                                        ) {
                                            pill_loading_fb.store(false, Ordering::Release);
                                            if is_ui {
                                                emitted_fb.store(true, Ordering::Release);
                                            }
                                        }
                                    },
                                );
                            });
                        });
                    });
                });
                let handed_off = CHILD_INVOKE_FLAG.with(|f| f.get());
                let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
                if m.ui_cancels
                    .get(&bubble_id)
                    .is_some_and(|cur| Arc::ptr_eq(cur, &cancel))
                {
                    m.ui_cancels.remove(&bubble_id);
                }
                if m.active_cancel
                    .as_ref()
                    .is_some_and(|cur| Arc::ptr_eq(cur, &cancel))
                {
                    m.active_cancel = None;
                }
                if pill_loading.swap(false, Ordering::AcqRel)
                    && !cancel.load(Ordering::Acquire)
                    && !handed_off
                    && m.event.is_empty()
                {
                    m.event = "hide".into();
                    EVENT_WAITER.notify();
                }
                if !emitted_card.load(Ordering::Acquire)
                    && !ui_delivered_live.load(Ordering::Acquire)
                {
                    m.ui_contexts.retain(|(id, _)| *id != bubble_id);
                    m.detached_bubble_ids.remove(&bubble_id);
                }
            });
        true
    }

    fn run_extension_service_with_depth(
        &self,
        ext_id: &str,
        service_name: &str,
        payload: serde_json::Value,
        caller_extension_id: Option<String>,
        target_hwnd: isize,
        invoke_depth: u32,
    ) -> bool {
        ensure_host_bridge_and_events();
        let (x, y) = self
            .cursor_pos_dip()
            .map(|(cx, cy)| (cx as f64, cy as f64))
            .unwrap_or((320.0, 220.0));
        let work_area = self.cursor_work_area_dip();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let prepared = {
            let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = m
                .entries
                .iter()
                .find(|e| e.is_enabled() && entry_id(e) == ext_id)
            else {
                return false;
            };
            let Some(ext) = entry.extension.as_ref() else {
                return false;
            };
            let Some(script_source) = find_module_script_source(&ext.actions) else {
                return false;
            };
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            let effective_target =
                if target_hwnd != 0 && !win::is_current_process_window(win::to_hwnd(target_hwnd)) {
                    target_hwnd
                } else if m.last_source != 0
                    && !win::is_current_process_window(win::to_hwnd(m.last_source))
                {
                    m.last_source
                } else {
                    0
                };
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            let effective_target = if target_hwnd != 0 {
                target_hwnd
            } else {
                m.last_source
            };
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            let (process, policy) = if effective_target != 0 {
                let snap = win::window_snapshot(win::to_hwnd(effective_target), None);
                let policy = m.compiled_rules.action_policy_for_window(&snap);
                (snap.process, policy)
            } else {
                (
                    String::new(),
                    mioclip_core::manifest::ProcessActionPolicy::default(),
                )
            };
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            let (process, policy) = (
                String::new(),
                mioclip_core::manifest::ProcessActionPolicy::default(),
            );
            let stored = m.prefs.merged_extension_options_for(ext_id);
            let options = catalog::resolve_extension_options(ext, stored.as_ref());
            let boolean_options = catalog::resolve_boolean_options(ext);
            let number_options = catalog::resolve_number_options(ext);
            let secret_options = catalog::resolve_secret_options(ext);
            let base_dir = (!entry.path.as_os_str().is_empty()).then(|| entry.path.clone());
            m.stats
                .record_extension(ext_id, crate::backend::stats::LocalNow::now());
            m.next_bubble_id = m.next_bubble_id.wrapping_add(1).max(1);
            let bid = m.next_bubble_id;
            m.next_exec_id = m.next_exec_id.wrapping_add(1).max(1);
            let exec_id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
            let ctx = action_runner::UiExecContext {
                extension_id: ext_id.to_owned(),
                base_dir,
                script_source,
                is_module: true,
                options,
                boolean_options,
                number_options,
                secret_options,
                item: None,
                full_text: String::new(),
                matched: String::new(),
                can_paste: true,
                can_cut: false,
                process,
                policy,
                target_hwnd: effective_target,
                command_id: None,
            };
            m.ui_contexts.push((bid, ctx.clone()));
            m.detached_bubble_ids.insert(bid);
            m.ui_cancels.insert(bid, Arc::clone(&cancel));
            (bid, exec_id, ctx, effective_target, service_name.to_owned())
        };
        let (bubble_id, exec_id, ctx, _effective_target, svc_name) = prepared;
        let anchor: PopupAnchor = (x, y, "below", _effective_target, work_area);
        let _ = std::thread::Builder::new()
            .name("mioclip-ext-svc".into())
            .spawn(move || {
                CHILD_INVOKE_FLAG.with(|f| f.set(false));
                let delivered = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let show_delivered_live = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let ui_delivered_live = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let emitted_card = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let pill_loading = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let d_live = Arc::clone(&delivered);
                let d_card = Arc::clone(&delivered);
                let show_live_flag = Arc::clone(&show_delivered_live);
                let show_fb_flag = Arc::clone(&show_delivered_live);
                let ui_live_flag = Arc::clone(&ui_delivered_live);
                let ui_fb_flag = Arc::clone(&ui_delivered_live);
                let emitted_card_live = Arc::clone(&emitted_card);
                let emitted_fb = Arc::clone(&emitted_card);
                let pill_loading_show = Arc::clone(&pill_loading);
                let pill_loading_card = Arc::clone(&pill_loading);
                let pill_loading_fb = Arc::clone(&pill_loading);
                let c_fb = Arc::clone(&cancel);
                let c_live = Arc::clone(&cancel);
                let c_card = Arc::clone(&cancel);
                let live_cb: mioclip_exec::LiveShowCallback =
                    Arc::new(move |text, pastable, large, preview, window| {
                        if deliver_feedback_with_bubble(
                            Some(anchor),
                            None,
                            0,
                            bubble_id,
                            &c_live,
                            action_runner::ActionFeedback::Result {
                                text,
                                pastable,
                                large,
                                preview,
                                window,
                            },
                        ) {
                            d_live.store(true, Ordering::Release);
                            show_live_flag.store(true, Ordering::Release);
                            pill_loading_show.store(false, Ordering::Release);
                        }
                    });
                let seq_card = std::sync::atomic::AtomicU64::new(1);
                let live_card_cb: mioclip_exec::LiveUiCallback = Arc::new(move |upd, ign| {
                    let seq = seq_card.fetch_add(1, Ordering::AcqRel);
                    match upd {
                        mioclip_exec::ui::UiUpdate::Replace { doc }
                            if !ui_live_flag.load(Ordering::Acquire) =>
                        {
                            if deliver_feedback_with_bubble(
                                Some(anchor),
                                None,
                                0,
                                bubble_id,
                                &c_card,
                                action_runner::ActionFeedback::Ui { doc },
                            ) {
                                d_card.store(true, Ordering::Release);
                                ui_live_flag.store(true, Ordering::Release);
                                emitted_card_live.store(true, Ordering::Release);
                                pill_loading_card.store(false, Ordering::Release);
                            }
                        }
                        mioclip_exec::ui::UiUpdate::Batch { ops, .. }
                            if !ui_live_flag.load(Ordering::Acquire) && ops.len() == 1 =>
                        {
                            match &ops[0] {
                                mioclip_exec::ui::UiOp::Toast {
                                    message,
                                    tone,
                                    duration_ms,
                                } => {
                                    let trimmed = message.trim().to_owned();
                                    let is_loading = is_loading_toast_tone(tone.as_deref());
                                    if !trimmed.is_empty() {
                                        pill_loading_card.store(is_loading, Ordering::Release);
                                        emit_standalone_pill(
                                            trimmed,
                                            is_loading,
                                            *duration_ms,
                                            anchor,
                                            &c_card,
                                        );
                                    }
                                }
                                mioclip_exec::ui::UiOp::Close => {
                                    if pill_loading_card.swap(false, Ordering::AcqRel) {
                                        clear_standalone_loading_pill(&c_card);
                                    }
                                }
                                _ => {
                                    let env = mioclip_exec::ui::UiEnvelope {
                                        window_id: mioclip_exec::ui::WindowId(bubble_id),
                                        view_id: mioclip_exec::ui::ViewId(1),
                                        generation: 1,
                                        execution_id: exec_id,
                                        sequence: seq,
                                        update: mioclip_exec::ui::UiUpdate::Batch {
                                            ops,
                                            mode: mioclip_exec::ui::BatchMode::Atomic,
                                        },
                                        single_entry_ignore_missing: ign,
                                    };
                                    let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                                }
                            }
                        }
                        other => {
                            let env = mioclip_exec::ui::UiEnvelope {
                                window_id: mioclip_exec::ui::WindowId(bubble_id),
                                view_id: mioclip_exec::ui::ViewId(1),
                                generation: 1,
                                execution_id: exec_id,
                                sequence: seq,
                                update: other,
                                single_entry_ignore_missing: ign,
                            };
                            let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                        }
                    }
                });
                let found = mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                    mioclip_exec::host_bridge::with_invoke_depth(invoke_depth, || {
                        mioclip_exec::with_live_show(live_cb, || {
                            mioclip_exec::with_live_ui(live_card_cb, || {
                                action_runner::run_module_service_with_callbacks(
                                    &ctx,
                                    &svc_name,
                                    &payload,
                                    caller_extension_id.as_deref(),
                                    move |fb| {
                                        let is_ui =
                                            matches!(fb, action_runner::ActionFeedback::Ui { .. });
                                        let is_result = matches!(
                                            fb,
                                            action_runner::ActionFeedback::Result { .. }
                                        );
                                        if (is_ui && ui_fb_flag.load(Ordering::Acquire))
                                            || (is_result && show_fb_flag.load(Ordering::Acquire))
                                        {
                                            return;
                                        }
                                        if deliver_feedback_with_bubble(
                                            Some(anchor),
                                            None,
                                            0,
                                            bubble_id,
                                            &c_fb,
                                            fb,
                                        ) {
                                            delivered.store(true, Ordering::Release);
                                            pill_loading_fb.store(false, Ordering::Release);
                                            if is_ui {
                                                emitted_fb.store(true, Ordering::Release);
                                            }
                                        }
                                    },
                                )
                            })
                        })
                    })
                });
                if !found {
                    let msg = format!(
                        "Extension `{}` declared `{}` in Config.yaml but does not implement it",
                        ctx.extension_id, svc_name
                    );
                    tracing::warn!("{msg}");
                    deliver_feedback_with_bubble(
                        Some(anchor),
                        None,
                        0,
                        bubble_id,
                        &cancel,
                        action_runner::ActionFeedback::Error { message: msg },
                    );
                }
                let handed_off = CHILD_INVOKE_FLAG.with(|f| f.get());
                let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
                if m.ui_cancels
                    .get(&bubble_id)
                    .is_some_and(|cur| Arc::ptr_eq(cur, &cancel))
                {
                    m.ui_cancels.remove(&bubble_id);
                }
                if m.active_cancel
                    .as_ref()
                    .is_some_and(|cur| Arc::ptr_eq(cur, &cancel))
                {
                    m.active_cancel = None;
                }
                if pill_loading.swap(false, Ordering::AcqRel)
                    && !cancel.load(Ordering::Acquire)
                    && !handed_off
                    && m.event.is_empty()
                {
                    m.event = "hide".into();
                    EVENT_WAITER.notify();
                }
                if !found
                    || (!emitted_card.load(Ordering::Acquire)
                        && !ui_delivered_live.load(Ordering::Acquire))
                {
                    m.ui_contexts.retain(|(id, _)| *id != bubble_id);
                    m.detached_bubble_ids.remove(&bubble_id);
                }
            });
        true
    }
}

struct LiveHostActionBridge;

impl mioclip_exec::host_bridge::HostActionBridge for LiveHostActionBridge {
    fn write_clipboard_image(&self, path: &std::path::Path) -> bool {
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        if !meta.is_file()
            || meta.len() > mioclip_core::clipboard_monitor::MAX_HISTORY_PNG_BYTES as u64
        {
            return false;
        }
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        let Ok(img) = image::load_from_memory(&bytes) else {
            return false;
        };
        if img.width() > mioclip_core::clipboard_monitor::MAX_HISTORY_IMAGE_DIM
            || img.height() > mioclip_core::clipboard_monitor::MAX_HISTORY_IMAGE_DIM
        {
            return false;
        }
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        let _internal = mioclip_core::clipboard_monitor::begin_internal_write();
        mioclip_core::capture::clipboard::write_image(rgba.as_raw(), w, h, Some(&bytes))
    }

    fn read_clipboard_image(
        &self,
        dest_dir: &std::path::Path,
    ) -> Option<mioclip_exec::ClipboardImageInfo> {
        super::event_bus::save_clipboard_image_to_dir(dest_dir)
    }

    fn show_notification(&self, title: &str, body: &str) -> bool {
        super::notify::show_system_notification(title, body)
    }

    fn focus_and_paste(
        &self,
        target_hwnd: isize,
        shortcut: mioclip_core::manifest::PasteShortcut,
    ) -> bool {
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        if target_hwnd == 0 || win::is_current_process_window(win::to_hwnd(target_hwnd)) {
            return false;
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        if target_hwnd == 0 {
            return false;
        }
        let _ = std::thread::Builder::new()
            .name("mioclip-ext-paste".into())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(30));
                let _ = mioclip_core::clipboard_monitor::focus_window_for_paste(target_hwnd);
                #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
                let fg_matched = {
                    let target = win::to_hwnd(target_hwnd);
                    let fg_matches = || {
                        win::foreground_window().is_some_and(|fg| {
                            #[cfg(windows)]
                            {
                                win::same_root_window(fg, target)
                            }
                            #[cfg(not(windows))]
                            {
                                fg == target
                            }
                        })
                    };
                    let start = std::time::Instant::now();
                    let deadline = start + std::time::Duration::from_millis(200);
                    let mut retried = false;
                    let mut matched = fg_matches();
                    while !matched && std::time::Instant::now() < deadline {
                        if !retried && start.elapsed() >= std::time::Duration::from_millis(60) {
                            retried = true;
                            let _ = mioclip_core::clipboard_monitor::focus_window_for_paste(
                                target_hwnd,
                            );
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                        matched = fg_matches();
                    }
                    matched
                };
                #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
                let fg_matched = false;
                std::thread::sleep(std::time::Duration::from_millis(35));
                mioclip_exec::steps::send_paste(shortcut);
                tracing::debug!(
                    target_hwnd,
                    ?shortcut,
                    fg_matched,
                    "ext focus_and_paste finished"
                );
            });
        true
    }

    fn trigger_actions(&self, text: String, target_hwnd: isize) -> bool {
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        let (bar_source_hwnd, process, cursor) = {
            let fg = win::foreground_window();
            #[allow(clippy::unnecessary_cast)]
            let bar_src = match fg {
                Some(h) if !win::is_current_process_window(h) => h.0 as isize,
                _ => 0,
            };
            let proc_hwnd = if target_hwnd != 0 {
                target_hwnd
            } else {
                bar_src
            };
            let proc_name = if proc_hwnd != 0 {
                win::process_name(win::to_hwnd(proc_hwnd)).unwrap_or_default()
            } else {
                String::new()
            };
            (bar_src, proc_name, win::cursor_pos())
        };
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        let (bar_source_hwnd, process, cursor) = (
            target_hwnd,
            String::new(),
            mioclip_core::Point { x: 0, y: 0 },
        );
        let selection = mioclip_core::Selection {
            text,
            is_editable: false,
            process,
            hwnd: bar_source_hwnd,
            mouse_start: cursor,
            mouse_end: cursor,
            method: mioclip_core::CaptureMethod::Clipboard,
            pos_level: mioclip_core::PosLevel::MouseSingle,
            ..Default::default()
        };
        deliver(Message::Show(Box::new(selection), true));
        true
    }

    fn notify_ui(&self, extension_id: &str, payload: serde_json::Value) -> bool {
        let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
        while m.pending_host_notifies.len() >= 64 {
            m.pending_host_notifies.pop_front();
        }
        m.pending_host_notifies
            .push_back((extension_id.to_owned(), payload));
        EVENT_WAITER.notify();
        true
    }

    fn capture_screen_region(
        &self,
        dest_dir: &std::path::Path,
    ) -> Result<Option<mioclip_exec::ClipboardImageInfo>, String> {
        super::screen_ocr::capture_screen_region(dest_dir)
    }

    fn recognize_ocr(
        &self,
        image_path: &std::path::Path,
        language: Option<&str>,
    ) -> Result<mioclip_exec::OcrResult, String> {
        super::screen_ocr::recognize_ocr(image_path, language)
    }

    fn list_extensions(&self) -> Vec<mioclip_exec::ExtensionSummaryInfo> {
        let m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for entry in &m.entries {
            if !entry.is_enabled() || is_builtin(entry) || is_separator(entry) || is_folder(entry) {
                continue;
            }
            let Some(ext) = entry.extension.as_ref() else {
                continue;
            };
            let id = entry_id(entry);
            let commands = ext
                .commands
                .iter()
                .filter(|c| m.prefs.is_command_enabled(&id, &c.id, c.default_enabled))
                .map(|c| mioclip_exec::ExtensionCommandInfo {
                    id: c.id.clone(),
                    title: c.title.clone(),
                    icon: c.icon.clone(),
                })
                .collect();
            let has_actions = !ext.actions.is_empty();
            out.push(mioclip_exec::ExtensionSummaryInfo {
                id,
                name: entry.name.clone(),
                version: ext.version.clone(),
                icon: ext.icon.clone(),
                has_actions,
                provides: ext.provides.clone(),
                commands,
            });
        }
        out
    }

    fn invoke_extension(
        &self,
        req: mioclip_exec::InvokeExtensionRequest,
    ) -> mioclip_exec::InvokeExtensionResult {
        use mioclip_exec::InvokeExtensionResult;

        let depth = mioclip_exec::host_bridge::current_invoke_depth();
        if depth >= mioclip_exec::MAX_EXTENSION_INVOKE_DEPTH {
            return InvokeExtensionResult::err(
                "depth_limit",
                Some("maximum cross-extension invoke depth exceeded".into()),
            );
        }

        let target_id = req.extension_id.trim().to_owned();
        if target_id.is_empty() {
            return InvokeExtensionResult::err("invalid_extension_id", None);
        }

        let next_depth = depth + 1;

        // Snapshot extension state and decide service vs command vs action dispatch.
        enum DispatchPlan {
            Service {
                service_name: String,
                payload: serde_json::Value,
            },
            Command(String),
            Module {
                target: Box<ModuleLiveTarget>,
                full_text: String,
                matched: String,
                process: String,
                policy: mioclip_core::manifest::ProcessActionPolicy,
                anchor: PopupAnchor,
            },
            Job {
                job: Job,
                anchor: PopupAnchor,
            },
            Fail(&'static str),
        }

        let (cursor_x, cursor_y) = LiveBackend
            .cursor_pos_dip()
            .map(|(cx, cy)| (cx as f64, cy as f64))
            .unwrap_or((320.0, 220.0));
        let work_area = LiveBackend.cursor_work_area_dip();

        let plan = {
            let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = m.entries.iter().find(|e| entry_id(e) == target_id) else {
                return InvokeExtensionResult::err("not_installed", None);
            };
            if !entry.is_enabled() {
                return InvokeExtensionResult::err("disabled", None);
            }
            let Some(ext) = entry.extension.as_ref() else {
                return InvokeExtensionResult::err("invalid_extension", None);
            };

            let explicit_service = req
                .service
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase);
            let explicit_cmd = req
                .command_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let classic_service_text = if let Some(svc) = explicit_service.as_deref() {
                if !ext.provides.iter().any(|p| p.eq_ignore_ascii_case(svc)) {
                    return InvokeExtensionResult::err("service_not_found", None);
                }
                if find_module_script_source(&ext.actions).is_some() {
                    None
                } else {
                    let fb_text = req
                        .payload
                        .as_ref()
                        .and_then(|p| p.get("text"))
                        .and_then(|v| v.as_str())
                        .map(str::to_owned)
                        .or_else(|| req.text.clone());
                    if fb_text.is_none() {
                        return InvokeExtensionResult::err("service_not_found", None);
                    }
                    fb_text
                }
            } else {
                None
            };

            if let Some(svc) = explicit_service
                && classic_service_text.is_none()
            {
                DispatchPlan::Service {
                    service_name: svc,
                    payload: req.payload.clone().unwrap_or(serde_json::Value::Null),
                }
            } else if classic_service_text.is_none()
                && let Some(cmd_id) = explicit_cmd
            {
                if ext
                    .commands
                    .iter()
                    .find(|c| c.id == cmd_id)
                    .is_some_and(|c| {
                        m.prefs
                            .is_command_enabled(&target_id, cmd_id, c.default_enabled)
                    })
                {
                    DispatchPlan::Command(cmd_id.to_owned())
                } else {
                    DispatchPlan::Fail("command_not_found")
                }
            } else if classic_service_text.is_none() && req.text.is_none() {
                if let Some(cmd) = ext.commands.iter().find(|c| {
                    m.prefs
                        .is_command_enabled(&target_id, &c.id, c.default_enabled)
                }) {
                    DispatchPlan::Command(cmd.id.clone())
                } else {
                    DispatchPlan::Fail("command_not_found")
                }
            } else {
                let text = classic_service_text
                    .or_else(|| req.text.clone())
                    .unwrap_or_default();
                let effective_target = if req.target_hwnd != 0 {
                    req.target_hwnd
                } else {
                    m.last_source
                };
                #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
                let (process, policy) = if effective_target != 0 {
                    let snap = win::window_snapshot(win::to_hwnd(effective_target), None);
                    let pol = m.compiled_rules.action_policy_for_window(&snap);
                    (snap.process, pol)
                } else {
                    (
                        String::new(),
                        mioclip_core::manifest::ProcessActionPolicy::default(),
                    )
                };
                #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
                let (process, policy) = (
                    String::new(),
                    mioclip_core::manifest::ProcessActionPolicy::default(),
                );
                let selection = mioclip_core::Selection {
                    text: text.clone(),
                    is_editable: false,
                    process: process.clone(),
                    hwnd: effective_target,
                    method: mioclip_core::CaptureMethod::Clipboard,
                    pos_level: mioclip_core::PosLevel::MouseSingle,
                    ..Default::default()
                };
                fn collect_offers_for_extension(
                    offers: &[Offer],
                    target_id: &str,
                    out: &mut Vec<Offer>,
                ) {
                    for offer in offers {
                        if offer.extension_id == target_id {
                            out.push(offer.clone());
                        }
                        if let Some(children) = offer.folder_children.as_deref() {
                            collect_offers_for_extension(children, target_id, out);
                        }
                    }
                }
                let mut ext_offers: Vec<Offer> = Vec::new();
                collect_offers_for_extension(&m.actions, &target_id, &mut ext_offers);
                let matched_buttons = catalog::match_actions(&selection, &ext_offers, &m.options);
                let want_action = req
                    .action_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let picked = matched_buttons.into_iter().flatten().find(|btn| {
                    let Some(want) = want_action else {
                        return true;
                    };
                    match &btn.target {
                        LiveAction::ModuleAction(mt) => {
                            mt.has_primary && mt.title.eq_ignore_ascii_case(want)
                        }
                        LiveAction::Top(idx) => ext_offers
                            .get(*idx)
                            .is_some_and(|o| o.action.title.eq_ignore_ascii_case(want)),
                        LiveAction::Inline(o) => o.action.title.eq_ignore_ascii_case(want),
                        _ => false,
                    }
                });
                let anchor: PopupAnchor =
                    (cursor_x, cursor_y, "below", effective_target, work_area);
                match picked {
                    Some(btn) => {
                        m.stats
                            .record_extension(&target_id, crate::backend::stats::LocalNow::now());
                        match btn.target {
                            LiveAction::ModuleAction(mt) => DispatchPlan::Module {
                                target: mt,
                                full_text: btn.full_text,
                                matched: btn.text,
                                process,
                                policy,
                                anchor,
                            },
                            LiveAction::Top(idx) => DispatchPlan::Job {
                                job: Job {
                                    actions: Arc::new(ext_offers),
                                    inline_offer: None,
                                    options: Arc::clone(&m.options),
                                    index: idx,
                                    text: btn.text,
                                    full_text: btn.full_text,
                                    html: btn.html,
                                    deferred: None,
                                    process,
                                    can_paste: btn.can_paste,
                                    can_cut: btn.can_cut,
                                    policy,
                                },
                                anchor,
                            },
                            LiveAction::Inline(offer) => DispatchPlan::Job {
                                job: Job {
                                    actions: Arc::new(ext_offers),
                                    inline_offer: Some(offer),
                                    options: Arc::clone(&m.options),
                                    index: 0,
                                    text: btn.text,
                                    full_text: btn.full_text,
                                    html: btn.html,
                                    deferred: None,
                                    process,
                                    can_paste: btn.can_paste,
                                    can_cut: btn.can_cut,
                                    policy,
                                },
                                anchor,
                            },
                            _ => DispatchPlan::Fail("no_matching_action"),
                        }
                    }
                    None => DispatchPlan::Fail("no_matching_action"),
                }
            }
        };

        match plan {
            DispatchPlan::Service {
                service_name,
                payload,
            } => {
                let ok = LiveBackend.run_extension_service_with_depth(
                    &target_id,
                    &service_name,
                    payload,
                    req.caller_extension_id.clone(),
                    req.target_hwnd,
                    next_depth,
                );
                if ok {
                    CHILD_INVOKE_FLAG.with(|f| f.set(true));
                    InvokeExtensionResult::ok_void()
                } else {
                    InvokeExtensionResult::err("service_not_found", None)
                }
            }
            DispatchPlan::Command(cmd_id) => {
                let ok = LiveBackend.run_extension_command_with_depth(
                    &target_id,
                    &cmd_id,
                    None,
                    req.target_hwnd,
                    next_depth,
                    false,
                );
                if ok {
                    CHILD_INVOKE_FLAG.with(|f| f.set(true));
                    InvokeExtensionResult::ok_void()
                } else {
                    InvokeExtensionResult::err("command_failed", None)
                }
            }
            DispatchPlan::Module {
                target,
                full_text,
                matched,
                process,
                policy,
                anchor,
            } => {
                let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let (bubble_id, exec_id) = {
                    let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
                    m.next_bubble_id = m.next_bubble_id.wrapping_add(1).max(1);
                    let bid = m.next_bubble_id;
                    let eid = mioclip_exec::ui::ExecutionId(m.next_exec_id);
                    m.next_exec_id = m.next_exec_id.saturating_add(1);
                    let ctx = action_runner::UiExecContext {
                        extension_id: target.extension_id.clone(),
                        base_dir: target.base.clone(),
                        script_source: target.source.clone(),
                        is_module: true,
                        options: Arc::clone(&target.offer.options),
                        boolean_options: Arc::clone(&target.offer.boolean_options),
                        number_options: Arc::clone(&target.offer.number_options),
                        secret_options: Arc::clone(&target.offer.secret_options),
                        item: target.offer.item.as_deref().cloned(),
                        full_text: full_text.clone(),
                        matched: matched.clone(),
                        can_paste: true,
                        can_cut: false,
                        process: process.clone(),
                        policy,
                        target_hwnd: anchor.3,
                        command_id: None,
                    };
                    m.ui_contexts.push((bid, ctx));
                    m.detached_bubble_ids.insert(bid);
                    m.ui_cancels.insert(bid, Arc::clone(&cancel));
                    (bid, eid)
                };
                let _ = std::thread::Builder::new()
                    .name("mioclip-ext-invoke".into())
                    .spawn(move || {
                        let delivered = Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let d_fb = Arc::clone(&delivered);
                        let d_live = Arc::clone(&delivered);
                        let d_card = Arc::clone(&delivered);
                        let c_fb = Arc::clone(&cancel);
                        let c_live = Arc::clone(&cancel);
                        let c_card = Arc::clone(&cancel);
                        let live_cb: mioclip_exec::LiveShowCallback =
                            Arc::new(move |text, pastable, large, preview, window| {
                                if deliver_feedback_with_bubble(
                                    Some(anchor),
                                    None,
                                    0,
                                    bubble_id,
                                    &c_live,
                                    action_runner::ActionFeedback::Result {
                                        text,
                                        pastable,
                                        large,
                                        preview,
                                        window,
                                    },
                                ) {
                                    d_live.store(true, Ordering::Release);
                                }
                            });
                        let seq_card = std::sync::atomic::AtomicU64::new(1);
                        let live_card_cb: mioclip_exec::LiveUiCallback =
                            Arc::new(move |upd, ign| {
                                let seq = seq_card.fetch_add(1, Ordering::AcqRel);
                                match upd {
                                    mioclip_exec::ui::UiUpdate::Replace { doc }
                                        if !d_card.load(Ordering::Acquire) =>
                                    {
                                        if deliver_feedback_with_bubble(
                                            Some(anchor),
                                            None,
                                            0,
                                            bubble_id,
                                            &c_card,
                                            action_runner::ActionFeedback::Ui { doc },
                                        ) {
                                            d_card.store(true, Ordering::Release);
                                        }
                                    }
                                    other => {
                                        let env = mioclip_exec::ui::UiEnvelope {
                                            window_id: mioclip_exec::ui::WindowId(bubble_id),
                                            view_id: mioclip_exec::ui::ViewId(1),
                                            generation: 1,
                                            execution_id: exec_id,
                                            sequence: seq,
                                            update: other,
                                            single_entry_ignore_missing: ign,
                                        };
                                        let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                                    }
                                }
                            });
                        mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                            mioclip_exec::host_bridge::with_invoke_depth(next_depth, || {
                                mioclip_exec::with_live_show(live_cb, || {
                                    mioclip_exec::with_live_ui(live_card_cb, || {
                                        action_runner::run_module_action_with_callbacks(
                                            &target,
                                            &full_text,
                                            &matched,
                                            None,
                                            true,
                                            false,
                                            &process,
                                            policy,
                                            mioclip_ext::keycombo::Modifiers::default(),
                                            move |fb| {
                                                if deliver_feedback_with_bubble(
                                                    Some(anchor),
                                                    None,
                                                    0,
                                                    bubble_id,
                                                    &c_fb,
                                                    fb,
                                                ) {
                                                    d_fb.store(true, Ordering::Release);
                                                }
                                            },
                                        );
                                    });
                                });
                            });
                        });
                        let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
                        if m.ui_cancels
                            .get(&bubble_id)
                            .is_some_and(|cur| Arc::ptr_eq(cur, &cancel))
                        {
                            m.ui_cancels.remove(&bubble_id);
                        }
                        if !delivered.load(Ordering::Acquire) {
                            m.ui_contexts.retain(|(id, _)| *id != bubble_id);
                            m.detached_bubble_ids.remove(&bubble_id);
                        }
                    });
                CHILD_INVOKE_FLAG.with(|f| f.set(true));
                InvokeExtensionResult::ok_void()
            }
            DispatchPlan::Job { job, anchor } => {
                let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let (bubble_id, exec_id) = {
                    let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
                    m.next_bubble_id = m.next_bubble_id.wrapping_add(1).max(1);
                    let bid = m.next_bubble_id;
                    let eid = mioclip_exec::ui::ExecutionId(m.next_exec_id);
                    m.next_exec_id = m.next_exec_id.saturating_add(1);
                    let maybe_ctx = job
                        .active_offer()
                        .and_then(|offer| match &offer.action.kind {
                            mioclip_ext::runtime::CompiledKind::JavaScript { source } => {
                                let opts = if !offer.options.is_empty() {
                                    Arc::clone(&offer.options)
                                } else {
                                    Arc::clone(&job.options)
                                };
                                Some(action_runner::UiExecContext {
                                    extension_id: offer.extension_id.clone(),
                                    base_dir: offer.action.base.clone(),
                                    script_source: source.clone(),
                                    is_module: false,
                                    options: opts,
                                    boolean_options: Arc::clone(&offer.boolean_options),
                                    number_options: Arc::clone(&offer.number_options),
                                    secret_options: Arc::clone(&offer.secret_options),
                                    item: offer.item.as_deref().cloned(),
                                    full_text: job.full_text.clone(),
                                    matched: job.text.clone(),
                                    can_paste: job.can_paste,
                                    can_cut: job.can_cut,
                                    process: job.process.clone(),
                                    policy: job.policy,
                                    target_hwnd: anchor.3,
                                    command_id: None,
                                })
                            }
                            mioclip_ext::runtime::CompiledKind::Module { source } => {
                                Some(action_runner::UiExecContext {
                                    extension_id: offer.extension_id.clone(),
                                    base_dir: offer.action.base.clone(),
                                    script_source: source.clone(),
                                    is_module: true,
                                    options: Arc::clone(&offer.options),
                                    boolean_options: Arc::clone(&offer.boolean_options),
                                    number_options: Arc::clone(&offer.number_options),
                                    secret_options: Arc::clone(&offer.secret_options),
                                    item: offer.item.as_deref().cloned(),
                                    full_text: job.full_text.clone(),
                                    matched: job.text.clone(),
                                    can_paste: job.can_paste,
                                    can_cut: job.can_cut,
                                    process: job.process.clone(),
                                    policy: job.policy,
                                    target_hwnd: anchor.3,
                                    command_id: None,
                                })
                            }
                            _ => None,
                        });
                    if let Some(ctx) = maybe_ctx {
                        m.ui_contexts.push((bid, ctx));
                    }
                    m.detached_bubble_ids.insert(bid);
                    m.ui_cancels.insert(bid, Arc::clone(&cancel));
                    (bid, eid)
                };
                let _ = std::thread::Builder::new()
                    .name("mioclip-ext-invoke".into())
                    .spawn(move || {
                        let delivered = Arc::new(std::sync::atomic::AtomicBool::new(false));
                        let d_fb = Arc::clone(&delivered);
                        let d_live = Arc::clone(&delivered);
                        let d_card = Arc::clone(&delivered);
                        let c_fb = Arc::clone(&cancel);
                        let c_live = Arc::clone(&cancel);
                        let c_card = Arc::clone(&cancel);
                        let live_cb: mioclip_exec::LiveShowCallback =
                            Arc::new(move |text, pastable, large, preview, window| {
                                if deliver_feedback_with_bubble(
                                    Some(anchor),
                                    None,
                                    0,
                                    bubble_id,
                                    &c_live,
                                    action_runner::ActionFeedback::Result {
                                        text,
                                        pastable,
                                        large,
                                        preview,
                                        window,
                                    },
                                ) {
                                    d_live.store(true, Ordering::Release);
                                }
                            });
                        let seq_card = std::sync::atomic::AtomicU64::new(1);
                        let live_card_cb: mioclip_exec::LiveUiCallback =
                            Arc::new(move |upd, ign| {
                                let seq = seq_card.fetch_add(1, Ordering::AcqRel);
                                match upd {
                                    mioclip_exec::ui::UiUpdate::Replace { doc }
                                        if !d_card.load(Ordering::Acquire) =>
                                    {
                                        if deliver_feedback_with_bubble(
                                            Some(anchor),
                                            None,
                                            0,
                                            bubble_id,
                                            &c_card,
                                            action_runner::ActionFeedback::Ui { doc },
                                        ) {
                                            d_card.store(true, Ordering::Release);
                                        }
                                    }
                                    other => {
                                        let env = mioclip_exec::ui::UiEnvelope {
                                            window_id: mioclip_exec::ui::WindowId(bubble_id),
                                            view_id: mioclip_exec::ui::ViewId(1),
                                            generation: 1,
                                            execution_id: exec_id,
                                            sequence: seq,
                                            update: other,
                                            single_entry_ignore_missing: ign,
                                        };
                                        let _ = deliver_ui_envelope(bubble_id, env, &c_card);
                                    }
                                }
                            });
                        mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                            mioclip_exec::host_bridge::with_invoke_depth(next_depth, || {
                                mioclip_exec::with_live_show(live_cb, || {
                                    mioclip_exec::with_live_ui(live_card_cb, || {
                                        action_runner::run_job_with_callbacks(
                                            job,
                                            mioclip_ext::keycombo::Modifiers::default(),
                                            |_| {},
                                            move |fb| {
                                                if deliver_feedback_with_bubble(
                                                    Some(anchor),
                                                    None,
                                                    0,
                                                    bubble_id,
                                                    &c_fb,
                                                    fb,
                                                ) {
                                                    d_fb.store(true, Ordering::Release);
                                                }
                                            },
                                        );
                                    });
                                });
                            });
                        });
                        let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
                        if m.ui_cancels
                            .get(&bubble_id)
                            .is_some_and(|cur| Arc::ptr_eq(cur, &cancel))
                        {
                            m.ui_cancels.remove(&bubble_id);
                        }
                        if !delivered.load(Ordering::Acquire) {
                            m.ui_contexts.retain(|(id, _)| *id != bubble_id);
                            m.detached_bubble_ids.remove(&bubble_id);
                        }
                    });
                CHILD_INVOKE_FLAG.with(|f| f.set(true));
                InvokeExtensionResult::ok_void()
            }
            DispatchPlan::Fail(reason) => InvokeExtensionResult::err(reason, None),
        }
    }

    fn call_extension(
        &self,
        req: mioclip_exec::InvokeExtensionRequest,
    ) -> mioclip_exec::InvokeExtensionResult {
        use mioclip_exec::InvokeExtensionResult;

        ensure_host_bridge_and_events();
        let depth = mioclip_exec::host_bridge::current_invoke_depth();
        if depth >= mioclip_exec::MAX_EXTENSION_INVOKE_DEPTH {
            return InvokeExtensionResult::err(
                "depth_limit",
                Some("maximum cross-extension invoke depth exceeded".into()),
            );
        }
        let target_id = req.extension_id.trim().to_owned();
        if target_id.is_empty() {
            return InvokeExtensionResult::err("invalid_extension_id", None);
        }
        let Some(svc_name) = req
            .service
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
        else {
            return InvokeExtensionResult::err("invalid_service", None);
        };
        let payload = req.payload.clone().unwrap_or(serde_json::Value::Null);
        let next_depth = depth + 1;

        enum CallPlan {
            Module(Box<action_runner::UiExecContext>),
            Classic {
                offer: Box<Offer>,
                full_text: String,
                matched: String,
                process: String,
                policy: mioclip_core::manifest::ProcessActionPolicy,
            },
        }

        let plan = {
            let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = m.entries.iter().find(|e| entry_id(e) == target_id) else {
                return InvokeExtensionResult::err("not_installed", None);
            };
            if !entry.is_enabled() {
                return InvokeExtensionResult::err("disabled", None);
            }
            let Some(ext) = entry.extension.as_ref() else {
                return InvokeExtensionResult::err("invalid_extension", None);
            };
            if !ext
                .provides
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&svc_name))
            {
                return InvokeExtensionResult::err("service_not_found", None);
            }

            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            let effective_target = if req.target_hwnd != 0
                && !win::is_current_process_window(win::to_hwnd(req.target_hwnd))
            {
                req.target_hwnd
            } else if m.last_source != 0
                && !win::is_current_process_window(win::to_hwnd(m.last_source))
            {
                m.last_source
            } else {
                0
            };
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            let effective_target = if req.target_hwnd != 0 {
                req.target_hwnd
            } else {
                m.last_source
            };
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            let (process, policy) = if effective_target != 0 {
                let snap = win::window_snapshot(win::to_hwnd(effective_target), None);
                let pol = m.compiled_rules.action_policy_for_window(&snap);
                (snap.process, pol)
            } else {
                (
                    String::new(),
                    mioclip_core::manifest::ProcessActionPolicy::default(),
                )
            };
            #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
            let (process, policy) = (
                String::new(),
                mioclip_core::manifest::ProcessActionPolicy::default(),
            );

            if let Some(script_source) = find_module_script_source(&ext.actions) {
                let stored = m.prefs.merged_extension_options_for(&target_id);
                let options = catalog::resolve_extension_options(ext, stored.as_ref());
                let boolean_options = catalog::resolve_boolean_options(ext);
                let number_options = catalog::resolve_number_options(ext);
                let secret_options = catalog::resolve_secret_options(ext);
                let base_dir = (!entry.path.as_os_str().is_empty()).then(|| entry.path.clone());
                m.stats
                    .record_extension(&target_id, crate::backend::stats::LocalNow::now());
                CallPlan::Module(Box::new(action_runner::UiExecContext {
                    extension_id: target_id.clone(),
                    base_dir,
                    script_source,
                    is_module: true,
                    options,
                    boolean_options,
                    number_options,
                    secret_options,
                    item: None,
                    full_text: String::new(),
                    matched: String::new(),
                    can_paste: true,
                    can_cut: false,
                    process,
                    policy,
                    target_hwnd: effective_target,
                    command_id: None,
                }))
            } else {
                let Some(text) = payload
                    .get("text")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
                    .or_else(|| req.text.clone())
                else {
                    return InvokeExtensionResult::err("service_not_found", None);
                };
                let selection = mioclip_core::Selection {
                    text: text.clone(),
                    is_editable: false,
                    process: process.clone(),
                    hwnd: effective_target,
                    method: mioclip_core::CaptureMethod::Clipboard,
                    pos_level: mioclip_core::PosLevel::MouseSingle,
                    ..Default::default()
                };
                fn collect_offers_for_ext(offers: &[Offer], target_id: &str, out: &mut Vec<Offer>) {
                    for offer in offers {
                        if offer.extension_id == target_id {
                            out.push(offer.clone());
                        }
                        if let Some(children) = offer.folder_children.as_deref() {
                            collect_offers_for_ext(children, target_id, out);
                        }
                    }
                }
                let mut ext_offers: Vec<Offer> = Vec::new();
                collect_offers_for_ext(&m.actions, &target_id, &mut ext_offers);
                let matched = catalog::match_actions(&selection, &ext_offers, &m.options);
                let picked = matched
                    .into_iter()
                    .flatten()
                    .find_map(|btn| match btn.target {
                        LiveAction::Top(idx) => ext_offers.get(idx).cloned().map(|o| (o, btn)),
                        LiveAction::Inline(ref o) => Some((o.as_ref().clone(), btn)),
                        _ => None,
                    });
                let Some((offer, btn)) = picked else {
                    return InvokeExtensionResult::err("no_matching_action", None);
                };
                m.stats
                    .record_extension(&target_id, crate::backend::stats::LocalNow::now());
                CallPlan::Classic {
                    offer: Box::new(offer),
                    full_text: btn.full_text,
                    matched: btn.text,
                    process,
                    policy,
                }
            }
        };

        match plan {
            CallPlan::Module(ctx) => {
                mioclip_exec::host_bridge::with_invoke_depth(next_depth, || {
                    action_runner::call_module_service(
                        &ctx,
                        &svc_name,
                        &payload,
                        req.caller_extension_id.as_deref(),
                    )
                })
            }
            CallPlan::Classic {
                offer,
                full_text,
                matched,
                process,
                policy,
            } => {
                let app_name = process.strip_suffix(".exe").unwrap_or(&process);
                let invocation = mioclip_exec::Invocation {
                    full_text: &full_text,
                    matched: &matched,
                    html: None,
                    markdown: None,
                    options: &offer.options,
                    boolean_options: Some(&offer.boolean_options),
                    number_options: Some(&offer.number_options),
                    item: offer.item.as_deref(),
                    modifiers: mioclip_ext::Modifiers::default(),
                    can_paste: false,
                    can_cut: false,
                    app_name,
                    process: &process,
                    copy_shortcut: policy.copy_shortcut,
                    paste_shortcut: policy.paste_shortcut,
                    paste_settle_ms: policy.paste_settle_ms,
                };
                let res = mioclip_exec::with_extension_scope_full(
                    mioclip_runtime::settings::storage_dir(),
                    mioclip_runtime::settings::sync_storage_dir(),
                    mioclip_runtime::settings::secret_storage_dir(),
                    mioclip_runtime::settings::extension_data_dir(),
                    offer.extension_id.clone(),
                    || {
                        mioclip_exec::host_bridge::with_invoke_depth(next_depth, || {
                            mioclip_exec::run(&offer.action, &invocation)
                        })
                    },
                );
                match res {
                    Ok(mioclip_exec::Effect::ShowResult { text, .. }) => {
                        InvokeExtensionResult::ok_data(Some(serde_json::Value::String(text)))
                    }
                    Ok(mioclip_exec::Effect::ShowStatus { ok: false }) => {
                        InvokeExtensionResult::err("execution_error", None)
                    }
                    Ok(_) => InvokeExtensionResult::ok_void(),
                    Err(mioclip_exec::ExecError::Cancelled) => {
                        InvokeExtensionResult::err("cancelled", Some("cancelled".into()))
                    }
                    Err(e) => InvokeExtensionResult::err("execution_error", Some(e.to_string())),
                }
            }
        }
    }

    fn resolve_mirror_urls(&self, url: &str) -> Vec<String> {
        let priority = MODEL
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .prefs
            .extra
            .get("update priority")
            .and_then(|v| v.as_str())
            .filter(|s| *s == "official")
            .unwrap_or("mirror")
            .to_owned();
        let candidates = crate::backend::store::package_candidate_urls(url, &priority);
        if candidates.is_empty() {
            vec![url.to_owned()]
        } else {
            candidates
        }
    }

    fn get_legacy_extension_options(
        &self,
        extension_id: &str,
    ) -> std::collections::HashMap<String, String> {
        let m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
        let declared = declared_option_keys_for(&m.entries, extension_id);
        extract_legacy_options(&m.prefs, extension_id, &declared)
    }

    fn clear_legacy_extension_options(
        &self,
        extension_id: &str,
        keys: Option<&[String]>,
    ) -> Result<usize, String> {
        let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
        let declared = declared_option_keys_for(&m.entries, extension_id);
        let mut next = m.prefs.clone();
        let removed = remove_legacy_options(&mut next, extension_id, &declared, keys);
        if removed == 0 {
            return Ok(0);
        }
        let path = settings::config_path().ok_or_else(|| "找不到配置目录".to_owned())?;
        next.save(&path).map_err(|e| e.to_string())?;
        m.prefs = next;
        mioclip_core::diag_log::info(
            &format!("ext:{extension_id}"),
            &format!("cleared {removed} legacy option key(s)"),
        );
        Ok(removed)
    }
}

fn declared_option_keys_for(
    entries: &[mioclip_ext::ExtensionEntry],
    ext_id: &str,
) -> std::collections::HashSet<String> {
    let mut keys = std::collections::HashSet::new();
    let Some(entry) = entries.iter().find(|e| entry_id(e) == ext_id) else {
        return keys;
    };
    let Some(ext) = entry.extension.as_ref() else {
        return keys;
    };
    for def in &ext.options {
        if !matches!(def.kind, mioclip_ext::model::OptionType::Heading) {
            keys.insert(def.identifier.clone());
        }
    }
    keys
}

fn extract_legacy_options(
    prefs: &mioclip_runtime::settings::Settings,
    ext_id: &str,
    declared_keys: &std::collections::HashSet<String>,
) -> std::collections::HashMap<String, String> {
    let mut out = prefs
        .merged_extension_options_for(ext_id)
        .unwrap_or_default();
    out.retain(|k, _| !declared_keys.contains(k));
    out
}

fn remove_legacy_options(
    prefs: &mut mioclip_runtime::settings::Settings,
    ext_id: &str,
    declared_keys: &std::collections::HashSet<String>,
    keys: Option<&[String]>,
) -> usize {
    let mut removed_keys = std::collections::HashSet::new();
    let should_remove = |k: &str| {
        !declared_keys.contains(k) && keys.is_none_or(|list| list.iter().any(|item| item == k))
    };
    for map in [
        &mut prefs.extension_options,
        &mut prefs.local_extension_options,
        &mut prefs.secret_extension_options,
    ] {
        let mut drop_outer = false;
        if let Some(inner) = map.get_mut(ext_id) {
            inner.retain(|k, _| {
                if should_remove(k) {
                    removed_keys.insert(k.clone());
                    false
                } else {
                    true
                }
            });
            drop_outer = inner.is_empty();
        }
        if drop_outer {
            map.remove(ext_id);
        }
    }
    removed_keys.len()
}

#[cfg(not(test))]
struct ToolsTriggerJob {
    source: mioclip_core::manifest::ToolsBarTriggerSource,
    reply: Option<std::sync::mpsc::Sender<bool>>,
}

#[cfg(not(test))]
const TOOLS_WORKER_IDLE_EVICT: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(not(test))]
static TOOLS_TRIGGER_WORKER: std::sync::LazyLock<std::sync::mpsc::Sender<ToolsTriggerJob>> =
    std::sync::LazyLock::new(|| {
        let (tx, rx) = std::sync::mpsc::channel::<ToolsTriggerJob>();
        let _ = std::thread::Builder::new()
            .name("mioclip-tools-worker".into())
            .spawn(move || {
                let mut has_warm_vm = false;
                loop {
                    let job = if has_warm_vm {
                        match rx.recv_timeout(TOOLS_WORKER_IDLE_EVICT) {
                            Ok(j) => j,
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                if mioclip_exec::module_rt::clear_thread_populate_cmd_cache() {
                                    mioclip_core::win::trim_working_set();
                                }
                                has_warm_vm = false;
                                continue;
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    } else {
                        match rx.recv() {
                            Ok(j) => j,
                            Err(_) => break,
                        }
                    };
                    let ok = trigger_tools_bar_with_source(job.source);
                    has_warm_vm = true;
                    if let Some(reply) = job.reply {
                        let _ = reply.send(ok);
                    }
                }
            });
        tx
    });

fn dispatch_tools_bar_trigger(
    source: mioclip_core::manifest::ToolsBarTriggerSource,
    wait_reply: bool,
) -> bool {
    #[cfg(not(test))]
    {
        if wait_reply {
            let (tx, rx) = std::sync::mpsc::channel();
            if TOOLS_TRIGGER_WORKER
                .send(ToolsTriggerJob {
                    source,
                    reply: Some(tx),
                })
                .is_err()
            {
                return false;
            }
            rx.recv().unwrap_or(false)
        } else {
            TOOLS_TRIGGER_WORKER
                .send(ToolsTriggerJob {
                    source,
                    reply: None,
                })
                .is_ok()
        }
    }
    #[cfg(test)]
    {
        let _ = wait_reply;
        trigger_tools_bar_with_source(source)
    }
}

#[cfg(not(test))]
static TOOLS_TRIGGER_MONITOR: std::sync::LazyLock<
    std::sync::Mutex<Option<mioclip_core::tools_trigger::ToolsTriggerMonitor>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

#[cfg_attr(test, allow(dead_code))]
pub(super) fn sync_tools_extra_trigger(
    mode: mioclip_runtime::settings::ToolsExtraTrigger,
    sensitivity: mioclip_runtime::settings::ToolsMiddleHoldSensitivity,
    has_enabled_commands: bool,
) {
    #[cfg(not(test))]
    {
        mioclip_core::tools_trigger::set_middle_hold_drift_dip(sensitivity.drift_dip());
        let mut guard = TOOLS_TRIGGER_MONITOR
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tutorial_tools = tutorial::stage() == TutorialStage::Tools;
        let should_run = tutorial_tools
            || (mode == mioclip_runtime::settings::ToolsExtraTrigger::MiddleButtonHold
                && has_enabled_commands);
        if should_run {
            if guard.is_none() {
                match mioclip_core::tools_trigger::ToolsTriggerMonitor::start(|| {
                    let _ = dispatch_tools_bar_trigger(
                        mioclip_core::manifest::ToolsBarTriggerSource::Extra,
                        false,
                    );
                }) {
                    Ok(mon) => *guard = Some(mon),
                    Err(e) => {
                        tracing::warn!(error = %e, "failed to start tools bar extra trigger monitor");
                    }
                }
            }
        } else {
            *guard = None;
        }
    }
    #[cfg(test)]
    let _ = (mode, sensitivity, has_enabled_commands);
}

pub(super) fn trigger_tools_bar_with_source(
    source: mioclip_core::manifest::ToolsBarTriggerSource,
) -> bool {
    // `ToolsTriggerMonitor` already enforces `!is_gaming_or_fullscreen()` immediately
    // before firing `Extra` on both Windows and macOS, so skip repeating that AX/Win32 IPC here.
    let (x, y) = LiveBackend
        .cursor_pos_dip()
        .map(|(cx, cy)| (cx as f64, cy as f64))
        .unwrap_or((320.0, 220.0));
    let work_area = LiveBackend.cursor_work_area_dip();
    if tutorial::stage() == TutorialStage::Tools {
        let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
        if m.is_tools_bar && m.source == 0 && !m.current_labels.is_empty() {
            m.dismiss();
        }
        return tutorial::try_deliver_tools_bar(&mut m, x, y, work_area);
    }
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    let actual_fg = win::foreground_window();
    let (entries, prefs) = {
        let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
        if m.is_tools_bar && !m.buttons.is_empty() {
            m.dismiss();
            return true;
        }
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        if let Some(h) = actual_fg
            && !win::is_current_process_window(h)
        {
            let snap = win::window_snapshot(h, None);
            if m.compiled_rules
                .is_tools_bar_trigger_disabled(&snap, source)
            {
                tracing::debug!(
                    process = %snap.process,
                    ?source,
                    "tools bar trigger suppressed by rule"
                );
                return false;
            }
        }
        (m.entries.clone(), m.prefs.clone())
    };

    // Run `populateCommand` sandboxes strictly outside `MODEL.lock()`.
    let Some((buttons, button_roots, labels, place)) =
        crate::backend::tools_layout::build_tools_bar_payload(&entries, &prefs, x, y, work_area)
    else {
        return false;
    };

    let mut m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    #[allow(clippy::unnecessary_cast)]
    let (target_hwnd, remember_hwnd, poll_source) = match actual_fg {
        Some(h) => {
            let raw = h.0 as isize;
            let is_own = win::is_current_process_window(h);
            // Keep `poll_source = 0` when opened over MioClip's own window so transient
            // foreground-PID observer lag cannot prematurely dismiss the bar.
            (raw, !is_own, if is_own { 0 } else { raw })
        }
        None => (m.last_source, false, 0),
    };
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let (target_hwnd, remember_hwnd, poll_source) = (m.last_source, false, 0);

    let rev = m.revision.wrapping_add(1);
    m.revision = rev;
    m.buttons = buttons;
    m.button_roots = button_roots;
    m.current_labels = labels.clone();
    m.source = poll_source;
    if remember_hwnd && target_hwnd != 0 {
        m.last_source = target_hwnd;
    }
    m.is_tools_bar = true;
    let trigger = match source {
        mioclip_core::manifest::ToolsBarTriggerSource::Hotkey => {
            crate::backend::stats::PopupTrigger::Hotkey
        }
        mioclip_core::manifest::ToolsBarTriggerSource::Extra => {
            crate::backend::stats::PopupTrigger::Hold
        }
    };
    m.stats
        .record_popup(trigger, crate::backend::stats::LocalNow::now());
    m.last_anchor = Some((x, y, place, target_hwnd, work_area));
    crate::backend::model::clear_and_cancel(&mut m.active_cancel);
    m.event = serde_json::json!({
        "x": x,
        "y": y,
        "place": place,
        "labels": labels,
        "rev": rev,
        "isToolsBar": true,
        "workArea": work_area,
    })
    .to_string();
    let wheel_grace_ms = if source == mioclip_core::manifest::ToolsBarTriggerSource::Extra {
        mioclip_core::tools_trigger::MIDDLE_HOLD_DISMISS_WHEEL_GRACE_MS
    } else {
        0
    };
    m.shared.record_external_bar_shown(wheel_grace_ms);
    mioclip_core::hook::MouseHook::set_bar_active(true);
    EVENT_WAITER.notify();
    true
}

#[cfg(debug_assertions)]
pub(crate) fn ensure_live_host_bridge() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        mioclip_exec::host_bridge::register_host_action_bridge(Arc::new(LiveHostActionBridge));
    });
}

fn ensure_host_bridge_and_events() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        mioclip_exec::host_bridge::register_host_action_bridge(Arc::new(LiveHostActionBridge));
        #[cfg(not(test))]
        {
            let (entries, prefs) = {
                let m = MODEL.lock().unwrap_or_else(|e| e.into_inner());
                (m.entries.clone(), m.prefs.clone())
            };
            event_bus::sync_extensions(&entries, &prefs);
            sync_tools_extra_trigger(
                prefs.tools_extra_trigger,
                prefs.tools_middle_hold_sensitivity,
                tools_layout::has_enabled_tools_commands(&entries, &prefs),
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn legacy_options_extract_and_remove_respect_declared_and_extension_isolation() {
        let mut prefs = mioclip_runtime::settings::Settings::default();
        prefs.extension_options.insert(
            "com.test.ext".into(),
            HashMap::from([
                ("declaredSync".into(), "keep-sync".into()),
                ("oldBaseUrl".into(), "https://old.example/v1".into()),
            ]),
        );
        prefs.local_extension_options.insert(
            "com.test.ext".into(),
            HashMap::from([
                ("declaredLocal".into(), "keep-local".into()),
                ("oldPath".into(), "/old/bin".into()),
            ]),
        );
        prefs.secret_extension_options.insert(
            "com.test.ext".into(),
            HashMap::from([("oldApiKey".into(), "sk-old".into())]),
        );
        prefs.secret_extension_options.insert(
            "com.test.other".into(),
            HashMap::from([("oldApiKey".into(), "sk-other".into())]),
        );

        let declared = HashSet::from(["declaredSync".to_owned(), "declaredLocal".to_owned()]);

        let legacy = extract_legacy_options(&prefs, "com.test.ext", &declared);
        assert_eq!(legacy.len(), 3);
        assert_eq!(
            legacy.get("oldBaseUrl").map(String::as_str),
            Some("https://old.example/v1")
        );
        assert_eq!(legacy.get("oldPath").map(String::as_str), Some("/old/bin"));
        assert_eq!(legacy.get("oldApiKey").map(String::as_str), Some("sk-old"));
        assert!(!legacy.contains_key("declaredSync"));
        assert!(!legacy.contains_key("declaredLocal"));

        // Selective clear ignores declared keys even if requested explicitly.
        let sel = vec!["oldApiKey".to_owned(), "declaredSync".to_owned()];
        assert_eq!(
            remove_legacy_options(&mut prefs, "com.test.ext", &declared, Some(&sel)),
            1
        );
        assert!(!prefs.secret_extension_options.contains_key("com.test.ext"));
        assert_eq!(
            prefs
                .extension_options
                .get("com.test.ext")
                .and_then(|m| m.get("declaredSync"))
                .map(String::as_str),
            Some("keep-sync")
        );

        // Full clear removes remaining undeclared keys, preserves declared keys, and leaves other ext intact.
        assert_eq!(
            remove_legacy_options(&mut prefs, "com.test.ext", &declared, None),
            2
        );
        assert_eq!(
            prefs
                .extension_options
                .get("com.test.ext")
                .map(HashMap::len),
            Some(1)
        );
        assert_eq!(
            prefs
                .local_extension_options
                .get("com.test.ext")
                .map(HashMap::len),
            Some(1)
        );
        assert_eq!(
            prefs
                .secret_extension_options
                .get("com.test.other")
                .and_then(|m| m.get("oldApiKey"))
                .map(String::as_str),
            Some("sk-other")
        );
    }
}
