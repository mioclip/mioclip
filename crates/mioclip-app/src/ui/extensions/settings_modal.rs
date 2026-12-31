//! Centered PopClip-style modal dialog for extension options and folder management.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use nsh_base::{PopoverEvent, button, popover, theme};
use nsh_core::{
    element::{LinkedSignal, input, linked_signal},
    prelude::*,
};

use crate::{
    backend::{AppBackend, ExtensionAppFilterView, ExtensionItem, ExtensionSourceView},
    i18n::{t, t_owned, tf},
    ui::{
        controls::{
            SegmentedOption, apple_segmented_auto, apple_switch, button_tooltip, choice,
            icon_button, modal_dialog, wrapping_tooltip,
        },
        icon_picker::{IconPickerState, IconPickerTarget},
        icons::{IconName, icon},
        installer::InstallerController,
        preferences::ShortcutController,
        shortcut_dialog::{keycap_badges, shortcut_recorder_dialog},
        surface::{text_muted, text_primary},
    },
};

use super::{extension_glyph, extension_source_badge};

#[derive(Clone, PartialEq)]
enum ModalSubView {
    Main,
    Source(ExtensionSourceView),
    AppFilter,
}

type ActiveCustomSession = Rc<RefCell<Option<(u64, crate::ui::ui_engine::UiSessionHandle)>>>;

fn clear_custom_session(slot: &ActiveCustomSession, backend: &Rc<dyn AppBackend>) {
    if let Some((sid, _)) = slot.borrow_mut().take() {
        backend.cancel_ui_stream(sid);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn extension_settings_modal(
    ext_by_id: Memo<Rc<HashMap<String, Rc<ExtensionItem>>>>,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    on_refresh: Rc<dyn Fn()>,
    picker_state: IconPickerState,
    settings_modal_id: Signal<Option<String>>,
    drafts: Signal<HashMap<String, String>>,
    option_error: Signal<Option<String>>,
    delete_target: Signal<Option<(String, String)>>,
    on_change: crate::ui::ChangeCallback,
    on_run_command: Rc<dyn Fn(String, String, String)>,
) -> impl IntoElement {
    let subview = linked_signal(move || {
        let _ = settings_modal_id.get();
        ModalSubView::Main
    });
    let active_source_file = linked_signal(move || {
        let _ = settings_modal_id.get();
        None::<String>
    });
    let active_custom_session: ActiveCustomSession = Rc::new(RefCell::new(None));
    let last_modal_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let ext_hk_rec_open = signal(false);
    let ext_hk_rec_draft = signal(String::new());
    let ext_hk_rec_hint = signal(None::<String>);
    let ext_hk_rec_cmd = signal(String::new());
    let ext_hk_reg = signal(None::<String>);
    let ext_hk_pending = signal(false);
    let ext_hk_err = signal(None::<String>);
    let confirm_clear_local = linked_signal(move || {
        let _ = settings_modal_id.get();
        None::<(String, String, u64)>
    });
    let owner = Owner::current();

    {
        let sess_unmount = active_custom_session.clone();
        let b_unmount = backend.clone();
        cleanup(move || {
            clear_custom_session(&sess_unmount, &b_unmount);
        });
    }
    let clear_transient = {
        let sess_slot = active_custom_session.clone();
        let b_clear = backend.clone();
        move || {
            subview.set(ModalSubView::Main);
            active_source_file.set(None);
            drafts.set(HashMap::new());
            option_error.set(None);
            confirm_clear_local.set(None);
            clear_custom_session(&sess_slot, &b_clear);
        }
    };
    let close_modal = {
        let clear = clear_transient.clone();
        move || {
            settings_modal_id.set(None);
            clear();
        }
    };
    {
        let sess_eff = active_custom_session.clone();
        let b_eff = backend.clone();
        let last_id_eff = last_modal_id.clone();
        effect(move || {
            let cur = settings_modal_id.get();
            let changed = *last_id_eff.borrow() != cur;
            if changed {
                *last_id_eff.borrow_mut() = cur;
                clear_custom_session(&sess_eff, &b_eff);
                let need_clear_drafts = untracked(|| {
                    !drafts.try_get().is_none_or(|m| m.is_empty())
                        || option_error.try_get().is_some_and(|e| e.is_some())
                });
                if need_clear_drafts {
                    owner.run(|| {
                        spawn(async move {
                            let _ = drafts.try_set(HashMap::new());
                            let _ = option_error.try_set(None);
                        });
                    });
                }
            }
        });
    }

    let modal_ext: Memo<Option<Rc<ExtensionItem>>> = computed(move || {
        let target_id = settings_modal_id.get()?;
        ext_by_id.with(|m| {
            m.get(&target_id).map(|orig| {
                let mut stripped = (**orig).clone();
                // Strip volatile header-only fields so toggling enabled or changing
                // icon never tears down an active custom settingsUI session.
                stripped.app_filter = None;
                stripped.enabled = false;
                stripped.icon = None;
                stripped.custom_icon = None;
                Rc::new(stripped)
            })
        })
    });

    let on_cancel_modal = {
        let sess_cancel = active_custom_session.clone();
        let close_c = close_modal.clone();
        move || {
            if confirm_clear_local.get_untracked().is_some() {
                confirm_clear_local.set(None);
                return;
            }
            if subview.get_untracked() == ModalSubView::Main {
                let maybe_sess = sess_cancel.borrow().clone();
                if let Some((_, sess)) = maybe_sess {
                    if untracked(|| sess.confirm_sig.try_get()).flatten().is_some() {
                        sess.dismiss_confirm();
                        return;
                    }
                    if sess.pop_view_user() {
                        return;
                    }
                }
            }
            close_c();
        }
    };

    modal_dialog(
        move || settings_modal_id.get().is_some(),
        on_cancel_modal,
        move || {
            let backend = backend.clone();
            let installer = installer.clone();
            let on_refresh = on_refresh.clone();
            let on_change = on_change.clone();
            let on_run_command = on_run_command.clone();
            let sess_slot = active_custom_session.clone();
            let close_inner = close_modal.clone();
            dynamic(move || match subview.get() {
                ModalSubView::Source(src) => {
                    clear_custom_session(&sess_slot, &backend);
                    render_source_viewer_card(
                        src,
                        backend.clone(),
                        installer.clone(),
                        subview,
                        active_source_file,
                        on_change.clone(),
                    )
                    .into_element()
                }
                ModalSubView::AppFilter => {
                    clear_custom_session(&sess_slot, &backend);
                    let Some(ext_rc) = modal_ext.get() else {
                        return view().into_element();
                    };
                    let ext = (*ext_rc).clone();
                    let initial_app_filter = ext_by_id
                        .with_untracked(|m| m.get(&ext.id).and_then(|e| e.app_filter.clone()));
                    let _ = crate::i18n::language();
                    render_app_filter_card(
                        ext,
                        initial_app_filter,
                        backend.clone(),
                        subview,
                        active_source_file,
                        settings_modal_id,
                        drafts,
                        option_error,
                        on_change.clone(),
                    )
                    .into_element()
                }
                ModalSubView::Main => {
                    let Some(ext_rc) = modal_ext.get() else {
                        clear_custom_session(&sess_slot, &backend);
                        return view().into_element();
                    };
                    let ext = (*ext_rc).clone();
                    let _ = crate::i18n::language();
                    if ext.folder {
                        clear_custom_session(&sess_slot, &backend);
                        render_folder_modal_card(
                            ext,
                            picker_state,
                            subview,
                            active_source_file,
                            settings_modal_id,
                            drafts,
                            option_error,
                            on_change.clone(),
                        )
                        .into_element()
                    } else {
                        render_extension_modal_card(
                            ext,
                            ext_by_id,
                            backend.clone(),
                            installer.clone(),
                            on_refresh.clone(),
                            subview,
                            active_source_file,
                            picker_state,
                            settings_modal_id,
                            drafts,
                            option_error,
                            delete_target,
                            sess_slot.clone(),
                            Rc::new(close_inner.clone()),
                            on_change.clone(),
                            on_run_command.clone(),
                            ext_hk_rec_open,
                            ext_hk_rec_draft,
                            ext_hk_rec_hint,
                            ext_hk_rec_cmd,
                            ext_hk_reg,
                            ext_hk_pending,
                            ext_hk_err,
                            confirm_clear_local,
                        )
                        .into_element()
                    }
                }
            })
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn render_extension_modal_card(
    ext: ExtensionItem,
    ext_by_id: Memo<Rc<HashMap<String, Rc<ExtensionItem>>>>,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    on_refresh: Rc<dyn Fn()>,
    subview: LinkedSignal<ModalSubView>,
    active_source_file: LinkedSignal<Option<String>>,
    picker_state: IconPickerState,
    settings_modal_id: Signal<Option<String>>,
    drafts: Signal<HashMap<String, String>>,
    option_error: Signal<Option<String>>,
    delete_target: Signal<Option<(String, String)>>,
    active_custom_session: ActiveCustomSession,
    close_modal_cb: Rc<dyn Fn()>,
    on_change: crate::ui::ChangeCallback,
    on_run_command: Rc<dyn Fn(String, String, String)>,
    ext_hk_rec_open: Signal<bool>,
    ext_hk_rec_draft: Signal<String>,
    ext_hk_rec_hint: Signal<Option<String>>,
    ext_hk_rec_cmd: Signal<String>,
    ext_hk_reg: Signal<Option<String>>,
    ext_hk_pending: Signal<bool>,
    ext_hk_err: Signal<Option<String>>,
    confirm_clear_local: LinkedSignal<Option<(String, String, u64)>>,
) -> View {
    let live_id_icon = ext.id.clone();
    let live_id_pick = ext.id.clone();
    let live_id_sw = ext.id.clone();
    let fallback_ext_icon = ext.clone();
    let ver_caption = ext
        .version
        .as_deref()
        .filter(|v| !v.is_empty())
        .map(|v| format!("v{} · ", v.trim_start_matches(['v', 'V'])))
        .unwrap_or_default();

    let id_del = ext.id.clone();
    let name_del = ext.name.clone();
    let compact_desc = ext.has_settings_ui || !ext.fields.is_empty();
    let desc_tooltip: Option<SharedString> = if compact_desc {
        ext.description
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(t_owned)
    } else {
        None
    };
    let desc_help_btn = desc_tooltip.map(|desc| {
        button()
            .test_id("modal-desc-help")
            .accessibility_label(move || Some(SharedString::from(t("Description"))))
            .tooltip(wrapping_tooltip(desc))
            .w_8()
            .h_8()
            .items_center()
            .justify_center()
            .rounded_lg()
            .hover(|s| {
                s.bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.06),
                    rgb(0xFFFFFF).opacity(0.10),
                ))
            })
            .active(|s| s.opacity(0.6))
            .focus_visible(|s| s.bg(move || theme().muted))
            .child(icon(IconName::Info, 15.0, 1.8, move || {
                theme().muted_foreground
            }))
    });
    let sess_more = active_custom_session.clone();
    let sess_confirm_clear = active_custom_session.clone();
    let more_menu = render_more_menu_popover(
        ext.id.clone(),
        ext.name.clone(),
        ext.online,
        ext.builtin,
        ext_by_id,
        backend.clone(),
        installer.clone(),
        on_refresh,
        subview,
        settings_modal_id,
        confirm_clear_local,
        sess_more,
        option_error,
    );

    let id_toggle = ext.id.clone();
    let on_toggle = on_change.clone();

    let header = view()
        .flex_row()
        .items_center()
        .px_4()
        .py_3()
        .gap(px(10.0))
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            button()
                .test_id("modal-icon-btn")
                .accessibility_label(move || Some(t_owned("Change icon")))
                .tooltip(button_tooltip(t_owned("Change icon")))
                .w(px(32.0))
                .h(px(32.0))
                .flex_shrink_0()
                .rounded(px(8.0))
                .border_1()
                .border_color(move || theme().border)
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.04),
                    rgb(0xFFFFFF).opacity(0.08),
                ))
                .hover(|s| s.border_color(move || theme().primary.opacity(0.5)))
                .active(|s| s.opacity(0.75))
                .items_center()
                .justify_center()
                .on_press(move || {
                    let cur = ext_by_id.with_untracked(|m| m.get(&live_id_pick).cloned());
                    let src = cur.as_deref().unwrap_or(&fallback_ext_icon);
                    picker_state.open(IconPickerTarget {
                        id: src.id.clone(),
                        title: src.name.clone(),
                        icon: src.icon.clone().or_else(|| src.custom_icon.clone()),
                        custom_icon: src.custom_icon.clone(),
                        default_icon: src.default_icon.clone(),
                    });
                })
                .child(dynamic({
                    let ext_fb = ext.clone();
                    move || {
                        let cur = ext_by_id.with(|m| m.get(&live_id_icon).cloned());
                        let src = cur.as_deref().unwrap_or(&ext_fb);
                        extension_glyph(src, true, 18.0).into_element()
                    }
                })),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(2.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .min_w(px(0.0))
                        .child(
                            text(t_owned(&ext.name))
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_primary)
                                .number_of_lines(1),
                        )
                        .child(extension_source_badge(&ext)),
                )
                .child(
                    text(format!("{ver_caption}{}", ext.id))
                        .text_size(px(11.0))
                        .text_color(text_muted)
                        .number_of_lines(1),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .flex_shrink_0()
                .child(desc_help_btn)
                .child(more_menu)
                .child((!ext.builtin).then(|| {
                    icon_button(
                        IconName::Trash,
                        t_owned("Delete extension"),
                        false,
                        true,
                        false,
                        move || delete_target.set(Some((id_del.clone(), name_del.clone()))),
                    )
                    .test_id(&format!("delete-{}", ext.id))
                }))
                .child(apple_switch(
                    true,
                    t_owned(&ext.name),
                    move || ext_by_id.with(|m| m.get(&live_id_sw).is_some_and(|e| e.enabled)),
                    false,
                    move |next| on_toggle("extension", &id_toggle, next),
                ))
                .child(
                    view()
                        .w(px(1.0))
                        .h(px(16.0))
                        .mx(px(2.0))
                        .bg(move || theme().border),
                )
                .child(
                    icon_button(
                        IconName::X,
                        t_owned("Close"),
                        false,
                        false,
                        false,
                        move || {
                            settings_modal_id.set(None);
                            subview.set(ModalSubView::Main);
                            active_source_file.set(None);
                            drafts.set(HashMap::new());
                            option_error.set(None);
                        },
                    )
                    .test_id("settings-modal-close"),
                ),
        );

    let mut body_col = view().p_4().gap_3();
    if ext.entitlements.iter().any(|e| e == "clipboard") {
        body_col = body_col.child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.04),
                    rgb(0xFFFFFF).opacity(0.06),
                ))
                .child(icon(IconName::Clipboard, 13.0, 1.8, text_muted))
                .child(
                    text(|| t_owned("Permission: Clipboard monitor"))
                        .text_size(px(11.5))
                        .text_color(text_muted),
                ),
        );
    }
    if !ext.commands.is_empty() {
        body_col = body_col.child(render_host_settings_section(
            &ext,
            close_modal_cb.clone(),
            on_change.clone(),
            on_run_command,
            ext_hk_rec_open,
            ext_hk_rec_draft,
            ext_hk_rec_hint,
            ext_hk_rec_cmd,
            ext_hk_reg,
            ext_hk_pending,
            ext_hk_err,
        ));
    }
    if ext.has_settings_ui {
        body_col = body_col.child(render_custom_settings_ui(
            ext.id.clone(),
            backend.clone(),
            settings_modal_id,
            option_error,
            active_custom_session,
            close_modal_cb,
        ));
    } else {
        clear_custom_session(&active_custom_session, &backend);
    }
    let backend_confirm_clear = backend.clone();
    let inst_confirm_clear = installer.clone();
    if !ext.has_settings_ui || !ext.fields.is_empty() {
        body_col = body_col.child(super::options::render_options_panel(
            ext,
            backend,
            installer,
            picker_state,
            settings_modal_id,
            drafts,
            option_error,
            !compact_desc,
            on_change,
        ));
    }
    let body = scroll()
        .max_h(move || px((window().height.0 - 96.0).clamp(360.0, 640.0)))
        .child(body_col);

    let clear_local_dialog = modal_dialog(
        move || confirm_clear_local.get().is_some(),
        move || confirm_clear_local.set(None),
        move || {
            let Some((cid, cname, cbytes)) = confirm_clear_local.get() else {
                return view().into_element();
            };
            let b_do = backend_confirm_clear.clone();
            let inst_do = inst_confirm_clear.clone();
            let sess_do = sess_confirm_clear.clone();
            view()
                .w(px(400.0))
                .max_w(relative(0.92))
                .rounded(px(16.0))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.10),
                    rgb(0xFFFFFF).opacity(0.14),
                ))
                .bg(move || theme().popover)
                .shadow_2xl()
                .p_5()
                .gap(px(14.0))
                .child(
                    view()
                        .gap_1()
                        .child(
                            text(|| t_owned("Clear Local Data?"))
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_primary),
                        )
                        .child(
                            text(format!("{} · {}", t_owned(&cname), format_cache_bytes(cbytes)))
                                .text_size(px(11.5))
                                .text_color(text_muted)
                                .number_of_lines(1),
                        ),
                )
                .child(
                    text(|| {
                        t_owned("Permanently removes all machine-local data and files saved by this extension (such as history, favorites, and images). Synced data and secrets are not affected.")
                    })
                    .text_size(px(13.0))
                    .text_color(text_muted),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(choice(
                            None,
                            || t_owned("Cancel"),
                            false,
                            false,
                            move || confirm_clear_local.set(None),
                        ))
                        .child(
                            button()
                                .test_id("confirm-clear-local-data")
                                .accessibility_label(move || Some(t_owned("Clear")))
                                .h(px(30.0))
                                .px_3()
                                .rounded(px(8.0))
                                .items_center()
                                .justify_center()
                                .bg(AdaptiveColor::rgb(0xFF3B30, 0xFF453A))
                                .hover(|s| s.opacity(0.90))
                                .active(|s| s.opacity(0.75))
                                .on_press(move || {
                                    confirm_clear_local.set(None);
                                    match b_do.clear_extension_local_data(&cid) {
                                        Ok(0) => inst_do
                                            .set_info(t_owned("No local data").to_string()),
                                        Ok(freed) => {
                                            inst_do.set_info(format!(
                                                "{} ({})",
                                                t_owned("Local data cleared"),
                                                format_cache_bytes(freed)
                                            ));
                                            reload_active_custom_settings_ui(
                                                &sess_do,
                                                &b_do,
                                                &cid,
                                                option_error,
                                            );
                                        }
                                        Err(err) => inst_do.set_error(err),
                                    }
                                })
                                .child(
                                    text(|| t_owned("Clear"))
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(0xFFFFFF)),
                                ),
                        ),
                )
                .into_element()
        },
    );

    view()
        .test_id("ext-settings-modal")
        .child(clear_local_dialog)
        .w(px(600.0))
        .max_w(relative(0.94))
        .max_h(relative(0.92))
        .rounded(px(12.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.12),
            rgb(0xFFFFFF).opacity(0.16),
        ))
        .bg(move || theme().popover)
        .shadow_2xl()
        .overflow_hidden()
        .child(header)
        .child(body)
}

fn format_cache_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[allow(clippy::too_many_arguments)]
fn render_host_settings_section(
    ext: &ExtensionItem,
    close_modal_cb: Rc<dyn Fn()>,
    on_change: crate::ui::ChangeCallback,
    on_run_command: Rc<dyn Fn(String, String, String)>,
    ext_hk_rec_open: Signal<bool>,
    ext_hk_rec_draft: Signal<String>,
    ext_hk_rec_hint: Signal<Option<String>>,
    ext_hk_rec_cmd: Signal<String>,
    ext_hk_reg: Signal<Option<String>>,
    ext_hk_pending: Signal<bool>,
    ext_hk_err: Signal<Option<String>>,
) -> View {
    let ext_id_hk = ext.id.clone();
    let ch_hk = on_change.clone();
    let ext_hk_ctrl = ShortcutController {
        registered: ext_hk_reg,
        pending: ext_hk_pending,
        error: ext_hk_err,
        bind_fn: Rc::new(
            move |spec: String,
                  enable: bool,
                  save: bool,
                  on_done: Option<Box<dyn FnOnce(bool)>>| {
                let trimmed = spec.trim().to_owned();
                let next_val = if enable { trimmed.as_str() } else { "" };
                let cmd_id = ext_hk_rec_cmd.get_untracked();
                if save && !cmd_id.is_empty() {
                    let payload = serde_json::json!([ext_id_hk, cmd_id, next_val]).to_string();
                    ch_hk("commandHotkey", &payload, enable && !trimmed.is_empty());
                }
                let _ = ext_hk_reg.try_set(if enable && !trimmed.is_empty() {
                    Some(trimmed)
                } else {
                    None
                });
                if let Some(cb) = on_done {
                    cb(true);
                }
            },
        ),
        pause_fn: Rc::new(|| {}),
        resume_fn: Rc::new(|| {}),
    };

    let mut section = view().gap(px(6.0));
    for (idx, cmd) in ext.commands.iter().enumerate() {
        let ext_id_run = ext.id.clone();
        let cmd_id_rec = cmd.id.clone();
        let cmd_id_run = cmd.id.clone();
        let cmd_mode_run = cmd.mode.clone();
        let is_silent = cmd.mode == "silent";
        let cur_hk = cmd.hotkey.clone().unwrap_or_default();
        let cur_hk_open = cur_hk.clone();
        let cmd_title = cmd.title.clone();
        let cmd_id_toggle = cmd.id.clone();
        let ext_id_toggle = ext.id.clone();
        let ch_toggle = on_change.clone();
        let cmd_enabled_sig = signal(cmd.enabled);
        let toggle_tid = format!("ext-command-toggle-{}", cmd.id);
        let run_cb = on_run_command.clone();
        let close_for_run = close_modal_cb.clone();
        let trigger_tid = if idx == 0 {
            "ext-hotkey-recorder-trigger".to_owned()
        } else {
            format!("ext-hotkey-recorder-trigger-{}", cmd.id)
        };
        let run_tid = if idx == 0 {
            "ext-command-run".to_owned()
        } else {
            format!("ext-command-run-{}", cmd.id)
        };
        section = section.child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .px(px(12.0))
                .py(px(9.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.08),
                    rgb(0xFFFFFF).opacity(0.10),
                ))
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.025),
                    rgb(0xFFFFFF).opacity(0.04),
                ))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(move || SharedString::from(cmd_title.clone()))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(text_primary),
                        )
                        .child(
                            button()
                                .test_id(&trigger_tid)
                                .h(px(26.0))
                                .px(px(8.0))
                                .rounded(px(7.0))
                                .border_1()
                                .border_color(AdaptiveColor::new(
                                    rgb(0x000000).opacity(0.10),
                                    rgb(0xFFFFFF).opacity(0.12),
                                ))
                                .bg(AdaptiveColor::new(
                                    rgb(0xFFFFFF).opacity(0.80),
                                    rgb(0xFFFFFF).opacity(0.08),
                                ))
                                .items_center()
                                .justify_center()
                                .on_press(move || {
                                    ext_hk_rec_hint.set(None);
                                    ext_hk_rec_cmd.set(cmd_id_rec.clone());
                                    ext_hk_rec_draft.set(cur_hk_open.clone());
                                    let _ = ext_hk_reg.try_set(
                                        (!cur_hk_open.trim().is_empty())
                                            .then(|| cur_hk_open.clone()),
                                    );
                                    ext_hk_rec_open.set(true);
                                })
                                .child(if cur_hk.trim().is_empty() {
                                    text(|| SharedString::from(t("Click to record")))
                                        .text_size(px(11.5))
                                        .text_color(text_muted)
                                        .into_element()
                                } else {
                                    keycap_badges(&cur_hk, false).into_element()
                                }),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            choice(
                                Some(if is_silent {
                                    IconName::Zap
                                } else {
                                    IconName::ExternalLink
                                }),
                                move || t_owned(if is_silent { "Run" } else { "Open" }),
                                false,
                                !ext.enabled,
                                move || {
                                    close_for_run();
                                    run_cb(
                                        ext_id_run.clone(),
                                        cmd_id_run.clone(),
                                        cmd_mode_run.clone(),
                                    );
                                },
                            )
                            .test_id(&run_tid),
                        )
                        .child(view().test_id(&toggle_tid).child(apple_switch(
                            true,
                            move || t_owned("Enable command"),
                            move || cmd_enabled_sig.get(),
                            false,
                            move |next| {
                                cmd_enabled_sig.set(next);
                                let payload =
                                    serde_json::json!([ext_id_toggle, cmd_id_toggle]).to_string();
                                ch_toggle("extCommandEnabled", &payload, next);
                            },
                        ))),
                ),
        );
    }

    let has_panel_cmd = ext.commands.iter().any(|c| c.mode != "silent");
    if has_panel_cmd && !ext.lock_position_mode {
        let cur_mode_sig = signal(ext.position_mode.clone().unwrap_or_default());
        let default_label = match ext.default_position_mode.as_deref() {
            Some("remember") => "Default: Remember",
            Some("perScreen") => "Default: Per Screen",
            _ => "Default: Near Cursor",
        };
        let choices: [(&str, &str, &str); 4] = [
            ("", "Default", "ext-pos-mode-default"),
            ("cursor", "Near Cursor", "ext-pos-mode-cursor"),
            ("remember", "Remember", "ext-pos-mode-remember"),
            ("perScreen", "Per Screen", "ext-pos-mode-perscreen"),
        ];
        let mut pills = view().flex_row().items_center().gap(px(4.0)).flex_wrap();
        for (val, label_key, tid) in choices {
            let val_owned = val.to_owned();
            let ext_id_pm = ext.id.clone();
            let ch_pm = on_change.clone();
            pills = pills.child(
                choice(
                    None,
                    move || t_owned(label_key),
                    move || cur_mode_sig.get() == val_owned,
                    false,
                    {
                        let val_click = val.to_owned();
                        move || {
                            cur_mode_sig.set(val_click.clone());
                            let payload = serde_json::json!([ext_id_pm, val_click]).to_string();
                            ch_pm("extPositionMode", &payload, !val_click.is_empty());
                        }
                    },
                )
                .test_id(tid),
            );
        }
        section = section.child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .px(px(12.0))
                .py(px(9.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.08),
                    rgb(0xFFFFFF).opacity(0.10),
                ))
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.025),
                    rgb(0xFFFFFF).opacity(0.04),
                ))
                .child(
                    view()
                        .gap(px(2.0))
                        .child(
                            text(|| t_owned("Popup Position"))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(text_primary),
                        )
                        .child(
                            text(move || t_owned(default_label))
                                .text_size(px(11.0))
                                .text_color(text_muted),
                        ),
                )
                .child(pills),
        );
    }

    section.child(shortcut_recorder_dialog(
        ext_hk_rec_open,
        ext_hk_rec_draft,
        ext_hk_rec_hint,
        ext_hk_ctrl,
    ))
}

#[allow(clippy::too_many_arguments)]
fn render_more_menu_popover(
    ext_id: String,
    ext_name: String,
    online: bool,
    builtin: bool,
    ext_by_id: Memo<Rc<HashMap<String, Rc<ExtensionItem>>>>,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    on_refresh: Rc<dyn Fn()>,
    subview: LinkedSignal<ModalSubView>,
    settings_modal_id: Signal<Option<String>>,
    confirm_clear_local: LinkedSignal<Option<(String, String, u64)>>,
    active_custom_session: ActiveCustomSession,
    option_error: Signal<Option<String>>,
) -> impl IntoElement {
    let more_open = signal(false);
    let id_badge = ext_id.clone();
    let id_summary = ext_id.clone();
    let id_upd = ext_id.clone();
    let name_upd = ext_name.clone();
    let name_clear_local = ext_name;
    let id_src = ext_id.clone();
    let id_dup = ext_id.clone();
    let id_data = ext_id.clone();
    let id_clear_local = ext_id.clone();
    let id_clear = ext_id;
    let inst_upd = installer.clone();
    let backend_src = backend.clone();
    let inst_src = installer.clone();
    let backend_dup = backend.clone();
    let inst_dup = installer.clone();
    let backend_data = backend.clone();
    let backend_local_check = backend.clone();
    let backend_clear = backend;
    let inst_clear = installer;
    let inst_clear_local = inst_clear.clone();
    let refresh_dup = on_refresh;
    let refresh_data_on_open = if builtin {
        None
    } else {
        Some((
            signal(backend_data.extension_data_bytes(&id_data)),
            signal(backend_data.extension_local_data_bytes(&id_data)),
            backend_data,
            id_data,
        ))
    };

    let has_app_filter = computed(move || {
        ext_by_id.with(|m| {
            m.get(&id_badge)
                .and_then(|e| e.app_filter.as_ref())
                .is_some_and(|f| f.mode != "all" && !f.apps.is_empty())
        })
    });
    let app_filter_summary = computed(move || {
        ext_by_id.with(|m| {
            let f = m.get(&id_summary).and_then(|e| e.app_filter.as_ref())?;
            if f.mode == "all" || f.apps.is_empty() {
                return None;
            }
            let n = f.apps.len();
            Some(SharedString::from(if f.mode == "exclude" {
                tf("Excl. %{n}", &[("n", &n)])
            } else {
                tf("Only %{n}", &[("n", &n)])
            }))
        })
    });

    let trigger_btn = button()
        .test_id("modal-more-btn")
        .accessibility_label(move || Some(t_owned("More")))
        .tooltip(button_tooltip(t_owned("More")))
        .w_8()
        .h_8()
        .items_center()
        .justify_center()
        .rounded_lg()
        .hover(|s| {
            s.bg(AdaptiveColor::new(
                rgb(0x000000).opacity(0.06),
                rgb(0xFFFFFF).opacity(0.10),
            ))
        })
        .active(|s| s.opacity(0.6))
        .focus_visible(|s| s.bg(move || theme().muted))
        .child(icon(IconName::MoreHorizontal, 15.0, 1.8, move || {
            if more_open.get() || has_app_filter.get() {
                theme().primary
            } else {
                theme().muted_foreground
            }
        }));

    let mut menu = view().test_id("modal-more-menu").w_full().gap(px(2.0));
    menu = menu.child(
        button()
            .test_id("modal-app-filter")
            .w_full()
            .h(px(30.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .hover(|s| s.bg(move || theme().muted))
            .active(|s| s.opacity(0.8))
            .on_press(move || {
                more_open.set(false);
                subview.set(ModalSubView::AppFilter);
            })
            .child(icon(IconName::AppWindow, 14.0, 1.8, move || {
                if has_app_filter.get() {
                    theme().primary
                } else {
                    theme().muted_foreground
                }
            }))
            .child(
                text(|| t_owned("Active apps"))
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.5))
                    .text_color(text_primary)
                    .number_of_lines(1),
            )
            .child(when(
                move || app_filter_summary.get().is_some(),
                move || {
                    view()
                        .px(px(6.0))
                        .h(px(18.0))
                        .rounded_full()
                        .items_center()
                        .justify_center()
                        .bg(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.06),
                            rgb(0xFFFFFF).opacity(0.10),
                        ))
                        .child(
                            text(move || app_filter_summary.get().unwrap_or_default())
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || theme().primary),
                        )
                },
            ))
            .child(icon(IconName::ChevronRight, 12.0, 1.8, text_muted)),
    );

    if online {
        menu = menu.child(
            button()
                .test_id("modal-check-update")
                .w_full()
                .h(px(30.0))
                .px(px(8.0))
                .rounded(px(6.0))
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .hover(|s| s.bg(move || theme().muted))
                .active(|s| s.opacity(0.8))
                .on_press(move || {
                    more_open.set(false);
                    inst_upd.update_one(id_upd.clone(), name_upd.clone());
                })
                .child(icon(IconName::Download, 14.0, 1.8, move || {
                    theme().muted_foreground
                }))
                .child(
                    text(|| SharedString::from(t("Check for updates")))
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(12.5))
                        .text_color(text_primary)
                        .number_of_lines(1),
                ),
        );
    }

    if !builtin {
        menu = menu
            .child(
                button()
                    .test_id("modal-view-source")
                    .w_full()
                    .h(px(30.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .hover(|s| s.bg(move || theme().muted))
                    .active(|s| s.opacity(0.8))
                    .on_press(move || {
                        more_open.set(false);
                        match backend_src.extension_source(&id_src) {
                            Ok(src) => subview.set(ModalSubView::Source(src)),
                            Err(err) => inst_src.set_error(err),
                        }
                    })
                    .child(icon(IconName::Code, 14.0, 1.8, move || {
                        theme().muted_foreground
                    }))
                    .child(
                        text(|| t_owned("View source"))
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.5))
                            .text_color(text_primary)
                            .number_of_lines(1),
                    )
                    .child(icon(IconName::ChevronRight, 12.0, 1.8, text_muted)),
            )
            .child(
                button()
                    .test_id("modal-duplicate-ext")
                    .w_full()
                    .h(px(30.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .hover(|s| s.bg(move || theme().muted))
                    .active(|s| s.opacity(0.8))
                    .on_press(move || {
                        more_open.set(false);
                        match backend_dup.duplicate_extension(&id_dup) {
                            Ok(new_id) => {
                                refresh_dup();
                                settings_modal_id.set(Some(new_id));
                                inst_dup.set_info(t_owned("Extension duplicated").to_string());
                            }
                            Err(err) => inst_dup.set_error(err),
                        }
                    })
                    .child(icon(IconName::Copy, 14.0, 1.8, move || {
                        theme().muted_foreground
                    }))
                    .child(
                        text(|| t_owned("Duplicate"))
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.5))
                            .text_color(text_primary)
                            .number_of_lines(1),
                    ),
            );
        if let Some((data_bytes, local_bytes, _, _)) = refresh_data_on_open.as_ref() {
            let data_bytes = *data_bytes;
            let local_bytes = *local_bytes;
            menu = menu
                .child(
                    button()
                        .test_id("modal-clear-data")
                        .w_full()
                        .h(px(30.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .hover(|s| s.bg(move || theme().muted))
                        .active(|s| s.opacity(0.8))
                        .on_press(move || {
                            more_open.set(false);
                            match backend_clear.clear_extension_data(&id_clear) {
                                Ok(0) => inst_clear.set_info(t_owned("No cached data").to_string()),
                                Ok(freed) => {
                                    data_bytes.set(0);
                                    inst_clear.set_info(format!(
                                        "{} ({})",
                                        t_owned("Cache cleared"),
                                        format_cache_bytes(freed)
                                    ));
                                    reload_active_custom_settings_ui(
                                        &active_custom_session,
                                        &backend_clear,
                                        &id_clear,
                                        option_error,
                                    );
                                }
                                Err(err) => inst_clear.set_error(err),
                            }
                        })
                        .child(icon(IconName::Database, 14.0, 1.8, move || {
                            theme().muted_foreground
                        }))
                        .child(
                            text(|| t_owned("Clear cache"))
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(12.5))
                                .text_color(text_primary)
                                .number_of_lines(1),
                        )
                        .child(when(
                            move || data_bytes.get() > 0,
                            move || {
                                view()
                                    .px(px(6.0))
                                    .h(px(18.0))
                                    .rounded_full()
                                    .items_center()
                                    .justify_center()
                                    .bg(AdaptiveColor::new(
                                        rgb(0x000000).opacity(0.06),
                                        rgb(0xFFFFFF).opacity(0.10),
                                    ))
                                    .child(
                                        text(move || {
                                            SharedString::from(format_cache_bytes(data_bytes.get()))
                                        })
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(text_muted),
                                    )
                            },
                        )),
                )
                .child(
                    button()
                        .test_id("modal-clear-local-data")
                        .w_full()
                        .h(px(30.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .hover(|s| s.bg(move || theme().muted))
                        .active(|s| s.opacity(0.8))
                        .on_press(move || {
                            more_open.set(false);
                            let cur =
                                backend_local_check.extension_local_data_bytes(&id_clear_local);
                            local_bytes.set(cur);
                            if cur == 0 {
                                inst_clear_local.set_info(t_owned("No local data").to_string());
                            } else {
                                confirm_clear_local.set(Some((
                                    id_clear_local.clone(),
                                    name_clear_local.clone(),
                                    cur,
                                )));
                            }
                        })
                        .child(icon(IconName::Trash, 14.0, 1.8, move || {
                            theme().muted_foreground
                        }))
                        .child(
                            text(|| t_owned("Clear local data"))
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(12.5))
                                .text_color(text_primary)
                                .number_of_lines(1),
                        )
                        .child(when(
                            move || local_bytes.get() > 0,
                            move || {
                                view()
                                    .px(px(6.0))
                                    .h(px(18.0))
                                    .rounded_full()
                                    .items_center()
                                    .justify_center()
                                    .bg(AdaptiveColor::new(
                                        rgb(0x000000).opacity(0.06),
                                        rgb(0xFFFFFF).opacity(0.10),
                                    ))
                                    .child(
                                        text(move || {
                                            SharedString::from(format_cache_bytes(
                                                local_bytes.get(),
                                            ))
                                        })
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(text_muted),
                                    )
                            },
                        )),
                );
        }
    }

    popover()
        .open(move || Some(more_open.get()))
        .on_open_change(move |ev: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = ev {
                if *next && let Some((cache_sig, local_sig, b, id)) = refresh_data_on_open.as_ref()
                {
                    cache_sig.set(b.extension_data_bytes(id));
                    local_sig.set(b.extension_local_data_bytes(id));
                }
                more_open.set(*next);
            }
        })
        .placement(Placement::Bottom)
        .align(Align::End)
        .offset(px(4.0))
        .margin(px(8.0))
        .close_on_escape(true)
        .close_on_press_outside(true)
        .popup_style(|s| {
            s.w(px(216.0))
                .p(px(5.0))
                .rounded(px(10.0))
                .bg(move || theme().popover)
                .border_1()
                .border_color(move || theme().border)
                .shadow_lg()
                .overflow_hidden()
        })
        .trigger(trigger_btn)
        .child(menu)
}

#[allow(clippy::too_many_arguments)]
fn render_app_filter_card(
    ext: ExtensionItem,
    initial_app_filter: Option<ExtensionAppFilterView>,
    backend: Rc<dyn AppBackend>,
    subview: LinkedSignal<ModalSubView>,
    active_source_file: LinkedSignal<Option<String>>,
    settings_modal_id: Signal<Option<String>>,
    drafts: Signal<HashMap<String, String>>,
    option_error: Signal<Option<String>>,
    on_change: crate::ui::ChangeCallback,
) -> View {
    view()
        .test_id("ext-app-filter-view")
        .w(px(600.0))
        .max_w(relative(0.94))
        .max_h(relative(0.92))
        .rounded(px(12.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.12),
            rgb(0xFFFFFF).opacity(0.16),
        ))
        .bg(move || theme().popover)
        .shadow_2xl()
        .overflow_hidden()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            choice(
                                Some(IconName::ChevronLeft),
                                || t_owned("Back"),
                                false,
                                false,
                                move || subview.set(ModalSubView::Main),
                            )
                            .test_id("app-filter-back-btn"),
                        )
                        .child(icon(IconName::AppWindow, 15.0, 2.0, text_primary))
                        .child(
                            text(SharedString::from(format!(
                                "{} · {}",
                                t_owned("Active apps"),
                                t_owned(&ext.name)
                            )))
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary)
                            .number_of_lines(1),
                        ),
                )
                .child(
                    icon_button(IconName::X, t_owned("Close"), false, false, false, move || {
                        settings_modal_id.set(None);
                        subview.set(ModalSubView::Main);
                        active_source_file.set(None);
                        drafts.set(HashMap::new());
                        option_error.set(None);
                    })
                    .test_id("settings-modal-close"),
                ),
        )
        .child(
            scroll()
                .max_h(move || px((window().height.0 - 96.0).clamp(360.0, 640.0)))
                .child(
                view()
                    .p_4()
                    .gap_3()
                    .child(
                        text(|| {
                            SharedString::from(t("Limit this extension to specific apps, or exclude apps where it shouldn't appear."))
                        })
                        .text_size(px(12.0))
                        .text_color(text_muted),
                    )
                    .child(render_app_filter_section(
                        ext.id,
                        initial_app_filter,
                        backend,
                        on_change,
                    )),
            ),
        )
}

fn next_settings_session_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(900_000);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn reload_active_custom_settings_ui(
    active_custom_session: &ActiveCustomSession,
    backend: &Rc<dyn AppBackend>,
    ext_id: &str,
    option_error: Signal<Option<String>>,
) {
    let Some((session_id, session)) = active_custom_session.borrow().clone() else {
        return;
    };
    let view_id = session.top_view_id();
    let generation = session.view_generation(view_id);
    let rx = backend.reload_extension_settings_ui(ext_id, session_id, view_id, generation);
    let sess_chk = active_custom_session.clone();
    session.owner().run(|| {
        spawn(async move {
            while let Ok(ev) = rx.recv().await {
                let is_current = sess_chk
                    .borrow()
                    .as_ref()
                    .is_some_and(|(sid, _)| *sid == session_id);
                if !is_current {
                    break;
                }
                match ev {
                    crate::backend::UiStreamEvent::Envelope(env) => {
                        session.apply_envelope(*env);
                    }
                    crate::backend::UiStreamEvent::Error(msg) => {
                        if !msg.is_empty() {
                            let _ = option_error.try_set(Some(msg));
                        }
                    }
                    crate::backend::UiStreamEvent::Done => break,
                }
            }
        });
    });
}

fn render_custom_settings_ui(
    ext_id: String,
    backend: Rc<dyn AppBackend>,
    _settings_modal_id: Signal<Option<String>>,
    option_error: Signal<Option<String>>,
    active_custom_session: ActiveCustomSession,
    close_modal_cb: Rc<dyn Fn()>,
) -> View {
    use crate::backend::UiStreamEvent;
    use crate::ui::ui_engine::{UiCallbacks, UiSessionHandle, render_ui_session};
    use mioclip_exec::ui::{NodeCommon, UiDoc, UiNode, WindowId};

    let session_id = next_settings_session_id();
    let loading_doc = UiDoc {
        blocks: vec![UiNode::Text {
            common: NodeCommon::default(),
            text: "正在加载自定义设置界面…".to_owned(),
            tone: Some("muted".to_owned()),
            size: Some("sm".to_owned()),
            weight: None,
            mono: false,
        }],
        ..Default::default()
    };
    let session = UiSessionHandle::new(WindowId(session_id), loading_doc);
    clear_custom_session(&active_custom_session, &backend);
    *active_custom_session.borrow_mut() = Some((session_id, session.clone()));

    // Initial stateless load of `exports.settingsUI()`.
    {
        let rx = backend.open_extension_settings_ui(&ext_id, session_id);
        let sess_init = session.clone();
        let sess_chk_init = active_custom_session.clone();
        session.owner().run(|| {
            spawn(async move {
                while let Ok(ev) = rx.recv().await {
                    let is_current = sess_chk_init
                        .borrow()
                        .as_ref()
                        .is_some_and(|(sid, _)| *sid == session_id);
                    if !is_current {
                        break;
                    }
                    match ev {
                        UiStreamEvent::Envelope(env) => {
                            sess_init.apply_envelope(*env);
                        }
                        UiStreamEvent::Error(msg) => {
                            if !msg.is_empty() {
                                let _ = option_error.try_set(Some(msg));
                            }
                        }
                        UiStreamEvent::Done => break,
                    }
                }
            });
        });
    }

    let b_copy = backend.clone();
    let b_paste = backend.clone();
    let b_speak = backend.clone();
    let b_audio = backend.clone();
    let b_url = backend.clone();
    let b_ev = backend;
    let sess_ev = session.clone();
    let ext_id_ev = ext_id;

    let cbs = UiCallbacks {
        on_copy: Rc::new(move |txt| {
            let _ = b_copy.copy_text(&txt);
        }),
        on_paste: Rc::new(move |txt| {
            let _ = b_paste.paste_text(&txt);
        }),
        on_speak: Rc::new(move |txt, lang| {
            let _ = b_speak.speak_text(&txt, lang.as_deref());
        }),
        on_audio: Rc::new(move |url| {
            let _ = b_audio.play_audio_url(&url);
        }),
        on_open_url: Rc::new(move |url| {
            let _ = b_url.open_external_url(&url);
        }),
        on_close: Rc::new(move || {
            close_modal_cb();
        }),
        on_event_for_view: Rc::new(move |vid, vgen, _src, ev| {
            let rx = b_ev.dispatch_extension_settings_event(&ext_id_ev, session_id, vid, vgen, ev);
            let sess_d = sess_ev.clone();
            let sess_chk_ev = active_custom_session.clone();
            sess_ev.owner().run(|| {
                spawn(async move {
                    while let Ok(stream_ev) = rx.recv().await {
                        let is_current = sess_chk_ev
                            .borrow()
                            .as_ref()
                            .is_some_and(|(sid, _)| *sid == session_id);
                        if !is_current {
                            break;
                        }
                        match stream_ev {
                            UiStreamEvent::Envelope(env) => {
                                sess_d.apply_envelope(*env);
                            }
                            UiStreamEvent::Error(msg) => {
                                if !msg.is_empty() {
                                    let _ = option_error.try_set(Some(msg));
                                }
                            }
                            UiStreamEvent::Done => break,
                        }
                    }
                });
            });
        }),
        ..Default::default()
    };

    let s_back_vis = session.clone();
    let s_back_title = session.clone();
    let s_back_act = session.clone();
    view()
        .test_id("ext-custom-settings-ui")
        .w_full()
        .gap(px(8.0))
        .child(when(
            move || s_back_vis.stack_depth_sig.get() > 1,
            move || {
                let s_pop = s_back_act.clone();
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        button()
                            .test_id("ext-custom-settings-back")
                            .h(px(24.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(AdaptiveColor::new(
                                rgb(0xFFFFFF).opacity(0.82),
                                rgb(0xFFFFFF).opacity(0.08),
                            ))
                            .hover(|s| {
                                s.bg(AdaptiveColor::new(
                                    rgb(0x000000).opacity(0.06),
                                    rgb(0xFFFFFF).opacity(0.14),
                                ))
                            })
                            .active(|s| s.opacity(0.80))
                            .flex_row()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .on_press(move || {
                                let _ = s_pop.pop_view_user();
                            })
                            .child(icon(IconName::ChevronLeft, 13.0, 1.9, text_primary))
                            .child(
                                text(t_owned("Back"))
                                    .text_size(px(12.0))
                                    .text_color(text_primary),
                            ),
                    )
                    .child(when(
                        move || {
                            s_back_title
                                .top_meta_sig
                                .with(|m| m.title.as_deref().is_some_and(|t| !t.is_empty()))
                        },
                        move || {
                            text(move || {
                                s_back_title
                                    .top_meta_sig
                                    .with(|m| m.title.clone().unwrap_or_default())
                            })
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary)
                            .number_of_lines(1)
                        },
                    ))
            },
        ))
        .child(render_ui_session(
            session,
            String::new(),
            false,
            Some(460.0),
            cbs,
        ))
        .child(when(
            move || option_error.get().is_some(),
            move || {
                text(move || option_error.get().unwrap_or_default())
                    .text_size(px(11.5))
                    .text_color(move || theme().destructive)
            },
        ))
}

fn normalize_proc_name(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

fn render_app_filter_section(
    ext_id: String,
    initial: Option<ExtensionAppFilterView>,
    backend: Rc<dyn AppBackend>,
    on_change: crate::ui::ChangeCallback,
) -> View {
    let init_has_saved = initial
        .as_ref()
        .is_some_and(|f| matches!(f.mode.as_str(), "only" | "exclude") && !f.apps.is_empty());
    let init_mode = initial
        .as_ref()
        .map(|f| f.mode.clone())
        .filter(|m| matches!(m.as_str(), "only" | "exclude"))
        .unwrap_or_else(|| "all".to_owned());
    let init_apps = initial.map(|f| f.apps).unwrap_or_default();

    let mode = signal(init_mode);
    let apps = signal(init_apps);
    let had_saved = signal(init_has_saved);
    let draft = signal(String::new());
    let pick_open = signal(false);
    let running_list = signal(Vec::<String>::new());

    let emit = {
        let ext_id = ext_id.clone();
        let on_change = on_change.clone();
        Rc::new(move |next_mode: String, next_apps: Vec<String>| {
            if let Ok(payload) = serde_json::to_string(&(ext_id.clone(), next_mode, next_apps)) {
                on_change("extAppFilter", &payload, true);
            }
        })
    };

    let add_app = {
        let emit = emit.clone();
        Rc::new(move |raw: &str| {
            let norm = normalize_proc_name(raw);
            if norm.is_empty() {
                return;
            }
            let cur_mode = mode.get_untracked();
            let mut next_apps = apps.get_untracked();
            if next_apps.iter().any(|a| a.eq_ignore_ascii_case(&norm)) {
                draft.set(String::new());
                return;
            }
            next_apps.push(norm);
            apps.set(next_apps.clone());
            had_saved.set(true);
            draft.set(String::new());
            emit(cur_mode, next_apps);
        })
    };

    let emit_mode = emit.clone();
    let add_app_enter = add_app.clone();
    let add_app_btn = add_app.clone();
    let add_app_pick = add_app;
    let backend_pick = backend;

    view()
        .gap(px(8.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(|| t_owned("Active apps"))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_primary),
                )
                .child(dynamic(move || {
                    let _ = crate::i18n::language();
                    let emit_m = emit_mode.clone();
                    untracked(move || {
                        apple_segmented_auto(
                            true,
                            vec![
                                SegmentedOption::new("all", t_owned("All")),
                                SegmentedOption::new("only", t_owned("Only in")),
                                SegmentedOption::new("exclude", t_owned("Hide in")),
                            ],
                            move || SharedString::from(mode.get()),
                            || false,
                            move |next| {
                                let next_s = next.to_owned();
                                mode.set(next_s.clone());
                                if next_s == "all" {
                                    pick_open.set(false);
                                    apps.set(Vec::new());
                                    if had_saved.get_untracked() {
                                        had_saved.set(false);
                                        emit_m("all".to_owned(), Vec::new());
                                    }
                                } else {
                                    let cur_apps = apps.get_untracked();
                                    if !cur_apps.is_empty() {
                                        had_saved.set(true);
                                        emit_m(next_s, cur_apps);
                                    }
                                }
                            },
                        )
                    })
                })),
        )
        .child(when(
            move || mode.get() != "all",
            move || {
                let add_app_enter = add_app_enter.clone();
                let add_app_btn = add_app_btn.clone();
                let add_app_pick = add_app_pick.clone();
                let backend_toggle = backend_pick.clone();
                let emit_rm = emit.clone();

                let pick_btn = button()
                    .test_id("ext-app-filter-pick")
                    .h(px(30.0))
                    .px(px(10.0))
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(move || {
                        if pick_open.get() {
                            theme().primary
                        } else {
                            theme().border
                        }
                    })
                    .bg(move || {
                        if pick_open.get() {
                            theme().primary.opacity(0.10)
                        } else {
                            theme().card
                        }
                    })
                    .hover(|s| {
                        s.bg(move || {
                            if pick_open.get() {
                                theme().primary.opacity(0.16)
                            } else {
                                theme().muted
                            }
                        })
                    })
                    .active(|s| s.opacity(0.85))
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .accessibility_label(move || Some(t_owned("Running apps")))
                    .on_press(move || {
                        let next = !pick_open.get_untracked();
                        if next {
                            running_list.set(backend_toggle.running_apps(false));
                        }
                        pick_open.set(next);
                    })
                    .child(icon(IconName::AppWindow, 13.0, 2.0, move || {
                        if pick_open.get() {
                            theme().primary
                        } else {
                            theme().foreground
                        }
                    }))
                    .child(
                        text(|| t_owned("Running apps"))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                if pick_open.get() {
                                    theme().primary
                                } else {
                                    theme().foreground
                                }
                            }),
                    );

                let running_tray = when(
                    move || pick_open.get(),
                    move || {
                        let add_p = add_app_pick.clone();
                        view()
                            .p(px(8.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.025),
                                rgb(0xFFFFFF).opacity(0.04),
                            ))
                            .gap(px(6.0))
                            .child(dynamic(move || {
                                let list = running_list.get();
                                let cur_apps = apps.get();
                                let add_p = add_p.clone();
                                let available: Vec<String> = list
                                    .into_iter()
                                    .filter(|p| {
                                        let norm = normalize_proc_name(p);
                                        !cur_apps.iter().any(|a| a.eq_ignore_ascii_case(&norm))
                                    })
                                    .collect();
                                if available.is_empty() {
                                    return text(|| t_owned("No visible running apps"))
                                        .text_size(px(11.5))
                                        .text_color(text_muted)
                                        .into_element();
                                }
                                let mut row = view().flex_row().flex_wrap().gap(px(6.0));
                                for proc_name in available {
                                    let add_one = add_p.clone();
                                    let p_press = proc_name.clone();
                                    let p_lbl = proc_name.clone();
                                    let p_tid = format!("ext-app-pick-{proc_name}");
                                    row = row.child(
                                        button()
                                            .test_id(&p_tid)
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(3.0))
                                            .h(px(24.0))
                                            .px_2()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .bg(move || theme().card)
                                            .hover(|s| s.bg(move || theme().muted))
                                            .active(|s| s.opacity(0.75))
                                            .on_press(move || add_one(&p_press))
                                            .child(icon(IconName::Plus, 10.5, 2.2, text_muted))
                                            .child(
                                                text(p_lbl)
                                                    .text_size(px(11.0))
                                                    .font_family("monospace")
                                                    .text_color(text_primary),
                                            ),
                                    );
                                }
                                row.into_element()
                            }))
                    },
                );

                view()
                    .gap(px(8.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                input()
                                    .test_id("ext-app-filter-input")
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .h(px(30.0))
                                    .px_2p5()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .bg(move || theme().card)
                                    .text_size(px(12.0))
                                    .font_family("monospace")
                                    .text_color(move || theme().foreground)
                                    .placeholder_color(Hsla::from(rgb(0x8E8E93)))
                                    .placeholder(|| {
                                        #[cfg(target_os = "macos")]
                                        {
                                            crate::i18n::t("e.g. safari / code")
                                        }
                                        #[cfg(not(target_os = "macos"))]
                                        {
                                            t_owned("e.g. code.exe").to_string()
                                        }
                                    })
                                    .value(move || draft.get())
                                    .on_change(move |v: &str| draft.set(v.to_owned()))
                                    .on_submit(move |_: &str| {
                                        add_app_enter(&draft.get_untracked());
                                    }),
                            )
                            .child(
                                choice(
                                    None,
                                    || t_owned("Add"),
                                    false,
                                    false,
                                    move || add_app_btn(&draft.get_untracked()),
                                )
                                .test_id("ext-app-filter-add"),
                            )
                            .child(pick_btn),
                    )
                    .child(running_tray)
                    .child(when(
                        move || apps.with(Vec::is_empty),
                        || {
                            text(|| t_owned("Add at least one app to take effect"))
                                .text_size(px(11.5))
                                .text_color(text_muted)
                        },
                    ))
                    .child(when(
                        move || !apps.with(Vec::is_empty),
                        move || {
                            let emit_chip = emit_rm.clone();
                            view().flex_row().flex_wrap().gap(px(6.0)).child(each(
                                move || apps.get(),
                                |a: &String| a.clone(),
                                move |app_sig, _idx| {
                                    let emit_one = emit_chip.clone();
                                    let chip_id =
                                        format!("ext-app-chip-{}", app_sig.get_untracked());
                                    button()
                                        .test_id(&chip_id)
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(4.0))
                                        .h(px(24.0))
                                        .px_2()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .bg(move || theme().card)
                                        .hover(|s| s.bg(move || theme().muted))
                                        .active(|s| s.opacity(0.75))
                                        .on_press(move || {
                                            let rm = app_sig.get_untracked();
                                            let mut next_apps = apps.get_untracked();
                                            next_apps.retain(|a| a != &rm);
                                            let still_has = !next_apps.is_empty();
                                            apps.set(next_apps.clone());
                                            had_saved.set(still_has);
                                            emit_one(mode.get_untracked(), next_apps);
                                        })
                                        .child(
                                            text(move || SharedString::from(app_sig.get()))
                                                .text_size(px(11.0))
                                                .font_family("monospace")
                                                .text_color(text_primary),
                                        )
                                        .child(icon(IconName::X, 11.0, 2.0, text_muted))
                                },
                            ))
                        },
                    ))
            },
        ))
}

fn render_source_viewer_card(
    src: ExtensionSourceView,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    subview: LinkedSignal<ModalSubView>,
    active_source_file: LinkedSignal<Option<String>>,
    on_change: crate::ui::ChangeCallback,
) -> View {
    let files = src.files.clone();
    let initial_idx = active_source_file
        .get_untracked()
        .and_then(|name| files.iter().position(|f| f.name == name))
        .unwrap_or(0);
    let active_idx = signal(initial_idx);
    let file_contents: Vec<SharedString> = files
        .iter()
        .map(|f| SharedString::from(f.content.clone()))
        .collect();
    let snippet_opt = src.snippet.clone();
    let ext_id_reload = src.id.clone();
    let ext_id_dir = src.id.clone();
    let backend_reload = backend.clone();
    let inst_reload = installer.clone();
    let backend_dir = backend.clone();
    let inst_dir = installer.clone();
    let backend_cp = backend.clone();
    let inst_cp = installer.clone();
    let files_cp = files.clone();
    let backend_snip = backend;
    let inst_snip = installer;

    let mut tabs_row = view().flex_row().flex_wrap().gap_1();
    for (idx, f) in files.iter().enumerate() {
        let fname = f.name.clone();
        let fname_sel = fname.clone();
        tabs_row = tabs_row.child(
            choice(None, SharedString::from(fname), false, false, move || {
                active_idx.set(idx);
                active_source_file.set(Some(fname_sel.clone()));
            })
            .test_id(&format!("source-tab-{idx}"))
            .style_when(
                move || active_idx.get() == idx,
                |s| s.border_color(move || theme().primary),
            ),
        );
    }

    view()
        .test_id("ext-source-viewer")
        .w(px(640.0))
        .max_w(relative(0.94))
        .rounded(px(12.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.12),
            rgb(0xFFFFFF).opacity(0.16),
        ))
        .bg(move || theme().popover)
        .shadow_2xl()
        .overflow_hidden()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            choice(
                                Some(IconName::ChevronLeft),
                                || t_owned("Back"),
                                false,
                                false,
                                move || {
                                    active_source_file.set(None);
                                    subview.set(ModalSubView::Main);
                                },
                            )
                            .test_id("source-back-btn"),
                        )
                        .child(icon(IconName::Code, 15.0, 2.0, text_primary))
                        .child(
                            text(SharedString::from(format!(
                                "{} · {}",
                                t_owned("View source"),
                                t_owned(&src.name)
                            )))
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary)
                            .number_of_lines(1),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(
                            icon_button(
                                IconName::RotateCcw,
                                || t_owned("Reload"),
                                false,
                                false,
                                false,
                                move || {
                                    on_change("refresh", "", true);
                                    match backend_reload.extension_source(&ext_id_reload) {
                                        Ok(fresh) => {
                                            subview.set(ModalSubView::Source(fresh));
                                            inst_reload.set_info(t_owned("Reloaded").to_string());
                                        }
                                        Err(err) => inst_reload.set_error(err),
                                    }
                                },
                            )
                            .test_id("source-reload-btn"),
                        )
                        .child(
                            choice(
                                Some(IconName::Folder),
                                || t_owned("Open folder"),
                                false,
                                false,
                                move || {
                                    if let Err(err) = backend_dir.open_extension_folder(&ext_id_dir)
                                    {
                                        inst_dir.set_error(err);
                                    }
                                },
                            )
                            .test_id("source-open-dir-btn"),
                        ),
                ),
        )
        .child(
            view().p_4().gap_3().child(tabs_row).child(
                scroll()
                    .max_h(px(420.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(AdaptiveColor::new(rgb(0xF6F6F8), rgb(0x161618)))
                    .p_3()
                    .child(
                        text(move || {
                            let i = active_idx.get();
                            file_contents.get(i).cloned().unwrap_or_default()
                        })
                        .test_id("source-code-text")
                        .font_family("monospace")
                        .text_size(px(12.0))
                        .text_color(text_primary),
                    ),
            ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(move || theme().border)
                .child(
                    text(|| t_owned("Click reload after editing externally to apply"))
                        .text_size(px(11.0))
                        .text_color(text_muted)
                        .number_of_lines(1),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .flex_shrink_0()
                        .child(snippet_opt.map(|snip| {
                            choice(
                                Some(IconName::Copy),
                                || t_owned("Copy as Snippet"),
                                false,
                                false,
                                move || {
                                    if backend_snip.copy_text(&snip) {
                                        inst_snip.set_info(t_owned("Copied").to_string());
                                    }
                                },
                            )
                        }))
                        .child(choice(
                            Some(IconName::Copy),
                            || t_owned("Copy source"),
                            true,
                            false,
                            move || {
                                let i = active_idx.get_untracked();
                                if let Some(f) = files_cp.get(i)
                                    && backend_cp.copy_text(&f.content)
                                {
                                    inst_cp.set_info(t_owned("Copied").to_string());
                                }
                            },
                        )),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_folder_modal_card(
    folder: ExtensionItem,
    picker_state: IconPickerState,
    subview: LinkedSignal<ModalSubView>,
    active_source_file: LinkedSignal<Option<String>>,
    settings_modal_id: Signal<Option<String>>,
    drafts: Signal<HashMap<String, String>>,
    option_error: Signal<Option<String>>,
    on_change: crate::ui::ChangeCallback,
) -> View {
    let folder_id = folder.id.clone();
    let folder_name = folder.name.clone();
    let item_count = folder.folder_items.len();

    let picker_tgt = IconPickerTarget {
        id: folder.id.clone(),
        title: folder.name.clone(),
        icon: folder.icon.clone().or_else(|| Some("folder".into())),
        custom_icon: folder.custom_icon.clone(),
        default_icon: Some("folder".into()),
    };

    let id_del = folder_id.clone();
    let on_del = on_change.clone();
    let count_lbl = if item_count == 1 {
        tf("%{count} item", &[("count", &item_count)])
    } else {
        tf("%{count} items", &[("count", &item_count)])
    };

    let header = view()
        .flex_row()
        .items_center()
        .px_4()
        .py_3()
        .gap(px(10.0))
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            button()
                .test_id("modal-icon-btn")
                .accessibility_label(move || Some(t_owned("Change icon")))
                .tooltip(button_tooltip(t_owned("Change icon")))
                .w(px(32.0))
                .h(px(32.0))
                .flex_shrink_0()
                .rounded(px(8.0))
                .border_1()
                .border_color(move || theme().primary.opacity(0.25))
                .bg(move || theme().primary.opacity(0.10))
                .hover(|s| s.border_color(move || theme().primary.opacity(0.5)))
                .active(|s| s.opacity(0.75))
                .items_center()
                .justify_center()
                .on_press(move || picker_state.open(picker_tgt.clone()))
                .child(extension_glyph(&folder, true, 18.0)),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(2.0))
                .child(
                    text(folder_name.clone())
                        .text_size(px(14.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_primary)
                        .number_of_lines(1),
                )
                .child(
                    text(format!("{} · {count_lbl}", t("Folder")))
                        .text_size(px(11.0))
                        .text_color(text_muted),
                ),
        )
        .child(
            icon_button(
                IconName::Trash,
                SharedString::from(t("Delete folder")),
                false,
                true,
                false,
                move || {
                    settings_modal_id.set(None);
                    on_del("folderDelete", &id_del, false);
                },
            )
            .test_id(&format!("delete-{folder_id}")),
        );

    let draft_name = signal(folder_name);
    let fid_ren = folder_id.clone();
    let on_ren = on_change;

    let body_inner = view().p_4().child(
        view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                input()
                    .test_id(&format!("folder-name-{folder_id}"))
                    .flex_1()
                    .min_w(px(0.0))
                    .h(px(30.0))
                    .rounded_md()
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().card)
                    .px(px(10.0))
                    .text_size(px(12.5))
                    .text_color(move || theme().foreground)
                    .placeholder(t("Folder name"))
                    .value(move || draft_name.get())
                    .on_change(move |v: &str| draft_name.set(v.to_owned())),
            )
            .child(choice(
                None,
                || SharedString::from(t("Save name")),
                false,
                false,
                move || {
                    let val = draft_name.get_untracked();
                    if let Ok(payload) = serde_json::to_string(&(fid_ren.clone(), val)) {
                        on_ren("folderRename", &payload, true);
                    }
                },
            )),
    );

    let footer = view()
        .flex_row()
        .items_center()
        .justify_end()
        .px_4()
        .py_3()
        .gap_2()
        .border_t_1()
        .border_color(move || theme().border)
        .child(
            choice(
                None,
                || t_owned("Close"),
                false,
                false,
                move || {
                    settings_modal_id.set(None);
                    subview.set(ModalSubView::Main);
                    active_source_file.set(None);
                    drafts.set(HashMap::new());
                    option_error.set(None);
                },
            )
            .test_id("settings-modal-close"),
        );

    view()
        .test_id("ext-settings-modal")
        .w(px(380.0))
        .max_w(relative(0.92))
        .rounded(px(12.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.12),
            rgb(0xFFFFFF).opacity(0.16),
        ))
        .bg(move || theme().popover)
        .shadow_2xl()
        .overflow_hidden()
        .child(header)
        .child(body_inner)
        .child(footer)
}
