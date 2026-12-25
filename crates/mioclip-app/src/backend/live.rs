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

    fn poll(&self) -> String {
        let mut m = MODEL.lock().unwrap();
        if m.source != 0 {
            #[cfg(target_os = "macos")]
            let fg = win::foreground_window_no_pump();
            #[cfg(not(target_os = "macos"))]
            let fg = win::foreground_window();
            if fg != Some(win::to_hwnd(m.source)) {
                tracing::debug!(
                    source = m.source,
                    fg = fg.map(|w| w.0).unwrap_or(0),
                    "poll dismissing bar: foreground window changed"
                );
                m.dismiss();
            } else if m.shared.bar_hwnd.load(Ordering::Acquire) == 0 {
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
        }
        m.take_next_event()
    }

    fn dismiss(&self) {
        MODEL.lock().unwrap().dismiss();
    }

    fn dismiss_bar_keep_stream(&self, bubble_id: u64) {
        MODEL.lock().unwrap().dismiss_bar_keep_stream(bubble_id);
    }

    fn cancel_card_stream(&self, bubble_id: u64) {
        MODEL.lock().unwrap().cancel_card_stream(bubble_id);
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
                screens::ScreenLayout::current().phys_point_to_logical((pt.x, pt.y))
            {
                return Some((x as f32, y as f32));
            }
            let scale = MODEL.lock().unwrap().last_scale.max(1.0);
            Some(((pt.x as f64 / scale) as f32, (pt.y as f64 / scale) as f32))
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let pt = win::cursor_pos();
            let scale = MODEL.lock().unwrap().last_scale.max(1.0);
            Some(((pt.x as f64 / scale) as f32, (pt.y as f64 / scale) as f32))
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            None
        }
    }

    fn cursor_work_area_dip(&self) -> Option<[f32; 4]> {
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        {
            let pt = win::cursor_pos();
            let scale = MODEL.lock().unwrap().last_scale.max(1.0);
            monitor_work_area((pt.x, pt.y), scale)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            None
        }
    }

    fn position_overlay(&self, x: f32, y: f32, w: f32, h: f32) {
        #[cfg(target_os = "linux")]
        {
            let (scale, shared) = {
                let m = MODEL.lock().unwrap();
                (m.last_scale.max(1.0), m.shared.clone())
            };
            if let Some(xid) = win::position_overlay_window("MioClip Actions", x, y, w, h, scale) {
                shared.set_bar_hwnd(xid);
                return;
            }
            // Retry briefly for freshly-opened GTK 4 windows not yet mapped into X11.
            std::thread::spawn(move || {
                for delay_ms in [16u64, 32, 50, 60] {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                    if let Some(xid) =
                        win::position_overlay_window("MioClip Actions", x, y, w, h, scale)
                    {
                        shared.set_bar_hwnd(xid);
                        return;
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
        #[cfg(not(target_os = "macos"))]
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
            #[cfg(target_os = "macos")]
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
            #[cfg(not(target_os = "macos"))]
            {
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            #[cfg(windows)]
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            #[cfg(not(target_os = "macos"))]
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
                        ..
                    } => Some(action_runner::CardExecContext {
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
                    }),
                    PreparedAction::RunJob { job, .. } => {
                        job.active_offer()
                            .and_then(|offer| match &offer.action.kind {
                                mioclip_ext::runtime::CompiledKind::JavaScript { source } => {
                                    let opts = if !offer.options.is_empty() {
                                        Arc::clone(&offer.options)
                                    } else {
                                        Arc::clone(&job.options)
                                    };
                                    Some(action_runner::CardExecContext {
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
                                    })
                                }
                                mioclip_ext::runtime::CompiledKind::Module { source } => {
                                    Some(action_runner::CardExecContext {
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
                                    })
                                }
                                _ => None,
                            })
                    }
                    PreparedAction::InstallSnippet => None,
                };
                if let Some(ctx) = maybe_ctx {
                    m.card_contexts.push((bubble_id, ctx));
                    while m.card_contexts.len() > 16 {
                        let Some(evict_idx) = m
                            .card_contexts
                            .iter()
                            .position(|(id, _)| !m.pinned_card_ids.contains(id))
                        else {
                            break;
                        };
                        let (evicted, _) = m.card_contexts.remove(evict_idx);
                        if let Some(flag) = m.card_cancels.remove(&evicted) {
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
                        let live_card_cb: mioclip_exec::LiveCardCallback =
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
                                            action_runner::ActionFeedback::Card { doc },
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
                                mioclip_exec::with_live_card(live_card_cb, || {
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
                            let live_card_cb: mioclip_exec::LiveCardCallback =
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
                                                action_runner::ActionFeedback::Card { doc },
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
                                    mioclip_exec::with_live_card(live_card_cb, || {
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
                        let live_card_cb: mioclip_exec::LiveCardCallback =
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
                                            action_runner::ActionFeedback::Card { doc },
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
                                mioclip_exec::with_live_card(live_card_cb, || {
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

    fn dispatch_card_event(
        &self,
        bubble_id: u64,
        view_id: mioclip_exec::ui::ViewId,
        generation: u64,
        _source_key: Option<String>,
        event: mioclip_exec::card::CardEventPayload,
    ) -> async_channel::Receiver<CardStreamEvent> {
        let (tx, rx) = async_channel::bounded(64);
        let entry = {
            let mut m = MODEL.lock().unwrap();
            let Some(pos) = m.card_contexts.iter().position(|(id, _)| *id == bubble_id) else {
                return rx;
            };
            let (_, ctx) = m.card_contexts.remove(pos);
            m.card_contexts.push((bubble_id, ctx.clone()));
            if let Some(prev) = m.card_cancels.remove(&bubble_id) {
                prev.store(true, Ordering::Release);
            }
            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
            m.card_cancels.insert(bubble_id, Arc::clone(&cancel));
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
            let live_cb: mioclip_exec::LiveCardCallback = Arc::new(move |upd, ign| {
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
                let _ = send_card_stream_cancelable(
                    &tx_live,
                    CardStreamEvent::Envelope(Box::new(env)),
                    &c_live,
                );
            });
            let tx_fb = tx.clone();
            let c_fb = Arc::clone(&cancel);
            let fb_seq = std::sync::atomic::AtomicU64::new(1_000_000);
            mioclip_exec::with_cancel(Arc::clone(&cancel), || {
                mioclip_exec::with_live_card(live_cb, || {
                    action_runner::run_card_event_with_callbacks(&ctx, &event, move |fb| {
                        if c_fb.load(Ordering::Acquire) {
                            return;
                        }
                        match fb {
                            action_runner::ActionFeedback::Card { doc } => {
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
                                let _ = send_card_stream_cancelable(
                                    &tx_fb,
                                    CardStreamEvent::Envelope(Box::new(env)),
                                    &c_fb,
                                );
                            }
                            action_runner::ActionFeedback::Error { message } => {
                                let _ = send_card_stream_cancelable(
                                    &tx_fb,
                                    CardStreamEvent::Error(message),
                                    &c_fb,
                                );
                            }
                            _ => {}
                        }
                    });
                });
            });
            let _ = tx.try_send(CardStreamEvent::Done);
            let mut m = MODEL.lock().unwrap();
            if m.card_cancels
                .get(&bubble_id)
                .is_some_and(|cur| Arc::ptr_eq(cur, &cancel))
            {
                m.card_cancels.remove(&bubble_id);
            }
        });
        rx
    }

    fn take_next_ui_envelope(&self) -> Option<mioclip_exec::ui::UiEnvelope> {
        MODEL.lock().unwrap().pop_next_ui_envelope()
    }

    fn open_extension_settings_ui(
        &self,
        ext_id: &str,
        session_id: u64,
    ) -> async_channel::Receiver<CardStreamEvent> {
        run_settings_ui_channel(ext_id, session_id, mioclip_exec::ui::ViewId(1), 1, None)
    }

    fn dispatch_extension_settings_event(
        &self,
        ext_id: &str,
        session_id: u64,
        view_id: mioclip_exec::ui::ViewId,
        generation: u64,
        event: mioclip_exec::card::CardEventPayload,
    ) -> async_channel::Receiver<CardStreamEvent> {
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

    fn set_card_pinned_alive(&self, bubble_id: u64, alive: bool) {
        if bubble_id == 0 {
            return;
        }
        let mut m = MODEL.lock().unwrap();
        if alive {
            m.pinned_card_ids.insert(bubble_id);
        } else {
            m.pinned_card_ids.remove(&bubble_id);
            m.detached_bubble_ids.remove(&bubble_id);
            if let Some(cancel) = m.card_cancels.remove(&bubble_id) {
                cancel.store(true, Ordering::Release);
            }
            if let Some(pos) = m.card_contexts.iter().position(|(id, _)| *id == bubble_id) {
                let item = m.card_contexts.remove(pos);
                m.card_contexts.push(item);
            }
            // Keep closed window context in the bounded LRU so tray recall stays interactive.
            while m.card_contexts.len() > 16 {
                let Some(evict_idx) = m
                    .card_contexts
                    .iter()
                    .position(|(id, _)| *id != bubble_id && !m.pinned_card_ids.contains(id))
                    .or_else(|| {
                        m.card_contexts
                            .iter()
                            .position(|(id, _)| !m.pinned_card_ids.contains(id))
                    })
                else {
                    break;
                };
                let (evicted, _) = m.card_contexts.remove(evict_idx);
                if let Some(flag) = m.card_cancels.remove(&evicted) {
                    flag.store(true, Ordering::Release);
                }
                m.pending_ui_envelopes.retain(|(bid, _, _)| *bid != evicted);
                m.pending_ui_bytes = m.pending_ui_envelopes.iter().map(|(_, b, _)| *b).sum();
            }
        }
    }

    fn card_extension_id(&self, bubble_id: u64) -> Option<String> {
        let m = MODEL.lock().unwrap();
        m.card_contexts
            .iter()
            .find(|(id, _)| *id == bubble_id)
            .map(|(_, ctx)| ctx.extension_id.clone())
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
        let m = MODEL.lock().unwrap();
        let ext_id = m
            .card_contexts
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
            let mut m = MODEL.lock().unwrap();
            let Some(ext_id) = m
                .card_contexts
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
            save_window_positions(&dir.join("window_positions.json"), &snapshot);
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
}
