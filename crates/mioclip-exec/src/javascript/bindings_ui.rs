//! Result-card, toast, ViewStack, settings, HTML preview, and console log bindings.

use std::cell::RefCell;
use std::rc::Rc;

use rquickjs::{Ctx, Function, Object};

use crate::ExecError;

use super::process::open_temp_html;
use super::{MAX_JS_LOG_BYTES_PER_RUN, MAX_JS_LOG_ENTRIES_PER_RUN, parse_window_opts};

pub(super) struct UiOutcomeRecorders {
    pub last_shown_text: Rc<RefCell<Option<String>>>,
    pub explicit_show: Rc<RefCell<bool>>,
    pub show_large: Rc<RefCell<bool>>,
    pub show_preview: Rc<RefCell<bool>>,
    pub show_window: Rc<RefCell<crate::BubbleWindowOpts>>,
    pub show_image: Rc<RefCell<Option<crate::ImagePayload>>>,
    pub offline_ui_model: Rc<RefCell<Option<crate::ui::UiModel>>>,
    pub live_ui_emitted: Rc<RefCell<bool>>,
    pub show_settings: Rc<RefCell<bool>>,
    pub explicit_failure: Rc<RefCell<Option<String>>>,
}

impl UiOutcomeRecorders {
    pub(super) fn new() -> Self {
        Self {
            last_shown_text: Rc::new(RefCell::new(None)),
            explicit_show: Rc::new(RefCell::new(false)),
            show_large: Rc::new(RefCell::new(false)),
            show_preview: Rc::new(RefCell::new(false)),
            show_window: Rc::new(RefCell::new(crate::BubbleWindowOpts::default())),
            show_image: Rc::new(RefCell::new(None)),
            offline_ui_model: Rc::new(RefCell::new(None)),
            live_ui_emitted: Rc::new(RefCell::new(false)),
            show_settings: Rc::new(RefCell::new(false)),
            explicit_failure: Rc::new(RefCell::new(None)),
        }
    }
}

pub(super) fn register_ui_and_log_bindings<'js>(
    ctx: &Ctx<'js>,
    globals: &Object<'js>,
    inv: &crate::Invocation<'_>,
    ui: &UiOutcomeRecorders,
    js_log_scope: &str,
) -> Result<(), ExecError> {
    let last_shown_text = Rc::clone(&ui.last_shown_text);
    let explicit_show = Rc::clone(&ui.explicit_show);
    let show_large = Rc::clone(&ui.show_large);
    let show_preview = Rc::clone(&ui.show_preview);
    let show_window = Rc::clone(&ui.show_window);
    let show_image = Rc::clone(&ui.show_image);
    let offline_ui_model = Rc::clone(&ui.offline_ui_model);
    let live_ui_emitted = Rc::clone(&ui.live_ui_emitted);
    let show_settings = Rc::clone(&ui.show_settings);
    let explicit_failure = Rc::clone(&ui.explicit_failure);
    let js_log_scope = js_log_scope.to_owned();

    // 8. Native showText and showFailure recorders
    let shown_slot = Rc::clone(&last_shown_text);
    let explicit_show_slot = Rc::clone(&explicit_show);
    let large_slot = Rc::clone(&show_large);
    let preview_slot = Rc::clone(&show_preview);
    let win_slot = Rc::clone(&show_window);
    let can_paste = inv.can_paste;
    let show_text_fn = Function::new(
        ctx.clone(),
        move |text: String,
              is_explicit: bool,
              large: bool,
              preview: bool,
              win_json: String|
              -> String {
            *shown_slot.borrow_mut() = Some(text.clone());
            if is_explicit && !text.is_empty() {
                let window = parse_window_opts(&win_json);
                *explicit_show_slot.borrow_mut() = true;
                *large_slot.borrow_mut() = large;
                *preview_slot.borrow_mut() = preview;
                *win_slot.borrow_mut() = window.clone();
                crate::emit_live_show(text.clone(), preview && can_paste, large, preview, window);
            }
            text
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_show_text", show_text_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let failure_slot = Rc::clone(&explicit_failure);
    let show_failure_fn = Function::new(ctx.clone(), move |msg: String| {
        *failure_slot.borrow_mut() = Some(msg);
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_show_failure", show_failure_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let show_image_slot = Rc::clone(&show_image);
    let show_image_fn = Function::new(
        ctx.clone(),
        move |src: String, caption: String, width: f64, height: f64, win_json: String| -> bool {
            match crate::media::resolve_image_source(&src) {
                Ok(resolved) => {
                    let w = if width.is_finite() && width > 0.0 {
                        width.round().clamp(120.0, 640.0) as u16
                    } else {
                        220
                    };
                    let h = if height.is_finite() && height > 0.0 {
                        height.round().clamp(120.0, 640.0) as u16
                    } else {
                        w
                    };
                    let (svg, data_uri, file_path) = match resolved {
                        crate::media::ResolvedImage::Svg(s) => (Some(s), None, None),
                        crate::media::ResolvedImage::DataUri(u) => (None, Some(u), None),
                        crate::media::ResolvedImage::FilePath(p) => (None, None, Some(p)),
                    };
                    let window = parse_window_opts(&win_json);
                    *show_image_slot.borrow_mut() = Some(crate::ImagePayload {
                        svg,
                        data_uri,
                        file_path,
                        caption,
                        width: w,
                        height: h,
                        window,
                    });
                    true
                }
                Err(e) => {
                    tracing::warn!(error = %e, "mioclip.showImage rejected media");
                    false
                }
            }
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_show_image", show_image_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let dispatch_ui: Rc<dyn Fn(crate::ui::UiUpdate, bool) -> bool> = {
        let model_slot = Rc::clone(&offline_ui_model);
        let live_flag = Rc::clone(&live_ui_emitted);
        Rc::new(move |update, ignore_missing_single| {
            if crate::has_live_card() {
                *live_flag.borrow_mut() = true;
                crate::emit_live_card(update, ignore_missing_single);
                return true;
            }
            match update {
                crate::ui::UiUpdate::Replace { doc } => match crate::ui::UiModel::from_doc(*doc) {
                    Ok(model) => {
                        *model_slot.borrow_mut() = Some(model);
                        true
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "mioclip.showUI rejected UI document");
                        false
                    }
                },
                other => {
                    let mut guard = model_slot.borrow_mut();
                    let Some(model) = guard.as_mut() else {
                        return false;
                    };
                    match model.apply_update(other, ignore_missing_single) {
                        Ok(_) => true,
                        Err(e) => {
                            tracing::warn!(error = %e, "mioclip UI update rejected");
                            false
                        }
                    }
                }
            }
        })
    };

    let dispatch_show = Rc::clone(&dispatch_ui);
    let show_card_fn = Function::new(ctx.clone(), move |json_str: String| -> bool {
        match crate::ui::parse_card_doc_json(&json_str) {
            Ok(doc) => dispatch_show(crate::ui::UiUpdate::replace(doc), false),
            Err(e) => {
                tracing::warn!(error = %e, "mioclip.showUI rejected UI document");
                false
            }
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_show_ui", show_card_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let dispatch_patch = Rc::clone(&dispatch_ui);
    let patch_card_fn = Function::new(ctx.clone(), move |id: String, patch_json: String| -> bool {
        match crate::ui::normalize_single_patch_json(&id, &patch_json) {
            Ok(ops) if ops.is_empty() => true,
            Ok(ops) => dispatch_patch(
                crate::ui::UiUpdate::batch(ops, crate::ui::BatchMode::Atomic),
                true,
            ),
            Err(e) => {
                let preview: String = patch_json.chars().take(240).collect();
                tracing::warn!(
                    id = %id,
                    error = %e,
                    patch_preview = %preview,
                    "mioclip.patchUI rejected patch"
                );
                false
            }
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_patch_ui", patch_card_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let dispatch_batch = Rc::clone(&dispatch_ui);
    let patch_batch_fn = Function::new(
        ctx.clone(),
        move |ops_json: String, opts_json: String| -> bool {
            let opts = (!opts_json.trim().is_empty()).then_some(opts_json.as_str());
            match crate::ui::normalize_batch_json(&ops_json, opts) {
                Ok(upd) => dispatch_batch(upd, false),
                Err(e) => {
                    tracing::warn!(error = %e, "mioclip.patchUI batch rejected");
                    false
                }
            }
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_patch_ui_batch", patch_batch_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let dispatch_state = Rc::clone(&dispatch_ui);
    let set_state_fn = Function::new(ctx.clone(), move |val_json: String, merge: bool| -> bool {
        if val_json.len() > crate::ui::MAX_UPDATE_JSON_BYTES {
            tracing::warn!("mioclip.setUIState rejected oversized payload");
            return false;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&val_json) else {
            tracing::warn!("mioclip.setUIState invalid JSON");
            return false;
        };
        dispatch_state(
            crate::ui::UiUpdate::single_op(crate::ui::UiOp::SetState { value, merge }),
            false,
        )
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_set_ui_state", set_state_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let dispatch_toast = Rc::clone(&dispatch_ui);
    let toast_fn = Function::new(
        ctx.clone(),
        move |message: String, tone: String, duration_ms: f64| -> bool {
            let tone_opt = (!tone.trim().is_empty()).then_some(tone);
            let dur_opt = (duration_ms.is_finite() && duration_ms > 0.0)
                .then_some(duration_ms.round().clamp(800.0, 10_000.0) as u32);
            dispatch_toast(
                crate::ui::UiUpdate::single_op(crate::ui::UiOp::Toast {
                    message,
                    tone: tone_opt,
                    duration_ms: dur_opt,
                }),
                false,
            )
        },
    )
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_toast", toast_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let dispatch_push = Rc::clone(&dispatch_ui);
    let push_ui_fn = Function::new(ctx.clone(), move |json_str: String| -> bool {
        match crate::ui::parse_card_doc_json(&json_str) {
            Ok(doc) => dispatch_push(
                crate::ui::UiUpdate::single_op(crate::ui::UiOp::PushView { doc: Box::new(doc) }),
                false,
            ),
            Err(e) => {
                tracing::warn!(error = %e, "mioclip.pushUI rejected UI document");
                false
            }
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_push_ui", push_ui_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let dispatch_pop = Rc::clone(&dispatch_ui);
    let pop_ui_fn = Function::new(ctx.clone(), move || -> bool {
        dispatch_pop(
            crate::ui::UiUpdate::single_op(crate::ui::UiOp::PopView),
            false,
        )
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_pop_ui", pop_ui_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let dispatch_pop_replace = Rc::clone(&dispatch_ui);
    let pop_ui_replace_fn = Function::new(ctx.clone(), move |json_str: String| -> bool {
        match crate::ui::parse_card_doc_json(&json_str) {
            Ok(doc) => dispatch_pop_replace(
                crate::ui::UiUpdate::single_op(crate::ui::UiOp::PopAndReplace {
                    doc: Box::new(doc),
                }),
                false,
            ),
            Err(e) => {
                tracing::warn!(error = %e, "mioclip.popUI(doc) rejected UI document");
                false
            }
        }
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_pop_ui_replace", pop_ui_replace_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let settings_slot = Rc::clone(&show_settings);
    let show_settings_fn = Function::new(ctx.clone(), move || {
        *settings_slot.borrow_mut() = true;
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_show_settings", show_settings_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 8b. Native openHtml: write a self-contained HTML preview file and open in browser
    let open_html_fn = Function::new(ctx.clone(), |html: String| -> bool {
        open_temp_html(&html)
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_open_html", open_html_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    // 9. Native logger: routes console.log/warn/error to tracing + bounded diagnostic log
    let log_quota = Rc::new(std::cell::Cell::new((0usize, 0usize, false)));
    let console_scope = js_log_scope.clone();
    let log_fn = Function::new(ctx.clone(), move |level: String, msg: String| {
        let diag_level = match level.as_str() {
            "error" => {
                tracing::error!(target: "mioclip_js", "{msg}");
                "ERROR"
            }
            "warn" => {
                tracing::warn!(target: "mioclip_js", "{msg}");
                "WARN"
            }
            "debug" => {
                tracing::info!(target: "mioclip_js", "{msg}");
                "DEBUG"
            }
            _ => {
                tracing::info!(target: "mioclip_js", "{msg}");
                "INFO"
            }
        };
        if !matches!(diag_level, "WARN" | "ERROR") && !mioclip_core::diag_log::is_verbose() {
            return;
        }
        let (count, bytes, warned) = log_quota.get();
        if count >= MAX_JS_LOG_ENTRIES_PER_RUN
            || bytes.saturating_add(msg.len()) > MAX_JS_LOG_BYTES_PER_RUN
        {
            if !warned {
                log_quota.set((count, bytes, true));
                mioclip_core::diag_log::warn(
                    &console_scope,
                    "console log quota exceeded for this run; further console output suppressed",
                );
            }
            return;
        }
        log_quota.set((count + 1, bytes.saturating_add(msg.len()), false));
        mioclip_core::diag_log::log_entry(diag_level, &console_scope, &msg);
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_log", log_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let ensure_data_dir_fn = Function::new(ctx.clone(), || -> String {
        let Some((root, ext_id)) = crate::current_data_dir_target() else {
            return String::new();
        };
        let dir = crate::storage::extension_data_dir(&root, &ext_id);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::warn!(error = %e, path = %dir.display(), "failed to create extension dataDir");
            return String::new();
        }
        dir.to_string_lossy().into_owned()
    })
    .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_ensure_data_dir", ensure_data_dir_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    let ensure_cache_dir_fn = Function::new(ctx.clone(), || -> String {
            let Some((root, ext_id)) = crate::current_cache_dir_target() else {
                return String::new();
            };
            let dir = crate::storage::extension_cache_dir(&root, &ext_id);
            if let Err(e) = std::fs::create_dir_all(&dir) {
                tracing::warn!(error = %e, path = %dir.display(), "failed to create extension cacheDir");
                return String::new();
            }
            dir.to_string_lossy().into_owned()
        })
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;
    globals
        .set("__mioclip_native_ensure_cache_dir", ensure_cache_dir_fn)
        .map_err(|e| ExecError::JavaScript(e.to_string()))?;

    Ok(())
}
