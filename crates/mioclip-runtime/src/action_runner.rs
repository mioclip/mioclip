//! Extension action execution on dedicated background worker thread.

use mioclip_core::manifest::ProcessActionPolicy;
use mioclip_ext::keycombo::Modifiers;
use mioclip_ext::model::Step;
use mioclip_ext::requirement::Context;
use mioclip_ext::runtime::{CompiledAction, CompiledKind};

use super::types::Job;

fn direct_keystroke_step(action: &CompiledAction, policy: &ProcessActionPolicy) -> Option<Step> {
    if action.before.is_some() || action.after.is_some() {
        return None;
    }
    let CompiledKind::Builtin { command } = &action.kind else {
        return None;
    };
    let cmd = command.trim();
    if cmd.eq_ignore_ascii_case("copy") {
        (!matches!(
            policy.copy_shortcut,
            mioclip_core::manifest::CopyShortcut::None
                | mioclip_core::manifest::CopyShortcut::Unknown
        ))
        .then_some(Step::Copy)
    } else if cmd.eq_ignore_ascii_case("cut") {
        Some(Step::Cut)
    } else if cmd.eq_ignore_ascii_case("paste") {
        Some(Step::Paste)
    } else {
        None
    }
}

/// Returns `true` when invoking `action` in a deferred selection only needs to
/// forward a foreground edit shortcut (`Copy` / `Cut` / `Paste`) without waiting
/// to read clipboard bytes back into MioClip.
pub fn is_direct_keystroke_builtin(action: &CompiledAction, policy: &ProcessActionPolicy) -> bool {
    direct_keystroke_step(action, policy).is_some()
}

/// UI-visible outcome produced by executing an extension action.
#[derive(Debug, Clone, PartialEq)]
pub enum ActionFeedback {
    Result {
        text: String,
        pastable: bool,
        large: bool,
        preview: bool,
        window: mioclip_exec::BubbleWindowOpts,
    },
    Image {
        svg: Option<String>,
        data_uri: Option<String>,
        file_path: Option<String>,
        caption: String,
        width: u16,
        height: u16,
        window: mioclip_exec::BubbleWindowOpts,
    },
    Card {
        doc: Box<mioclip_exec::card::ResultCardDoc>,
    },
    OpenSettings {
        extension_id: String,
    },
    Reappear,
    Error {
        message: String,
    },
}

/// The action thread's body, split out so the borrow on the frame ends before
/// it starts.
pub fn run_job(job: Job, modifiers: Modifiers) {
    run_job_with_callbacks(job, modifiers, |_| {}, |_| {});
}

/// Executes `job` and notifies `on_ready(ok)` once any deferred selection fetch
/// and matcher evaluation have completed (`ok == false` if nothing matched or was
/// captured).
pub fn run_job_with_ready<F>(job: Job, modifiers: Modifiers, on_ready: F)
where
    F: FnOnce(bool),
{
    run_job_with_callbacks(job, modifiers, on_ready, |_| {});
}

/// Executes `job` with both deferred-readiness and UI feedback (`ShowResult` / error) callbacks.
pub fn run_job_with_callbacks<R, E>(job: Job, modifiers: Modifiers, on_ready: R, on_feedback: E)
where
    R: FnOnce(bool),
    E: FnOnce(ActionFeedback),
{
    let mut on_ready = Some(on_ready);
    let mut notify_ready = |ok: bool| {
        if let Some(cb) = on_ready.take() {
            cb(ok);
        }
    };

    let Some(offer) = job.active_offer() else {
        notify_ready(false);
        return;
    };
    let action = &offer.action;
    let effective_options: &std::collections::HashMap<String, String> = if !offer.options.is_empty()
    {
        &offer.options
    } else {
        &job.options
    };

    if job.deferred.is_some()
        && let Some(step) = direct_keystroke_step(action, &job.policy)
    {
        notify_ready(true);
        #[cfg(windows)]
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
        let app_name = job.process.strip_suffix(".exe").unwrap_or(&job.process);
        let invocation = mioclip_exec::Invocation {
            full_text: "",
            matched: "",
            html: None,
            markdown: None,
            options: effective_options,
            boolean_options: Some(&offer.boolean_options),
            number_options: Some(&offer.number_options),
            item: offer.item.as_deref(),
            modifiers,
            can_paste: job.can_paste,
            can_cut: job.can_cut,
            app_name,
            process: &job.process,
            copy_shortcut: job.policy.copy_shortcut,
            paste_shortcut: job.policy.paste_shortcut,
            paste_settle_ms: job.policy.paste_settle_ms,
        };
        match mioclip_exec::steps::before(step, &invocation) {
            Ok(()) => {
                tracing::info!(action = %action.title, ?step, "direct deferred keystroke completed")
            }
            Err(e) => {
                tracing::error!(action = %action.title, error = %e, "direct deferred keystroke failed")
            }
        }
        return;
    }

    // A deferred selection's text is read here and nowhere else. This is the
    // thread to do it on: it belongs to nothing, and the wait — which can be a
    // second when another program is sitting on the clipboard — falls after
    // the click rather than before the bar.
    let (full_text, matched, html) = match &job.deferred {
        None => (job.full_text.clone(), job.text.clone(), job.html.clone()),
        Some(process) => {
            let started = std::time::Instant::now();
            let Some((text, captured_html)) = mioclip_core::fetch_deferred_selection_with_shortcut(
                job.policy.staged_write_ms,
                job.policy.copy_shortcut,
            ) else {
                tracing::warn!("{}: could not read the selection", action.title);
                notify_ready(false);
                return;
            };
            tracing::debug!(
                took_ms = started.elapsed().as_millis() as u64,
                chars = text.chars().count(),
                has_html = captured_html.is_some(),
                text = %text,
                "read the deferred selection on click"
            );

            // The button was offered without knowing what it would act on, so
            // the requirement it carries has not been checked yet. Checking it
            // now is the difference between declining and doing the wrong
            // thing confidently — opening a search for something that was
            // never a URL, say.
            let context = Context {
                can_paste: job.can_paste,
                can_cut: job.can_cut,
                has_formatting: captured_html.is_some(),
                html: captured_html.as_deref(),
                options: effective_options,
            };
            match action.matcher.evaluate(&text, process, &context) {
                Some(hit) => (text, hit.matched, captured_html),
                None => {
                    tracing::info!("{}: does not apply to this selection", action.title);
                    notify_ready(false);
                    return;
                }
            }
        }
    };

    notify_ready(true);

    tracing::debug!(
        action = %action.title,
        matched = %matched,
        full_text = %full_text,
        options = ?effective_options,
        "executing action with payload"
    );

    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }

    let md = html.as_deref().map(mioclip_core::html_to_markdown);
    let app_name = job.process.strip_suffix(".exe").unwrap_or(&job.process);
    let invocation = mioclip_exec::Invocation {
        full_text: &full_text,
        matched: &matched,
        html: html.as_deref(),
        markdown: md.as_deref(),
        options: effective_options,
        boolean_options: Some(&offer.boolean_options),
        number_options: Some(&offer.number_options),
        item: offer.item.as_deref(),
        modifiers,
        can_paste: job.can_paste,
        can_cut: job.can_cut,
        app_name,
        // The process the selection came from, for scripts that branch on the
        // source app.
        process: &job.process,
        copy_shortcut: job.policy.copy_shortcut,
        paste_shortcut: job.policy.paste_shortcut,
        paste_settle_ms: job.policy.paste_settle_ms,
    };
    let started = std::time::Instant::now();
    let diag_scope = format!("ext:{}", offer.extension_id);
    let is_builtin = offer.extension_id.starts_with("builtin.");
    let run_result = mioclip_exec::with_extension_scope_full(
        crate::settings::storage_dir(),
        crate::settings::sync_storage_dir(),
        crate::settings::secret_storage_dir(),
        crate::settings::extension_data_dir(),
        offer.extension_id.clone(),
        || mioclip_exec::run(action, &invocation),
    );
    match run_result {
        Ok(mioclip_exec::Effect::None) => {
            tracing::info!(action = %action.title, "action completed successfully");
            if !is_builtin {
                mioclip_core::diag_log::info(
                    &diag_scope,
                    &format!(
                        "action `{}` completed ({}ms)",
                        action.title,
                        started.elapsed().as_millis()
                    ),
                );
            }
        }
        Ok(mioclip_exec::Effect::ShowResult {
            text,
            pastable,
            large,
            preview,
            window,
        }) => {
            tracing::info!(
                action = %action.title,
                chars = text.chars().count(),
                pastable,
                large,
                preview,
                "action produced UI result"
            );
            if !is_builtin {
                mioclip_core::diag_log::info(
                    &diag_scope,
                    &format!(
                        "action `{}` returned result ({} chars, {}ms)",
                        action.title,
                        text.chars().count(),
                        started.elapsed().as_millis()
                    ),
                );
            }
            on_feedback(ActionFeedback::Result {
                text,
                pastable,
                large,
                preview,
                window,
            });
        }
        Ok(mioclip_exec::Effect::ShowCard(doc)) => {
            tracing::info!(action = %action.title, "action produced declarative card");
            on_feedback(ActionFeedback::Card { doc });
        }
        Ok(mioclip_exec::Effect::ShowImage {
            svg,
            data_uri,
            file_path,
            caption,
            width,
            height,
            window,
        }) => {
            tracing::info!(
                action = %action.title,
                has_svg = svg.is_some(),
                has_data_uri = data_uri.is_some(),
                has_file_path = file_path.is_some(),
                width,
                height,
                "action produced UI image card"
            );
            if !is_builtin {
                mioclip_core::diag_log::info(
                    &diag_scope,
                    &format!(
                        "action `{}` returned image ({}ms)",
                        action.title,
                        started.elapsed().as_millis()
                    ),
                );
            }
            on_feedback(ActionFeedback::Image {
                svg,
                data_uri,
                file_path,
                caption,
                width,
                height,
                window,
            });
        }
        Ok(mioclip_exec::Effect::ShowStatus { ok: false }) => {
            tracing::info!(action = %action.title, "action requested failure status pill");
            mioclip_core::diag_log::warn(
                &diag_scope,
                &format!(
                    "action `{}` returned failure status ({}ms)",
                    action.title,
                    started.elapsed().as_millis()
                ),
            );
            on_feedback(ActionFeedback::Error {
                message: String::new(),
            });
        }
        Ok(mioclip_exec::Effect::ShowSettings) => {
            tracing::info!(action = %action.title, "action requested extension settings");
            on_feedback(ActionFeedback::OpenSettings {
                extension_id: offer.extension_id.clone(),
            });
        }
        Ok(mioclip_exec::Effect::Reappear) => {
            tracing::info!(action = %action.title, "action requested toolbar reappear");
            on_feedback(ActionFeedback::Reappear);
        }
        Ok(effect) => tracing::info!(action = %action.title, ?effect, "action returned effect"),
        Err(mioclip_exec::ExecError::Cancelled) => {
            tracing::info!(action = %action.title, "action cancelled by user");
            mioclip_core::diag_log::info(
                &diag_scope,
                &format!(
                    "action `{}` cancelled ({}ms)",
                    action.title,
                    started.elapsed().as_millis()
                ),
            );
        }
        Err(e) => {
            tracing::error!(action = %action.title, error = %e, "action execution failed");
            mioclip_core::diag_log::error(
                &diag_scope,
                &format!(
                    "action `{}` failed ({}ms): {e}",
                    action.title,
                    started.elapsed().as_millis()
                ),
            );
            on_feedback(ActionFeedback::Error {
                message: e.to_string(),
            });
        }
    }
}

/// Runs a dynamically populated action or submenu item from a PopClip JS module.
#[allow(clippy::too_many_arguments)]
pub fn run_module_action_with_callbacks<E>(
    target: &crate::types::ModuleLiveTarget,
    full_text: &str,
    matched: &str,
    html: Option<&str>,
    can_paste: bool,
    can_cut: bool,
    process: &str,
    policy: ProcessActionPolicy,
    modifiers: Modifiers,
    on_feedback: E,
) where
    E: FnOnce(ActionFeedback),
{
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }

    let md = html.map(mioclip_core::html_to_markdown);
    let app_name = process.strip_suffix(".exe").unwrap_or(process);
    let inv = mioclip_exec::Invocation {
        full_text,
        matched,
        html,
        markdown: md.as_deref(),
        options: &target.offer.options,
        boolean_options: Some(&target.offer.boolean_options),
        number_options: Some(&target.offer.number_options),
        item: target.offer.item.as_deref(),
        modifiers,
        can_paste,
        can_cut,
        app_name,
        process,
        copy_shortcut: policy.copy_shortcut,
        paste_shortcut: policy.paste_shortcut,
        paste_settle_ms: policy.paste_settle_ms,
    };
    let started = std::time::Instant::now();
    let diag_scope = format!("ext:{}", target.extension_id);
    let run_result = mioclip_exec::with_extension_scope_full(
        crate::settings::storage_dir(),
        crate::settings::sync_storage_dir(),
        crate::settings::secret_storage_dir(),
        crate::settings::extension_data_dir(),
        target.extension_id.clone(),
        || {
            mioclip_exec::module_rt::execute_module_action(
                &target.source,
                target.base.as_deref(),
                &target.action_path,
                target.after,
                target.offer.action.restore_pasteboard,
                Some(&target.offer.secret_options),
                &inv,
            )
        },
    );
    match run_result {
        Ok(mioclip_exec::Effect::ShowResult {
            text,
            pastable,
            large,
            preview,
            window,
        }) => {
            mioclip_core::diag_log::info(
                &diag_scope,
                &format!(
                    "action `{}` returned result ({} chars, {}ms)",
                    target.title,
                    text.chars().count(),
                    started.elapsed().as_millis()
                ),
            );
            on_feedback(ActionFeedback::Result {
                text,
                pastable,
                large,
                preview,
                window,
            });
        }
        Ok(mioclip_exec::Effect::ShowCard(doc)) => {
            on_feedback(ActionFeedback::Card { doc });
        }
        Ok(mioclip_exec::Effect::ShowImage {
            svg,
            data_uri,
            file_path,
            caption,
            width,
            height,
            window,
        }) => {
            mioclip_core::diag_log::info(
                &diag_scope,
                &format!(
                    "action `{}` returned image ({}ms)",
                    target.title,
                    started.elapsed().as_millis()
                ),
            );
            on_feedback(ActionFeedback::Image {
                svg,
                data_uri,
                file_path,
                caption,
                width,
                height,
                window,
            });
        }
        Ok(mioclip_exec::Effect::ShowStatus { ok: false }) => {
            mioclip_core::diag_log::warn(
                &diag_scope,
                &format!(
                    "action `{}` returned failure status ({}ms)",
                    target.title,
                    started.elapsed().as_millis()
                ),
            );
            on_feedback(ActionFeedback::Error {
                message: String::new(),
            });
        }
        Ok(mioclip_exec::Effect::ShowSettings) => {
            on_feedback(ActionFeedback::OpenSettings {
                extension_id: target.extension_id.clone(),
            });
        }
        Ok(mioclip_exec::Effect::Reappear) => {
            on_feedback(ActionFeedback::Reappear);
        }
        Ok(_) => {
            if !target.extension_id.starts_with("builtin.") {
                mioclip_core::diag_log::info(
                    &diag_scope,
                    &format!(
                        "action `{}` completed ({}ms)",
                        target.title,
                        started.elapsed().as_millis()
                    ),
                );
            }
        }
        Err(mioclip_exec::ExecError::Cancelled) => {
            tracing::info!(title = %target.title, "module action cancelled by user");
            mioclip_core::diag_log::info(
                &diag_scope,
                &format!(
                    "action `{}` cancelled ({}ms)",
                    target.title,
                    started.elapsed().as_millis()
                ),
            );
        }
        Err(e) => {
            tracing::error!(title = %target.title, error = %e, "module action failed");
            mioclip_core::diag_log::error(
                &diag_scope,
                &format!(
                    "action `{}` failed ({}ms): {e}",
                    target.title,
                    started.elapsed().as_millis()
                ),
            );
            on_feedback(ActionFeedback::Error {
                message: e.to_string(),
            });
        }
    }
}

/// Captured execution context enabling stateless re-entry into an extension's
/// `onUIAction` handler when a user interacts with a declarative UI panel.
#[derive(Clone)]
pub struct CardExecContext {
    pub extension_id: String,
    pub base_dir: Option<std::path::PathBuf>,
    pub script_source: mioclip_ext::ScriptSource,
    pub is_module: bool,
    pub options: std::sync::Arc<std::collections::HashMap<String, String>>,
    pub boolean_options: std::sync::Arc<std::collections::HashSet<String>>,
    pub number_options: std::sync::Arc<std::collections::HashSet<String>>,
    pub secret_options: std::sync::Arc<std::collections::HashSet<String>>,
    pub item: Option<serde_json::Value>,
    pub full_text: String,
    pub matched: String,
    pub can_paste: bool,
    pub can_cut: bool,
    pub process: String,
    pub policy: ProcessActionPolicy,
}

/// Dispatches a custom extension settings UI open (`event = None`) or interaction
/// (`event = Some(ev)`) statelessly to a JS module extension.
pub fn run_settings_ui_with_callbacks<E>(
    ctx: &CardExecContext,
    event: Option<&mioclip_exec::card::CardEventPayload>,
    on_feedback: E,
) where
    E: FnOnce(ActionFeedback),
{
    let app_name = ctx.process.strip_suffix(".exe").unwrap_or(&ctx.process);
    let inv = mioclip_exec::Invocation {
        full_text: &ctx.full_text,
        matched: &ctx.matched,
        html: None,
        markdown: None,
        options: &ctx.options,
        boolean_options: Some(&ctx.boolean_options),
        number_options: Some(&ctx.number_options),
        item: ctx.item.as_ref(),
        modifiers: Modifiers::default(),
        can_paste: ctx.can_paste,
        can_cut: ctx.can_cut,
        app_name,
        process: &ctx.process,
        copy_shortcut: ctx.policy.copy_shortcut,
        paste_shortcut: ctx.policy.paste_shortcut,
        paste_settle_ms: ctx.policy.paste_settle_ms,
    };
    let res = mioclip_exec::with_extension_scope_full(
        crate::settings::storage_dir(),
        crate::settings::sync_storage_dir(),
        crate::settings::secret_storage_dir(),
        crate::settings::extension_data_dir(),
        ctx.extension_id.clone(),
        || {
            mioclip_exec::module_rt::execute_module_settings_ui(
                &ctx.script_source,
                ctx.base_dir.as_deref(),
                event,
                Some(&ctx.secret_options),
                &inv,
            )
        },
    );
    match res {
        Ok(mioclip_exec::Effect::ShowCard(doc)) => on_feedback(ActionFeedback::Card { doc }),
        Ok(mioclip_exec::Effect::ShowStatus { ok: false }) => {
            on_feedback(ActionFeedback::Error {
                message: String::new(),
            });
        }
        Ok(_) => {}
        Err(mioclip_exec::ExecError::Cancelled) => {}
        Err(e) => on_feedback(ActionFeedback::Error {
            message: e.to_string(),
        }),
    }
}

/// Dispatches a card UI event back into its extension statelessly.
pub fn run_card_event_with_callbacks<E>(
    ctx: &CardExecContext,
    event: &mioclip_exec::card::CardEventPayload,
    on_feedback: E,
) where
    E: FnOnce(ActionFeedback),
{
    let app_name = ctx.process.strip_suffix(".exe").unwrap_or(&ctx.process);
    let inv = mioclip_exec::Invocation {
        full_text: &ctx.full_text,
        matched: &ctx.matched,
        html: None,
        markdown: None,
        options: &ctx.options,
        boolean_options: Some(&ctx.boolean_options),
        number_options: Some(&ctx.number_options),
        item: ctx.item.as_ref(),
        modifiers: Modifiers::default(),
        can_paste: ctx.can_paste,
        can_cut: ctx.can_cut,
        app_name,
        process: &ctx.process,
        copy_shortcut: ctx.policy.copy_shortcut,
        paste_shortcut: ctx.policy.paste_shortcut,
        paste_settle_ms: ctx.policy.paste_settle_ms,
    };
    let res = mioclip_exec::with_extension_scope_full(
        crate::settings::storage_dir(),
        crate::settings::sync_storage_dir(),
        crate::settings::secret_storage_dir(),
        crate::settings::extension_data_dir(),
        ctx.extension_id.clone(),
        || {
            if ctx.is_module {
                mioclip_exec::module_rt::execute_module_card_event(
                    &ctx.script_source,
                    ctx.base_dir.as_deref(),
                    event,
                    Some(&ctx.secret_options),
                    &inv,
                )
            } else {
                mioclip_exec::javascript::run_card_event(
                    &ctx.script_source,
                    ctx.base_dir.as_deref(),
                    None,
                    event,
                    &inv,
                )
            }
        },
    );
    match res {
        Ok(mioclip_exec::Effect::ShowCard(doc)) => on_feedback(ActionFeedback::Card { doc }),
        Ok(mioclip_exec::Effect::ShowResult {
            text,
            pastable,
            large,
            preview,
            window,
        }) => on_feedback(ActionFeedback::Result {
            text,
            pastable,
            large,
            preview,
            window,
        }),
        Ok(mioclip_exec::Effect::ShowImage {
            svg,
            data_uri,
            file_path,
            caption,
            width,
            height,
            window,
        }) => on_feedback(ActionFeedback::Image {
            svg,
            data_uri,
            file_path,
            caption,
            width,
            height,
            window,
        }),
        Ok(mioclip_exec::Effect::ShowStatus { ok: false }) => {
            on_feedback(ActionFeedback::Error {
                message: String::new(),
            });
        }
        Ok(_) => {}
        Err(mioclip_exec::ExecError::Cancelled) => {}
        Err(e) => on_feedback(ActionFeedback::Error {
            message: e.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use crate::types::Offer;
    use mioclip_core::manifest::{CopyShortcut, ProcessActionPolicy};
    use mioclip_ext::matching::Matcher;

    use super::*;

    fn builtin_action(cmd: &str, before: Option<Step>, after: Option<Step>) -> CompiledAction {
        CompiledAction {
            title: cmd.to_owned(),
            identifier: None,
            icon: None,
            matcher: Matcher::default(),
            kind: CompiledKind::Builtin {
                command: cmd.to_owned(),
            },
            before,
            after,
            stay_visible: false,
            capture_html: false,
            restore_pasteboard: false,
            from_option: None,
            icon_field: None,
            title_field: None,
            submenu_option: None,
            auto_unwrap: true,
            submenu: Vec::new(),
            base: None,
        }
    }

    #[test]
    fn direct_keystroke_builtin_matches_copy_cut_paste_only() {
        let default_policy = ProcessActionPolicy::default();
        assert!(is_direct_keystroke_builtin(
            &builtin_action("copy", None, None),
            &default_policy
        ));
        assert!(is_direct_keystroke_builtin(
            &builtin_action("Cut", None, None),
            &default_policy
        ));
        assert!(is_direct_keystroke_builtin(
            &builtin_action("paste", None, None),
            &default_policy
        ));
        assert!(!is_direct_keystroke_builtin(
            &builtin_action("upper", None, None),
            &default_policy
        ));
        assert!(!is_direct_keystroke_builtin(
            &builtin_action("copy", Some(Step::Copy), None),
            &default_policy
        ));

        let no_copy = ProcessActionPolicy {
            copy_shortcut: CopyShortcut::None,
            ..Default::default()
        };
        assert!(!is_direct_keystroke_builtin(
            &builtin_action("copy", None, None),
            &no_copy
        ));
        assert!(is_direct_keystroke_builtin(
            &builtin_action("paste", None, None),
            &no_copy
        ));
    }

    #[test]
    fn run_job_passes_html_and_markdown_to_javascript() {
        let offer = Offer {
            extension_id: "ext.html".into(),
            builtin: false,
            is_separator: false,
            custom_icon: None,
            action: CompiledAction {
                title: "HtmlDemo".into(),
                identifier: None,
                icon: None,
                matcher: Matcher::default(),
                kind: CompiledKind::JavaScript {
                    source: mioclip_ext::ScriptSource::Inline(
                        "popclip.showText(popclip.input.html + '|' + popclip.input.markdown + '|' + popclip.context.hasFormatting);".into(),
                    ),
                },
                before: None,
                after: None,
                stay_visible: false,
                capture_html: true,
                restore_pasteboard: false,
                from_option: None,
                icon_field: None,
                title_field: None,
                submenu_option: None,
                auto_unwrap: true,
                submenu: Vec::new(),
                base: None,
            },
            options: std::sync::Arc::default(),
            boolean_options: std::sync::Arc::default(),
            number_options: std::sync::Arc::default(),
            secret_options: std::sync::Arc::default(),
            item: None,
            folder_children: None,
        };
        let job = Job {
            actions: std::sync::Arc::new(vec![offer]),
            inline_offer: None,
            options: std::sync::Arc::default(),
            index: 0,
            text: "Bold".into(),
            full_text: "Bold".into(),
            html: Some("<b>Bold</b>".into()),
            deferred: None,
            process: "chrome.exe".into(),
            can_paste: true,
            can_cut: true,
            policy: ProcessActionPolicy::default(),
        };
        let mut fb = None;
        run_job_with_callbacks(job, Modifiers::default(), |_| {}, |f| fb = Some(f));
        match fb.expect("expected feedback") {
            ActionFeedback::Result { text, .. } => assert_eq!(text, "<b>Bold</b>|**Bold**|true"),
            other => panic!("unexpected feedback: {other:?}"),
        }
    }

    #[test]
    fn run_job_maps_show_settings_bare_failure_and_appear_feedback() {
        let run_script = |src: &str, after: Option<Step>| {
            let offer = Offer {
                extension_id: "ext.demo".into(),
                builtin: false,
                is_separator: false,
                custom_icon: None,
                action: CompiledAction {
                    identifier: Some("demo".into()),
                    title: "Demo".into(),
                    icon: None,
                    matcher: Matcher::default(),
                    kind: CompiledKind::JavaScript {
                        source: mioclip_ext::ScriptSource::Inline(src.into()),
                    },
                    before: None,
                    after,
                    stay_visible: false,
                    capture_html: false,
                    restore_pasteboard: false,
                    from_option: None,
                    icon_field: None,
                    title_field: None,
                    submenu_option: None,
                    auto_unwrap: true,
                    submenu: Vec::new(),
                    base: None,
                },
                options: std::sync::Arc::default(),
                boolean_options: std::sync::Arc::default(),
                number_options: std::sync::Arc::default(),
                secret_options: std::sync::Arc::default(),
                item: None,
                folder_children: None,
            };
            let job = Job {
                actions: std::sync::Arc::new(vec![offer]),
                inline_offer: None,
                options: std::sync::Arc::default(),
                index: 0,
                text: "hi".into(),
                full_text: "hi".into(),
                html: None,
                deferred: None,
                process: "notepad.exe".into(),
                can_paste: true,
                can_cut: true,
                policy: ProcessActionPolicy::default(),
            };
            let mut fb = None;
            run_job_with_callbacks(job, Modifiers::default(), |_| {}, |f| fb = Some(f));
            fb
        };

        assert_eq!(
            run_script("popclip.showSettings();", None),
            Some(ActionFeedback::OpenSettings {
                extension_id: "ext.demo".into()
            })
        );
        assert_eq!(
            run_script("popclip.showFailure();", None),
            Some(ActionFeedback::Error {
                message: String::new()
            })
        );
        assert_eq!(
            run_script("return 'ok';", Some(Step::Appear)),
            Some(ActionFeedback::Reappear)
        );
    }
}
