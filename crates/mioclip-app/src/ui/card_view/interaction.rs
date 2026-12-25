//! Action dispatch (including `confirm`, `toast`, `pop`, `focus`, `scrollTo`),
//! native `Toast` & `Confirm` modal overlays, and the 7-level IME/keyboard priority chain.

use std::rc::Rc;

use mioclip_exec::ui::{CardActionSpec, CardEventPayload, ViewId, interpolate_template};
use nsh_base::{button, dialog, theme};
use nsh_core::prelude::*;
use serde_json::Value;

use crate::{
    i18n::t_owned,
    ui::{
        card_view::{CardCallbacks, store::CardSessionHandle},
        surface::{text_muted, text_primary},
    },
};

#[derive(Clone)]
pub(crate) struct ViewCtx {
    pub session: CardSessionHandle,
    pub view_id: ViewId,
    pub source_text: String,
    pub pinned: bool,
    pub cbs: CardCallbacks,
}

impl ViewCtx {
    pub fn execute_spec_immediate(
        &self,
        spec: &CardActionSpec,
        event_name: &str,
        component: &str,
        id: &str,
        value: Option<Value>,
        fallback_callback: bool,
    ) {
        if let Some(patch_vals) = &spec.set_values
            && !patch_vals.is_empty()
        {
            for (k, v) in patch_vals {
                self.session.set_form_value(self.view_id, k, v.clone());
            }
        }
        let vals = self.session.form_values_snapshot(self.view_id);
        let state = self.session.view_state_snapshot(self.view_id);
        if let Some(txt) = &spec.copy {
            (self.cbs.on_copy)(interpolate_template(txt, &vals, &state));
        }
        if let Some(txt) = &spec.paste {
            (self.cbs.on_paste)(interpolate_template(txt, &vals, &state));
        }
        if let Some(txt) = &spec.speak {
            (self.cbs.on_speak)(interpolate_template(txt, &vals, &state), spec.lang.clone());
        }
        if let Some(url) = &spec.audio_url {
            (self.cbs.on_audio)(interpolate_template(url, &vals, &state));
        }
        if let Some(url) = &spec.open_url {
            (self.cbs.on_open_url)(interpolate_template(url, &vals, &state));
        }
        if let Some(toast) = &spec.toast {
            let mut t = toast.clone();
            t.message = interpolate_template(&t.message, &vals, &state);
            self.session.show_toast(t);
        }
        if let Some(fid) = &spec.focus {
            self.session.focus_node(self.view_id, fid);
        }
        if let Some(sc) = &spec.scroll_to {
            self.session.scroll_node_to(self.view_id, &sc.id, &sc.to);
        }
        if spec.open_settings == Some(true) {
            (self.cbs.on_open_settings)();
        }
        if spec.pin == Some(true) {
            (self.cbs.on_pin)();
        } else if spec.detach == Some(true) {
            (self.cbs.on_detach)();
        }
        let popped = if spec.pop == Some(true) {
            self.session.pop_view_user()
        } else {
            false
        };
        if spec.close == Some(true) {
            (self.cbs.on_close)();
        }
        if spec.has_callback() || fallback_callback {
            let ev = CardEventPayload {
                event: event_name.to_owned(),
                component: component.to_owned(),
                id: id.to_owned(),
                action: spec.action.clone(),
                payload: spec.payload.clone(),
                value,
                values: vals,
                state,
                text: self.source_text.clone(),
            };
            let target_vid = if popped {
                self.session.top_view_id()
            } else {
                self.view_id
            };
            let view_gen = self.session.view_generation(target_vid);
            let source_key = format!("{component}:{id}:{event_name}");
            (self.cbs.on_event_for_view)(target_vid, view_gen, Some(source_key), ev.clone());
            (self.cbs.on_event)(ev);
        }
    }

    pub fn dispatch_spec(
        &self,
        spec: &CardActionSpec,
        event_name: &str,
        component: &str,
        id: &str,
        value: Option<Value>,
        fallback_callback: bool,
    ) {
        if let Some(confirm) = &spec.confirm {
            let ctx = self.clone();
            let spec_c = spec.clone();
            let ev_name = event_name.to_owned();
            let comp = component.to_owned();
            let nid = id.to_owned();
            let val = value;
            self.session.open_confirm(
                self.view_id,
                self.session.view_generation(self.view_id),
                confirm.clone(),
                Rc::new(move || {
                    ctx.execute_spec_immediate(
                        &spec_c,
                        &ev_name,
                        &comp,
                        &nid,
                        val.clone(),
                        fallback_callback,
                    );
                }),
            );
            return;
        }
        self.execute_spec_immediate(spec, event_name, component, id, value, fallback_callback);
    }
}

/// Registers safe window-scoped NSH keymap bindings (`on_key_with`) synchronized
/// with the active top view, Confirm modal state, `keyboardNav` containers, and
/// document `shortcuts`.
///
/// NSH automatically suppresses these bindings during active IME composition
/// (`input.composition.is_some()` in headless and OS IME on desktop platforms).
pub(crate) fn mount_card_keybindings(root_ctx: ViewCtx) -> AnyElement {
    use nsh_core::keymap::{Keystroke, OverFocused, When};

    fn safe_bind(stroke: &str, options: KeyOptions, handler: impl Fn(&str) + 'static) {
        let apple = apple_keys();
        let Ok(parsed) = Keystroke::parse_with(stroke, apple) else {
            tracing::warn!(key = %stroke, "ignoring invalid card shortcut keystroke");
            return;
        };
        if let Some(why) = parsed.reserved(os()) {
            tracing::warn!(key = %stroke, reason = %why, "ignoring reserved card shortcut");
            return;
        }
        on_key_with(stroke, options, handler);
    }

    let s = root_ctx.session.clone();
    dynamic(move || {
        let top_vid = s.top_view_id_sig.get();
        let meta = s.top_meta_sig.get();
        let confirm_pending = s.confirm_sig.get();
        let (has_nav, active_sig) = s.keyboard_nav_info(top_vid);
        let has_active_item = active_sig.is_some_and(|sig| sig.get().is_some());

        if let Some(pending) = confirm_pending {
            let s_esc = s.clone();
            let s_ent = s.clone();
            safe_bind(
                "escape",
                KeyOptions {
                    scope: KeyScope::Window,
                    when: When::Always,
                    over_focused: OverFocused::Always,
                    ..Default::default()
                },
                move |_| s_esc.dismiss_confirm(),
            );
            if !pending.spec.destructive {
                safe_bind(
                    "enter",
                    KeyOptions {
                        scope: KeyScope::Window,
                        when: When::Always,
                        over_focused: OverFocused::Never,
                        ..Default::default()
                    },
                    move |_| s_ent.confirm_accept(),
                );
            }
            return view().into_element();
        }

        // Default Escape: pop ViewStack first, otherwise close window.
        let s_esc = s.clone();
        let on_close = Rc::clone(&root_ctx.cbs.on_close);
        safe_bind(
            "escape",
            KeyOptions {
                scope: KeyScope::Window,
                when: When::Always,
                over_focused: OverFocused::Always,
                ..Default::default()
            },
            move |_| {
                if !s_esc.pop_view_user() {
                    on_close();
                }
            },
        );

        // Local keyboard navigation on direct listItem children.
        if has_nav {
            let s_down = s.clone();
            safe_bind(
                "down",
                KeyOptions {
                    scope: KeyScope::Window,
                    when: When::Always,
                    repeat: true,
                    over_focused: OverFocused::Always,
                    ..Default::default()
                },
                move |_| {
                    let _ = s_down.move_keyboard_nav(top_vid, 1);
                },
            );
            let s_up = s.clone();
            safe_bind(
                "up",
                KeyOptions {
                    scope: KeyScope::Window,
                    when: When::Always,
                    repeat: true,
                    over_focused: OverFocused::Always,
                    ..Default::default()
                },
                move |_| {
                    let _ = s_up.move_keyboard_nav(top_vid, -1);
                },
            );
            if has_active_item {
                let s_ent = s.clone();
                let ctx_ent = ViewCtx {
                    session: s.clone(),
                    view_id: top_vid,
                    source_text: root_ctx.source_text.clone(),
                    pinned: root_ctx.pinned,
                    cbs: root_ctx.cbs.clone(),
                };
                safe_bind(
                    "enter",
                    KeyOptions {
                        scope: KeyScope::Window,
                        when: When::Always,
                        over_focused: OverFocused::Always,
                        ..Default::default()
                    },
                    move |_| {
                        if let Some((item_id, spec)) = s_ent.active_list_item_press(top_vid) {
                            ctx_ent
                                .dispatch_spec(&spec, "press", "listItem", &item_id, None, false);
                        }
                    },
                );
            }
        }

        // Document-level shortcuts.
        for (raw_key, act_ref) in &meta.shortcuts {
            let norm = raw_key.trim().to_ascii_lowercase();
            if norm.is_empty() || norm == "escape" {
                continue;
            }
            let Some(spec) = meta.resolve_action(act_ref).cloned() else {
                continue;
            };
            let is_edit_reserved = matches!(
                norm.as_str(),
                "mod+c" | "mod+v" | "mod+x" | "mod+a" | "mod+z"
            );
            let has_mod_prefix = norm.contains("mod+")
                || norm.contains("ctrl+")
                || norm.contains("cmd+")
                || norm.contains("alt+");
            let (when, over_focused) = if is_edit_reserved || !has_mod_prefix {
                (When::NotEditing, OverFocused::Never)
            } else {
                (When::Always, OverFocused::Always)
            };
            let ctx_sc = ViewCtx {
                session: s.clone(),
                view_id: top_vid,
                source_text: root_ctx.source_text.clone(),
                pinned: root_ctx.pinned,
                cbs: root_ctx.cbs.clone(),
            };
            let norm_cb = norm.clone();
            safe_bind(
                &norm,
                KeyOptions {
                    scope: KeyScope::Window,
                    when,
                    over_focused,
                    ..Default::default()
                },
                move |_| {
                    ctx_sc.dispatch_spec(&spec, "shortcut", "doc", &norm_cb, None, false);
                },
            );
        }

        view().into_element()
    })
    .into_element()
}

/// Renders the native non-blocking Toast pill overlay anchored at the bottom of the card.
pub(crate) fn render_toast_overlay(session: CardSessionHandle) -> AnyElement {
    let s_chk = session.clone();
    when(
        move || s_chk.toast_sig.get().is_some(),
        move || {
            let s_bg = session.clone();
            let s_txt = session.clone();
            view()
                .test_id("card-toast")
                .pointer_events(nsh_core::PointerEvents::None)
                .absolute()
                .left(px(12.0))
                .right(px(12.0))
                .bottom(px(8.0))
                .items_center()
                .child(
                    view()
                        .px(px(12.0))
                        .py(px(5.0))
                        .rounded_full()
                        .bg(move || {
                            match s_bg
                                .toast_sig
                                .get()
                                .as_ref()
                                .and_then(|t| t.tone.as_deref())
                            {
                                Some("success" | "ok") => AdaptiveColor::rgb(0x1F8B4C, 0x229954),
                                Some("error" | "danger") => AdaptiveColor::rgb(0xD93025, 0xFF453A),
                                Some("warning" | "warn") => AdaptiveColor::rgb(0xC97A00, 0xFF9F0A),
                                _ => AdaptiveColor::rgb(0x1D1D1F, 0x3A3A3C),
                            }
                        })
                        .shadow_lg()
                        .child(
                            text(move || {
                                SharedString::from(
                                    s_txt.toast_sig.get().map(|t| t.message).unwrap_or_default(),
                                )
                            })
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(0xFFFFFF))
                            .number_of_lines(2),
                        ),
                )
        },
    )
    .into_element()
}

/// Renders the native Confirm modal overlay using NSH's semantic `dialog()` so
/// focus is scoped strictly inside the modal while open (blocking clicks and
/// Enter/Space presses on controls underneath).
pub(crate) fn render_confirm_overlay(session: CardSessionHandle) -> AnyElement {
    let s_chk = session.clone();
    when(
        move || s_chk.confirm_sig.get().is_some(),
        move || {
            let Some(pending) = session.confirm_sig.get_untracked() else {
                return view().into_element();
            };
            let cancel_lbl = pending
                .spec
                .cancel_label
                .clone()
                .map(SharedString::from)
                .unwrap_or_else(|| t_owned("取消"));
            let confirm_lbl = pending
                .spec
                .confirm_label
                .clone()
                .map(SharedString::from)
                .unwrap_or_else(|| t_owned("确定"));
            let destructive = pending.spec.destructive;
            let s_cancel_dlg = session.clone();
            let s_cancel = session.clone();
            let s_ok = session.clone();

            dialog()
                .test_id("card-confirm-modal")
                .animation(ModalAnimation::None)
                .on_cancel(move || s_cancel_dlg.dismiss_confirm())
                .flex_1()
                .relative()
                .items_center()
                .justify_center()
                .p(px(16.0))
                .child(view().absolute().inset(px(0.0)).bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.28),
                    rgb(0x000000).opacity(0.45),
                )))
                .child(
                    view()
                        .w_full()
                        .max_w(px(300.0))
                        .p(px(14.0))
                        .rounded(px(12.0))
                        .bg(AdaptiveColor::rgb(0xFFFFFF, 0x2C2C2E))
                        .border_1()
                        .border_color(move || theme().border)
                        .shadow_xl()
                        .gap(px(10.0))
                        .child(
                            text(SharedString::from(pending.spec.title))
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_primary),
                        )
                        .child(
                            text(SharedString::from(pending.spec.message))
                                .text_size(px(12.5))
                                .text_color(text_muted),
                        )
                        .child({
                            let cancel_btn = button()
                                .test_id("card-confirm-cancel")
                                .h(px(28.0))
                                .px(px(12.0))
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .rounded(px(7.0))
                                .border_1()
                                .border_color(move || theme().border)
                                .hover(|s| {
                                    s.bg(AdaptiveColor::new(
                                        rgb(0x000000).opacity(0.05),
                                        rgb(0xFFFFFF).opacity(0.10),
                                    ))
                                })
                                .on_press(move || s_cancel.dismiss_confirm())
                                .child(
                                    text(cancel_lbl)
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(text_primary),
                                );
                            let accept_btn = button()
                                .test_id("card-confirm-accept")
                                .h(px(28.0))
                                .px(px(12.0))
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .rounded(px(7.0))
                                .bg(move || {
                                    if destructive {
                                        theme().destructive
                                    } else {
                                        theme().primary
                                    }
                                })
                                .hover(|s| s.opacity(0.9))
                                .on_press(move || s_ok.confirm_accept())
                                .child(
                                    text(confirm_lbl)
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(0xFFFFFF)),
                                );
                            if destructive {
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(8.0))
                                    .child(cancel_btn)
                                    .child(accept_btn)
                            } else {
                                // Place accept first in focus order so initial dialog focus lands
                                // on Accept (Enter confirms), while rendering Cancel on the left
                                // and Accept on the right via flex_row_reverse.
                                view()
                                    .flex_row_reverse()
                                    .items_center()
                                    .justify_start()
                                    .gap(px(8.0))
                                    .child(accept_btn)
                                    .child(cancel_btn)
                            }
                        }),
                )
                .into_element()
        },
    )
    .into_element()
}
