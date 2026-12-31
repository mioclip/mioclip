//! Declarative result-card & custom settings UI streaming event channels.

use std::sync::{Arc, atomic::Ordering};

use mioclip_core::win;
use mioclip_runtime::action_runner;
use serde_json::json;

use super::{
    BarFrame, EVENT_WAITER, MAX_PENDING_UI_BYTES, MAX_PENDING_UI_ENVELOPES, MODEL, Model,
    PopupAnchor, UI_QUEUE_CV,
};

/// Streamed update emitted while handling a declarative UI event (`onUIAction`).
#[derive(Debug, Clone)]
pub enum UiStreamEvent {
    Envelope(Box<mioclip_exec::ui::UiEnvelope>),
    Error(String),
    Done,
}

pub(super) fn is_async_script_action(action: &mioclip_ext::CompiledAction) -> bool {
    matches!(
        action.kind,
        mioclip_ext::runtime::CompiledKind::JavaScript { .. }
            | mioclip_ext::runtime::CompiledKind::Module { .. }
            | mioclip_ext::runtime::CompiledKind::Shell { .. }
    )
}

/// Estimates serialized byte size of a `UiEnvelope` for bounded queue accounting.
pub(super) fn approx_envelope_bytes(env: &mioclip_exec::ui::UiEnvelope) -> usize {
    serde_json::to_vec(&env.update).map_or(256, |v| v.len().saturating_add(64))
}

/// Delivers a typed `UiEnvelope` with bounded, cancelable worker-thread backpressure.
///
/// Never drops queued `appendText` updates while active, and never blocks the UI thread:
/// producers wait briefly on `UI_QUEUE_CV` until space opens or `cancel` flips `true`.
pub(super) fn deliver_ui_envelope(
    bubble_id: u64,
    env: mioclip_exec::ui::UiEnvelope,
    cancel: &std::sync::atomic::AtomicBool,
) -> bool {
    let bytes = approx_envelope_bytes(&env).min(MAX_PENDING_UI_BYTES);
    let mut m = MODEL.lock().unwrap();
    loop {
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        let has_room = m.pending_ui_envelopes.len() < MAX_PENDING_UI_ENVELOPES
            && m.pending_ui_bytes.saturating_add(bytes) <= MAX_PENDING_UI_BYTES;
        if has_room || m.pending_ui_envelopes.is_empty() {
            m.pending_ui_bytes = m.pending_ui_bytes.saturating_add(bytes);
            m.pending_ui_envelopes.push_back((bubble_id, bytes, env));
            EVENT_WAITER.notify();
            return true;
        }
        let (guard, _) = UI_QUEUE_CV
            .wait_timeout(m, std::time::Duration::from_millis(15))
            .unwrap();
        m = guard;
    }
}

pub(super) fn send_ui_stream_cancelable(
    tx: &async_channel::Sender<UiStreamEvent>,
    ev: UiStreamEvent,
    cancel: &std::sync::atomic::AtomicBool,
) -> bool {
    let mut pending = ev;
    loop {
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        match tx.try_send(pending) {
            Ok(()) => return true,
            Err(async_channel::TrySendError::Full(returned)) => {
                pending = returned;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(async_channel::TrySendError::Closed(_)) => return false,
        }
    }
}

pub(super) fn find_module_script_source(
    actions: &[mioclip_ext::model::Action],
) -> Option<mioclip_ext::model::ScriptSource> {
    for action in actions {
        match &action.kind {
            mioclip_ext::model::ActionKind::Module { source } => return Some(source.clone()),
            mioclip_ext::model::ActionKind::Submenu { items } => {
                if let Some(found) = find_module_script_source(items) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn build_settings_exec_context(ext_id: &str) -> Option<action_runner::UiExecContext> {
    let m = MODEL.lock().unwrap();
    let entry = m
        .entries
        .iter()
        .find(|e| mioclip_runtime::types::entry_id(e) == ext_id)?;
    let ext = entry.extension.as_ref()?;
    if !ext.settings_ui {
        return None;
    }
    let script_source = find_module_script_source(&ext.actions)?;
    let stored = m.prefs.merged_extension_options_for(ext_id);
    let options = mioclip_runtime::catalog::resolve_extension_options(ext, stored.as_ref());
    let boolean_options = mioclip_runtime::catalog::resolve_boolean_options(ext);
    let number_options = mioclip_runtime::catalog::resolve_number_options(ext);
    let secret_options = mioclip_runtime::catalog::resolve_secret_options(ext);
    Some(action_runner::UiExecContext {
        extension_id: ext_id.to_owned(),
        base_dir: Some(entry.path.clone()),
        script_source,
        is_module: true,
        options,
        boolean_options,
        number_options,
        secret_options,
        item: None,
        full_text: String::new(),
        matched: String::new(),
        can_paste: false,
        can_cut: false,
        process: String::new(),
        policy: mioclip_core::manifest::ProcessActionPolicy::default(),
        target_hwnd: 0,
        command_id: None,
    })
}

pub(super) fn run_settings_ui_channel(
    ext_id: &str,
    session_id: u64,
    view_id: mioclip_exec::ui::ViewId,
    generation: u64,
    event: Option<mioclip_exec::ui::UiEventPayload>,
) -> async_channel::Receiver<UiStreamEvent> {
    let (tx, rx) = async_channel::bounded(64);
    let Some(ctx) = build_settings_exec_context(ext_id) else {
        mioclip_core::diag_log::warn(
            "settings-ui",
            &format!("missing settings exec context (ext={ext_id}, session={session_id})"),
        );
        return rx;
    };
    if let Some(ev) = &event {
        mioclip_core::diag_log::info(
            "settings-ui",
            &format!(
                "dispatch ext={ext_id} session={session_id} view={} gen={generation} event={} id={} action={}",
                view_id.0,
                ev.event,
                ev.id,
                ev.action.as_deref().unwrap_or("")
            ),
        );
    }
    let ext_id_err = ext_id.to_owned();
    let (cancel, exec_id) = {
        let mut m = MODEL.lock().unwrap();
        if let Some(prev) = m.ui_cancels.remove(&session_id) {
            prev.store(true, Ordering::Release);
        }
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        m.ui_cancels.insert(session_id, Arc::clone(&cancel));
        m.settings_sessions.insert(session_id, ext_id.to_owned());
        let exec_id = mioclip_exec::ui::ExecutionId(m.next_exec_id);
        m.next_exec_id = m.next_exec_id.saturating_add(1);
        (cancel, exec_id)
    };
    std::thread::spawn(move || {
        let tx_live = tx.clone();
        let c_live = Arc::clone(&cancel);
        let seq = std::sync::atomic::AtomicU64::new(1);
        let live_cb: mioclip_exec::LiveUiCallback = Arc::new(move |upd, ign| {
            let s = seq.fetch_add(1, Ordering::AcqRel);
            let env = mioclip_exec::ui::UiEnvelope {
                window_id: mioclip_exec::ui::WindowId(session_id),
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
                action_runner::run_settings_ui_with_callbacks(&ctx, event.as_ref(), move |fb| {
                    if c_fb.load(Ordering::Acquire) {
                        return;
                    }
                    match fb {
                        action_runner::ActionFeedback::Ui { doc } => {
                            let s = fb_seq.fetch_add(1, Ordering::AcqRel);
                            let env = mioclip_exec::ui::UiEnvelope {
                                window_id: mioclip_exec::ui::WindowId(session_id),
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
                            mioclip_core::diag_log::warn(
                                "settings-ui",
                                &format!("settings action error (ext={ext_id_err}): {message}"),
                            );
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
        {
            let mut m = MODEL.lock().unwrap();
            if m.ui_cancels
                .get(&session_id)
                .is_some_and(|cur| Arc::ptr_eq(cur, &cancel))
            {
                m.ui_cancels.remove(&session_id);
                m.settings_sessions.remove(&session_id);
            }
        }
        let _ = tx.try_send(UiStreamEvent::Done);
    });
    rx
}

pub(super) fn deliver_feedback(
    anchor: Option<PopupAnchor>,
    _prev_view: Option<BarFrame>,
    _parent_index: usize,
    cancel: &std::sync::atomic::AtomicBool,
    feedback: action_runner::ActionFeedback,
) -> bool {
    deliver_feedback_with_bubble(anchor, _prev_view, _parent_index, 0, cancel, feedback)
}

pub(super) fn deliver_feedback_with_bubble(
    anchor: Option<PopupAnchor>,
    _prev_view: Option<BarFrame>,
    _parent_index: usize,
    bubble_id: u64,
    cancel: &std::sync::atomic::AtomicBool,
    feedback: action_runner::ActionFeedback,
) -> bool {
    if cancel.load(Ordering::Acquire) {
        return false;
    }
    let Some((x, y, place, source_hwnd, work_area)) = anchor else {
        return false;
    };
    let is_detached_stream = bubble_id != 0 && {
        let m = MODEL.lock().unwrap();
        m.pinned_ui_ids.contains(&bubble_id) || m.detached_bubble_ids.contains(&bubble_id)
    };
    #[cfg(target_os = "linux")]
    if !is_detached_stream
        && source_hwnd != 0
        && win::foreground_window().is_some_and(|fg| {
            fg != win::to_hwnd(source_hwnd) && !win::is_current_process_window(fg)
        })
    {
        return false;
    }
    #[cfg(any(windows, target_os = "macos"))]
    if !is_detached_stream
        && source_hwnd != 0
        && win::foreground_window() != Some(win::to_hwnd(source_hwnd))
        && !(bubble_id != 0 && win::foreground_window().is_some_and(win::is_current_process_window))
    {
        return false;
    }
    match feedback {
        action_runner::ActionFeedback::Result {
            text,
            pastable,
            large,
            preview,
            window,
        } => {
            let mut m = MODEL.lock().unwrap();
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            let is_detached_stream = bubble_id != 0
                && (m.pinned_ui_ids.contains(&bubble_id)
                    || m.detached_bubble_ids.contains(&bubble_id));
            let rev = if is_detached_stream {
                m.revision
            } else {
                let next_rev = m.revision.wrapping_add(1);
                m.revision = next_rev;
                m.buttons.clear();
                m.button_roots.clear();
                m.current_labels.clear();
                if m.source != source_hwnd {
                    m.shared.set_bar_hwnd(0);
                }
                m.source = source_hwnd;
                mioclip_core::hook::MouseHook::set_bar_active(true);
                next_rev
            };
            m.event = json!({
                "kind": "result",
                "x": x,
                "y": y,
                "place": place,
                "rev": rev,
                "text": text,
                "ok": true,
                "pastable": pastable,
                "large": large,
                "preview": preview,
                "bubbleId": bubble_id,
                "window": window,
                "workArea": work_area,
            })
            .to_string();
            EVENT_WAITER.notify();
            true
        }
        action_runner::ActionFeedback::Ui { doc } => {
            let mut m = MODEL.lock().unwrap();
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            let is_detached_stream = bubble_id != 0
                && (m.pinned_ui_ids.contains(&bubble_id)
                    || m.detached_bubble_ids.contains(&bubble_id));
            let rev = if is_detached_stream {
                m.revision
            } else {
                let next_rev = m.revision.wrapping_add(1);
                m.revision = next_rev;
                m.buttons.clear();
                m.button_roots.clear();
                m.current_labels.clear();
                if m.source != source_hwnd {
                    m.shared.set_bar_hwnd(0);
                }
                m.source = source_hwnd;
                mioclip_core::hook::MouseHook::set_bar_active(true);
                next_rev
            };
            let fallback_txt = doc
                .copy_text
                .clone()
                .or_else(|| doc.source.clone())
                .unwrap_or_default();
            m.event = json!({
                "kind": "result",
                "x": x,
                "y": y,
                "place": place,
                "rev": rev,
                "text": fallback_txt,
                "ok": true,
                "pastable": false,
                "large": false,
                "preview": true,
                "bubbleId": bubble_id,
                "window": doc.window,
                "uiDoc": doc,
                "workArea": work_area,
            })
            .to_string();
            EVENT_WAITER.notify();
            true
        }
        action_runner::ActionFeedback::Image {
            svg,
            data_uri,
            file_path,
            caption,
            width,
            height,
            window,
        } => {
            let mut m = MODEL.lock().unwrap();
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            let is_detached_stream = bubble_id != 0
                && (m.pinned_ui_ids.contains(&bubble_id)
                    || m.detached_bubble_ids.contains(&bubble_id));
            let rev = if is_detached_stream {
                m.revision
            } else {
                let next_rev = m.revision.wrapping_add(1);
                m.revision = next_rev;
                m.buttons.clear();
                m.button_roots.clear();
                m.current_labels.clear();
                if m.source != source_hwnd {
                    m.shared.set_bar_hwnd(0);
                }
                m.source = source_hwnd;
                mioclip_core::hook::MouseHook::set_bar_active(true);
                next_rev
            };
            m.event = json!({
                "kind": "result",
                "x": x,
                "y": y,
                "place": place,
                "rev": rev,
                "text": caption,
                "ok": true,
                "pastable": false,
                "large": false,
                "preview": false,
                "bubbleId": bubble_id,
                "window": window,
                "imageSvg": svg,
                "imageDataUri": data_uri,
                "imageFilePath": file_path,
                "imageWidth": width,
                "imageHeight": height,
                "workArea": work_area,
            })
            .to_string();
            EVENT_WAITER.notify();
            true
        }
        action_runner::ActionFeedback::OpenSettings { extension_id } => {
            let mut m = MODEL.lock().unwrap();
            let rev = m.revision.wrapping_add(1);
            m.revision = rev;
            m.buttons.clear();
            m.button_roots.clear();
            m.current_labels.clear();
            m.source = 0;
            m.shared.set_bar_hwnd(0);
            mioclip_core::hook::MouseHook::set_bar_active(false);
            m.event = json!({
                "kind": "open-settings",
                "extensionId": extension_id,
            })
            .to_string();
            EVENT_WAITER.notify();
            true
        }
        action_runner::ActionFeedback::Reappear => {
            let shared = MODEL.lock().unwrap().shared.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(120));
                shared.request_hotkey_capture();
            });
            true
        }
        action_runner::ActionFeedback::Error { message } => {
            let mut m = MODEL.lock().unwrap();
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            let rev = m.revision.wrapping_add(1);
            m.revision = rev;
            m.buttons.clear();
            m.button_roots.clear();
            m.current_labels.clear();
            if m.source != source_hwnd {
                m.shared.set_bar_hwnd(0);
            }
            m.source = source_hwnd;
            mioclip_core::hook::MouseHook::set_bar_active(true);
            m.event = json!({
                "kind": "result",
                "x": x,
                "y": y,
                "place": place,
                "rev": rev,
                "text": message,
                "ok": false,
                "pastable": false,
            })
            .to_string();
            EVENT_WAITER.notify();
            true
        }
    }
}

pub(crate) fn revoke_extension_uis(m: &mut Model, ext_id: &str) {
    if let Some(cancel) = &m.active_cancel {
        cancel.store(true, Ordering::Release);
    }
    let mut dropped_ids = Vec::new();
    m.ui_contexts.retain(|(id, ctx)| {
        if ctx.extension_id == ext_id {
            dropped_ids.push(*id);
            false
        } else {
            true
        }
    });
    for id in &dropped_ids {
        m.pinned_ui_ids.remove(id);
        m.detached_bubble_ids.remove(id);
        if let Some(cancel) = m.ui_cancels.remove(id) {
            cancel.store(true, Ordering::Release);
        }
    }
    if !dropped_ids.is_empty() {
        m.pending_ui_envelopes
            .retain(|(bid, _, _)| !dropped_ids.contains(bid));
        m.pending_ui_bytes = m.pending_ui_envelopes.iter().map(|(_, b, _)| *b).sum();
        UI_QUEUE_CV.notify_all();
    }
    let mut dropped_settings = Vec::new();
    m.settings_sessions.retain(|sid, owner| {
        if owner == ext_id {
            dropped_settings.push(*sid);
            false
        } else {
            true
        }
    });
    for sid in dropped_settings {
        if let Some(cancel) = m.ui_cancels.remove(&sid) {
            cancel.store(true, Ordering::Release);
        }
    }
}
