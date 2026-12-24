//! Global shortcut key-capture modal dialog & KeyEvent -> Shortcut formatter.

use nsh_base::{dialog, theme};
use nsh_core::{
    desktop::Shortcut,
    keyboard::{KeyCapture, KeyEvent},
    prelude::*,
};

use crate::{
    i18n::{t_owned, tr},
    ui::{
        controls::{choice, icon_button},
        icons::IconName,
        preferences::ShortcutController,
        surface::{text_muted, text_primary},
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutCapture {
    Clear,
    Ignore,
    NeedsModifier,
    Recorded(String),
}

fn key_token_from_code(code: &str) -> Option<String> {
    if let Some(rest) = code.strip_prefix("Key")
        && rest.len() == 1
        && rest.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return Some(rest.to_ascii_lowercase());
    }
    if let Some(rest) = code.strip_prefix("Digit")
        && rest.len() == 1
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(rest.to_owned());
    }
    if let Some(num_str) = code.strip_prefix('F')
        && !num_str.is_empty()
        && let Ok(n) = num_str.parse::<u8>()
        && (1..=24).contains(&n)
    {
        return Some(format!("f{n}"));
    }

    let mapped = match code {
        "Space" => "space",
        "Enter" | "NumpadEnter" => "enter",
        "Tab" => "tab",
        "Backspace" => "backspace",
        "Delete" => "delete",
        "Insert" => "insert",
        "Home" => "home",
        "End" => "end",
        "PageUp" => "pageup",
        "PageDown" => "pagedown",
        "ArrowUp" => "up",
        "ArrowDown" => "down",
        "ArrowLeft" => "left",
        "ArrowRight" => "right",
        "PrintScreen" => "printscreen",
        "Minus" => "-",
        "Equal" => "plus",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backslash" => "\\",
        "Semicolon" => ";",
        "Quote" => "'",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Backquote" => "`",
        _ => return None,
    };
    Some(mapped.to_owned())
}

fn key_token_from_key(key: &str) -> Option<String> {
    let lower = key.trim().to_ascii_lowercase();
    if let Some(num_str) = lower.strip_prefix('f')
        && let Ok(n) = num_str.parse::<u8>()
        && (1..=24).contains(&n)
    {
        return Some(lower);
    }
    let mapped = match key {
        " " | "Spacebar" | "Space" => return Some("space".to_owned()),
        "Enter" => "enter",
        "Tab" => "tab",
        "Backspace" => "backspace",
        "Delete" => "delete",
        "Insert" => "insert",
        "Home" => "home",
        "End" => "end",
        "PageUp" => "pageup",
        "PageDown" => "pagedown",
        "ArrowUp" => "up",
        "ArrowDown" => "down",
        "ArrowLeft" => "left",
        "ArrowRight" => "right",
        "PrintScreen" => "printscreen",
        "=" => "plus",
        _ => {
            if key.len() == 1 && key.is_ascii() {
                let ch = key.chars().next()?;
                if !ch.is_ascii_control() {
                    return Some(ch.to_ascii_lowercase().to_string());
                }
            }
            return None;
        }
    };
    Some(mapped.to_owned())
}

pub fn key_event_to_shortcut(ev: &KeyEvent) -> ShortcutCapture {
    if ev.repeat || ev.is_composing {
        return ShortcutCapture::Ignore;
    }

    if ev.key.as_ref() == "Escape" || ev.code.as_ref() == "Escape" {
        if !ev.modifiers.ctrl && !ev.modifiers.alt && !ev.modifiers.shift && !ev.modifiers.cmd {
            return ShortcutCapture::Clear;
        }
        return ShortcutCapture::Ignore;
    }

    if matches!(
        ev.key.as_ref(),
        "Control"
            | "Shift"
            | "Alt"
            | "Meta"
            | "OS"
            | "AltGraph"
            | "CapsLock"
            | "NumLock"
            | "ScrollLock"
            | "Unidentified"
    ) || matches!(
        ev.code.as_ref(),
        "ControlLeft"
            | "ControlRight"
            | "ShiftLeft"
            | "ShiftRight"
            | "AltLeft"
            | "AltRight"
            | "MetaLeft"
            | "MetaRight"
            | "CapsLock"
            | "NumLock"
            | "ScrollLock"
    ) {
        return ShortcutCapture::Ignore;
    }

    let token =
        key_token_from_code(ev.code.as_ref()).or_else(|| key_token_from_key(ev.key.as_ref()));
    let Some(key_tok) = token else {
        return ShortcutCapture::Ignore;
    };

    let is_fn_key = key_tok
        .strip_prefix('f')
        .and_then(|s| s.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n));

    if !(ev.modifiers.ctrl || ev.modifiers.alt || ev.modifiers.cmd || is_fn_key) {
        return ShortcutCapture::NeedsModifier;
    }

    let mut parts: Vec<&str> = Vec::new();
    if ev.modifiers.ctrl {
        parts.push("ctrl");
    }
    if ev.modifiers.alt {
        parts.push("alt");
    }
    if ev.modifiers.shift {
        parts.push("shift");
    }
    if ev.modifiers.cmd {
        parts.push("win");
    }
    parts.push(&key_tok);

    let spec = parts.join("+");
    match Shortcut::parse(&spec, false) {
        Ok(parsed) => ShortcutCapture::Recorded(parsed.label()),
        Err(_) => ShortcutCapture::Ignore,
    }
}

pub fn shortcut_tokens(spec: &str) -> Vec<String> {
    spec.split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn keycap_badges(spec: &str, large: bool) -> View {
    let tokens = shortcut_tokens(spec);
    let mut row = view()
        .flex_row()
        .items_center()
        .gap(px(if large { 6.0 } else { 4.0 }));
    for (idx, tok) in tokens.into_iter().enumerate() {
        if idx > 0 {
            row = row.child(
                text("+")
                    .text_size(px(if large { 13.0 } else { 11.0 }))
                    .text_color(text_muted),
            );
        }
        row = row.child(
            view()
                .h(px(if large { 32.0 } else { 22.0 }))
                .min_w(px(if large { 34.0 } else { 22.0 }))
                .px(px(if large { 10.0 } else { 7.0 }))
                .rounded(px(if large { 7.0 } else { 5.0 }))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.12),
                    rgb(0xFFFFFF).opacity(0.16),
                ))
                .bg(AdaptiveColor::new(
                    rgb(0xFFFFFF),
                    rgb(0xFFFFFF).opacity(0.09),
                ))
                .shadow_2xs()
                .items_center()
                .justify_center()
                .child(
                    text({
                        #[cfg(target_os = "macos")]
                        let display = match tok.as_str() {
                            "Win" | "Cmd" | "Command" => "⌘".to_owned(),
                            "Alt" | "Opt" | "Option" => "⌥".to_owned(),
                            "Ctrl" | "Control" => "⌃".to_owned(),
                            "Shift" => "⇧".to_owned(),
                            _ => tok,
                        };
                        #[cfg(not(target_os = "macos"))]
                        let display = tok;
                        display
                    })
                    .text_size(px(if large { 13.5 } else { 11.5 }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .font_family("monospace")
                    .text_color(text_primary),
                ),
        );
    }
    row
}

pub fn shortcut_recorder_dialog(
    open: Signal<bool>,
    recorded: Signal<String>,
    hint: Signal<Option<String>>,
    shortcut: ShortcutController,
) -> impl IntoElement {
    let owner = Owner::current();
    when(
        move || open.get(),
        move || {
            let pad_ref = element_ref();

            pad_ref.focus();
            owner.run(|| {
                spawn(async move {
                    timer(std::time::Duration::from_millis(20)).await;
                    pad_ref.focus();
                });
            });

            let hk_close = shortcut.clone();
            let cancel_and_close = move || {
                open.set(false);
                hint.set(None);
                hk_close.error.set(None);
                hk_close.resume_after_cancel();
            };

            let hk_esc = shortcut.clone();
            let hk_clr = shortcut.clone();
            let hk_key = shortcut.clone();
            let hk_dis = shortcut.clone();
            let hk_ok = shortcut.clone();
            let hk_err_vis = shortcut.clone();
            let hk_err_txt = shortcut.clone();

            let close_x = cancel_and_close.clone();
            let close_btn = cancel_and_close.clone();
            let close_bg = cancel_and_close;

            dialog()
            .animation(ModalAnimation::Fade)
            .on_cancel(move || {
                recorded.set(String::new());
                hint.set(None);
                hk_esc.error.set(None);
                pad_ref.focus();
            })
            .flex_1()
            .relative()
            .items_center()
            .justify_center()
            .child(
                view()
                    .absolute()
                    .inset(px(0.0))
                    .bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.30),
                        rgb(0x000000).opacity(0.45),
                    ))
                    .on_press(close_bg),
            )
            .child(
                view()
                    .pointer_events(PointerEvents::BoxNone)
                    .w_full()
                    .h_full()
                    .items_center()
                    .justify_center()
                    .child(
                        view()
                            .w(px(420.0))
                            .max_w(relative(0.92))
                            .rounded(px(16.0))
                            .border_1()
                            .border_color(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.10),
                                rgb(0xFFFFFF).opacity(0.14),
                            ))
                            .bg(move || theme().popover)
                            .shadow_2xl()
                            .overflow_hidden()
                            .child(
                                view()
                                    .px_5()
                                    .pt_4()
                                    .pb(px(14.0))
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .gap(px(2.0))
                                            .child(
                                                text(|| {
                                                    SharedString::from(tr(
                                                        "设置全局快捷键",
                                                        "Set Global Shortcut",
                                                    ))
                                                })
                                                .text_size(px(15.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(text_primary),
                                            )
                                            .child(
                                                text(|| {
                                                    SharedString::from(tr(
                                                        "请直接按下组合键，按 Esc 清空",
                                                        "Press a key combination, or Esc to clear",
                                                    ))
                                                })
                                                .text_size(px(12.0))
                                                .text_color(text_muted),
                                            ),
                                    )
                                    .child(icon_button(
                                        IconName::X,
                                        move || t_owned("取消"),
                                        false,
                                        false,
                                        false,
                                        close_x,
                                    )),
                            )
                            .child(view().h(px(1.0)).bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.06),
                                rgb(0xFFFFFF).opacity(0.08),
                            )))
                            .child(
                                view()
                                    .px_5()
                                    .py_5()
                                    .gap_3()
                                    .child(
                                        view()
                                            .role(AccessibilityRole::Button)
                                            .accessible(true)
                                            .test_id("hotkey-recorder-pad")
                                            .element_ref(&pad_ref)
                                            .focusable(true)
                                            .capture_keys(KeyCapture::All)
                                            .on_press(move || pad_ref.focus())
                                            .on_key_down(move |ev: &KeyEvent| {
                                                hk_key.error.set(None);
                                                match key_event_to_shortcut(ev) {
                                                    ShortcutCapture::Clear => {
                                                        recorded.set(String::new());
                                                        hint.set(None);
                                                    }
                                                    ShortcutCapture::NeedsModifier => {
                                                        #[cfg(target_os = "macos")]
                                                        let msg = tr(
                                                            "请至少包含 Command、Control 或 Option 修饰键",
                                                            "Include Command, Control, or Option modifier",
                                                        );
                                                        #[cfg(not(target_os = "macos"))]
                                                        let msg = tr(
                                                            "请至少包含 Ctrl、Alt 或 Win 修饰键",
                                                            "Include Ctrl, Alt, or Win modifier",
                                                        );
                                                        hint.set(Some(msg.to_owned()));
                                                    }
                                                    ShortcutCapture::Recorded(label) => {
                                                        hint.set(None);
                                                        recorded.set(label);
                                                    }
                                                    ShortcutCapture::Ignore => {}
                                                }
                                            })
                                            .min_h(px(92.0))
                                            .w_full()
                                            .px_4()
                                            .py_3()
                                            .rounded(px(12.0))
                                            .border(px(1.5))
                                            .border_color(move || theme().primary.opacity(0.55))
                                            .bg(move || theme().background)
                                            .items_center()
                                            .justify_center()
                                            .gap_2()
                                            .child(dynamic(move || {
                                                let cur = recorded.get();
                                                let _ = crate::i18n::language();
                                                untracked(|| {
                                                    if cur.trim().is_empty() {
                                                        view()
                                                            .items_center()
                                                            .gap_1()
                                                            .child(
                                                                text(|| {
                                                                    SharedString::from(tr(
                                                                        "等待按键输入…",
                                                                        "Waiting for shortcut…",
                                                                    ))
                                                                })
                                                                .text_size(px(14.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(move || theme().primary),
                                                            )
                                                            .child(
                                                                text(|| {
                                                                    #[cfg(target_os = "macos")]
                                                                    let example = tr(
                                                                        "例如 ⌘ + ⌥ + Q",
                                                                        "e.g. ⌘ + ⌥ + Q",
                                                                    );
                                                                    #[cfg(not(target_os = "macos"))]
                                                                    let example = tr(
                                                                        "例如 Ctrl + Alt + Q",
                                                                        "e.g. Ctrl + Alt + Q",
                                                                    );
                                                                    SharedString::from(example)
                                                                })
                                                                .text_size(px(12.0))
                                                                .text_color(text_muted),
                                                            )
                                                            .into_element()
                                                    } else {
                                                        view()
                                                            .items_center()
                                                            .gap_2()
                                                            .child(keycap_badges(&cur, true))
                                                            .child(
                                                                text(|| {
                                                                    SharedString::from(tr(
                                                                        "按下新组合键可替换，按 Esc 清空",
                                                                        "Press another combo to replace, or Esc to clear",
                                                                    ))
                                                                })
                                                                .text_size(px(11.5))
                                                                .text_color(text_muted),
                                                            )
                                                            .into_element()
                                                    }
                                                })
                                            })),
                                    )
                                    .child(when(
                                        move || {
                                            hint.get().is_some()
                                                || hk_err_vis.error.get().is_some()
                                        },
                                        move || {
                                            let he = hk_err_txt.clone();
                                            text(move || {
                                                SharedString::from(
                                                    he.error
                                                        .get()
                                                        .or_else(|| hint.get())
                                                        .unwrap_or_default(),
                                                )
                                            })
                                            .text_size(px(12.0))
                                            .text_color(move || theme().destructive)
                                        },
                                    )),
                            )
                            .child(
                                view()
                                    .px_5()
                                    .py(px(14.0))
                                    .border_t_1()
                                    .border_color(AdaptiveColor::new(
                                        rgb(0x000000).opacity(0.06),
                                        rgb(0xFFFFFF).opacity(0.08),
                                    ))
                                    .bg(AdaptiveColor::new(
                                        rgb(0x000000).opacity(0.015),
                                        rgb(0xFFFFFF).opacity(0.02),
                                    ))
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(choice(
                                        Some(IconName::Trash),
                                        move || SharedString::from(tr("清理", "Clear")),
                                        false,
                                        move || recorded.get().is_empty(),
                                        move || {
                                            recorded.set(String::new());
                                            hint.set(None);
                                            hk_clr.error.set(None);
                                            pad_ref.focus();
                                        },
                                    ))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(choice(
                                                None,
                                                || t_owned("取消"),
                                                false,
                                                false,
                                                close_btn,
                                            ))
                                            .child(choice(
                                                None,
                                                move || SharedString::from(tr("确认", "Confirm")),
                                                true,
                                                move || hk_dis.pending.get(),
                                                move || {
                                                    hint.set(None);
                                                    let cur = recorded.get_untracked();
                                                    let trimmed = cur.trim().to_owned();
                                                    if trimmed.is_empty() {
                                                        hk_ok.bind_with_cb(
                                                            "",
                                                            false,
                                                            true,
                                                            Some(Box::new(move |ok| {
                                                                if ok {
                                                                    let _ = open.try_set(false);
                                                                }
                                                            })),
                                                        );
                                                    } else {
                                                        hk_ok.bind_with_cb(
                                                            trimmed,
                                                            true,
                                                            true,
                                                            Some(Box::new(move |ok| {
                                                                if ok {
                                                                    let _ = open.try_set(false);
                                                                }
                                                            })),
                                                        );
                                                    }
                                                },
                                            )),
                                    ),
                            ),
                    ),
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use nsh_core::keymap::Modifiers;

    use super::*;

    fn mk_key(key: &str, code: &str, modifiers: Modifiers) -> KeyEvent {
        let mut ev = KeyEvent::default();
        ev.key = SharedString::from(key.to_owned());
        ev.code = SharedString::from(code.to_owned());
        ev.modifiers = modifiers;
        ev
    }

    #[test]
    fn converts_combos_function_keys_escape_and_invalid_bare_keys() {
        assert_eq!(
            key_event_to_shortcut(&mk_key(
                "q",
                "KeyQ",
                Modifiers {
                    ctrl: true,
                    alt: true,
                    ..Default::default()
                }
            )),
            ShortcutCapture::Recorded("Ctrl+Alt+Q".to_owned())
        );

        assert_eq!(
            key_event_to_shortcut(&mk_key(
                " ",
                "Space",
                Modifiers {
                    ctrl: true,
                    shift: true,
                    ..Default::default()
                }
            )),
            ShortcutCapture::Recorded("Ctrl+Shift+Space".to_owned())
        );

        assert_eq!(
            key_event_to_shortcut(&mk_key(
                "F1",
                "F1",
                Modifiers {
                    alt: true,
                    ..Default::default()
                }
            )),
            ShortcutCapture::Recorded("Alt+F1".to_owned())
        );

        assert_eq!(
            key_event_to_shortcut(&mk_key("Escape", "Escape", Modifiers::default())),
            ShortcutCapture::Clear
        );

        assert_eq!(
            key_event_to_shortcut(&mk_key(
                "Q",
                "KeyQ",
                Modifiers {
                    shift: true,
                    ..Default::default()
                }
            )),
            ShortcutCapture::NeedsModifier
        );

        assert_eq!(
            key_event_to_shortcut(&mk_key(
                "Control",
                "ControlLeft",
                Modifiers {
                    ctrl: true,
                    ..Default::default()
                }
            )),
            ShortcutCapture::Ignore
        );

        let mut rep = mk_key(
            "q",
            "KeyQ",
            Modifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        rep.repeat = true;
        assert_eq!(key_event_to_shortcut(&rep), ShortcutCapture::Ignore);
    }
}
