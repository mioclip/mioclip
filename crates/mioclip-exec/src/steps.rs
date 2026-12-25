//! `before` and `after` steps.
//!
//! An action rarely stands alone. `before: copy` puts the selection where a
//! script can read it; `after: paste-result` puts the script's answer back
//! where the user was typing. PopClip's whole "replace what I selected" idiom
//! is these two strings, and nothing else.
//!
//! Only the steps that touch the clipboard or the keyboard run here. The four
//! that need a window — showing a result, showing a tick, making the bar
//! reappear — come back as an [`Effect`] for the UI thread to carry out, since
//! this code runs on a worker.

use std::thread::sleep;
use std::time::Duration;

use mioclip_core::capture::clipboard::{self, ClipboardBackup};
use mioclip_core::manifest::{CopyShortcut, PasteShortcut};
use mioclip_ext::keycombo::{Chord, Key, KeyStep, Modifiers};
use mioclip_ext::model::Step;

use crate::send;
use crate::{Effect, ExecError, Invocation};

/// Windows virtual key code for the Insert key (matches `mioclip-ext::keycombo`).
const VK_INSERT: u16 = 0x2D;

/// How long a result stays readable in a result window, in characters.
/// PopClip's number; long enough to recognise, short enough not to be a
/// document viewer.
const PREVIEW_LIMIT: usize = 160;

/// Default settle delay before restoring the clipboard after injecting a paste keystroke.
const PASTE_SETTLE: Duration = Duration::from_millis(150);

/// Primary edit chord: `Cmd+X/C/V` on macOS, `Ctrl+X/C/V` on Windows/Linux.
fn edit_chord(ch: char) -> KeyStep {
    #[cfg(target_os = "macos")]
    let modifiers = Modifiers {
        win: true,
        ..Modifiers::default()
    };
    #[cfg(not(target_os = "macos"))]
    let modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    KeyStep::Press(Chord {
        modifiers,
        key: Key::Char(ch),
    })
}

/// Converts a rule-configured [`CopyShortcut`] into the corresponding [`KeyStep`].
pub fn copy_chord(shortcut: CopyShortcut) -> Option<KeyStep> {
    match shortcut {
        CopyShortcut::None | CopyShortcut::Unknown => None,
        CopyShortcut::CtrlC => Some(edit_chord('c')),
        CopyShortcut::CtrlInsert => Some(KeyStep::Press(Chord {
            modifiers: Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
            key: Key::Vk(VK_INSERT),
        })),
        CopyShortcut::CtrlShiftC => Some(KeyStep::Press(Chord {
            modifiers: Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::default()
            },
            key: Key::Char('c'),
        })),
    }
}

/// Converts a rule-configured [`PasteShortcut`] into the corresponding [`KeyStep`].
pub fn paste_chord(shortcut: PasteShortcut) -> KeyStep {
    match shortcut {
        PasteShortcut::CtrlV | PasteShortcut::Unknown => edit_chord('v'),
        PasteShortcut::ShiftInsert => KeyStep::Press(Chord {
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            key: Key::Vk(VK_INSERT),
        }),
        PasteShortcut::CtrlShiftV => KeyStep::Press(Chord {
            modifiers: Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::default()
            },
            key: Key::Char('v'),
        }),
    }
}

fn paste_settle_delay(inv: &Invocation<'_>) -> Duration {
    inv.paste_settle_ms
        .map(|ms| Duration::from_millis(ms.clamp(10, 2_000) as u64))
        .unwrap_or(PASTE_SETTLE)
}

fn press_copy(inv: &Invocation<'_>) {
    if let Some(chord) = copy_chord(inv.copy_shortcut) {
        send::play(&[chord]);
    }
}

fn press_paste(inv: &Invocation<'_>) {
    send::play(&[paste_chord(inv.paste_shortcut)]);
}

fn press(ch: char) {
    send::play(&[edit_chord(ch)]);
}

/// Run a `before` step using invocation-supplied window shortcuts.
pub fn before(step: Step, inv: &Invocation<'_>) -> Result<(), ExecError> {
    match step {
        Step::Cut => press('x'),
        Step::Copy => press_copy(inv),
        Step::Paste => press_paste(inv),
        Step::PastePlain => paste_plain(inv),
        // Unreachable via a parsed config; treated as a no-op rather than an
        // error so a future step added to the model cannot break loading.
        other => tracing::warn!(?other, "step is not valid before an action"),
    }
    Ok(())
}

/// Run an `after` step.
///
/// `result` is what the action produced — the transform's output, or a script's
/// stdout. Steps that need it and do not have it are a config error the user
/// should see, not a silent no-op.
pub fn after(
    step: Step,
    result: Option<&str>,
    inv: &Invocation<'_>,
    restore_pasteboard: bool,
) -> Result<Effect, ExecError> {
    let need_result =
        |step: Step| -> Result<&str, ExecError> { result.ok_or(ExecError::NoResult { step }) };

    Ok(match step {
        Step::Cut => {
            press('x');
            Effect::None
        }
        Step::Copy => {
            press_copy(inv);
            Effect::None
        }
        Step::Paste => {
            press_paste(inv);
            Effect::None
        }
        Step::PastePlain => {
            paste_plain(inv);
            Effect::None
        }

        Step::CopyResult => {
            write(need_result(step)?)?;
            Effect::None
        }

        Step::PasteResult => {
            let text = need_result(step)?;
            // Documented fallback: with nowhere to paste, this degrades to
            // copy-result rather than throwing the result away.
            if !inv.can_paste {
                write(text)?;
                return Ok(Effect::None);
            }
            paste_text(text, restore_pasteboard, inv)?;
            Effect::None
        }

        Step::ShowResult | Step::PreviewResult => {
            let text = need_result(step)?;
            if text.is_empty() {
                return Ok(Effect::None);
            }
            write(text)?;
            Effect::ShowResult {
                text: truncate(text, PREVIEW_LIMIT),
                // Only a preview offers click-to-paste, and only where a paste
                // would land somewhere.
                pastable: step == Step::PreviewResult && inv.can_paste,
                large: false,
                preview: step == Step::PreviewResult,
                window: Default::default(),
            }
        }

        Step::ShowStatus => Effect::ShowStatus { ok: true },

        Step::Appear => Effect::Reappear,

        // The Swap idiom: an action pastes something else, then puts what the
        // user had selected on the clipboard so they can paste it elsewhere.
        Step::CopySelection => {
            write(inv.full_text)?;
            Effect::None
        }
    })
}

/// Reduce the clipboard to plain text, then paste.
///
/// `write_text` sets only `CF_UNICODETEXT`, so re-writing what is already there
/// is exactly what "reduce to plain text" means: every rich format is dropped
/// on the way through.
fn paste_plain(inv: &Invocation<'_>) {
    if let Some(text) = clipboard::read_text() {
        clipboard::write_text(&text);
    }
    press_paste(inv);
}

/// Put `text` on the clipboard and paste it, optionally giving the clipboard
/// back afterwards.
fn paste_text(text: &str, restore_pasteboard: bool, inv: &Invocation<'_>) -> Result<(), ExecError> {
    if !restore_pasteboard {
        write(text)?;
        press_paste(inv);
        return Ok(());
    }

    // Read-only; `write` below is what clears the clipboard before putting the
    // result on it.
    let backup = ClipboardBackup::snapshot();
    write_transient(text)?;
    press_paste(inv);
    sleep(paste_settle_delay(inv));
    if let Some(backup) = backup {
        // Only take the clipboard back if it still holds what we just pasted.
        backup.restore(Some(text));
    } else {
        tracing::warn!("could not snapshot the clipboard; leaving the result on it");
    }
    Ok(())
}

fn write(text: &str) -> Result<(), ExecError> {
    if clipboard::write_text(text) {
        Ok(())
    } else {
        Err(ExecError::ClipboardWrite)
    }
}

fn write_transient(text: &str) -> Result<(), ExecError> {
    if clipboard::write_transient_text(text) {
        Ok(())
    } else {
        Err(ExecError::ClipboardWrite)
    }
}

/// Cut to a character count, with an ellipsis when anything was lost.
///
/// Characters, not bytes: the limit exists so the result window stays a
/// readable size, and truncating mid-codepoint would panic anyway.
fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_returned_whole() {
        assert_eq!(truncate("abc", 5), "abc");
        assert_eq!(truncate("abcde", 5), "abcde");
    }

    #[test]
    fn long_text_is_marked_as_cut() {
        assert_eq!(truncate("abcdef", 5), "abcde…");
    }

    /// Byte-wise truncation would split these and panic.
    #[test]
    fn truncation_counts_characters() {
        assert_eq!(truncate("中文中文中", 3), "中文中…");
    }

    #[test]
    fn copy_and_paste_chords_honor_adapter_shortcuts() {
        assert_eq!(copy_chord(CopyShortcut::None), None);
        assert_eq!(
            copy_chord(CopyShortcut::CtrlInsert),
            Some(KeyStep::Press(Chord {
                modifiers: Modifiers {
                    ctrl: true,
                    ..Modifiers::default()
                },
                key: Key::Vk(VK_INSERT),
            }))
        );
        assert_eq!(
            copy_chord(CopyShortcut::CtrlShiftC),
            Some(KeyStep::Press(Chord {
                modifiers: Modifiers {
                    ctrl: true,
                    shift: true,
                    ..Modifiers::default()
                },
                key: Key::Char('c'),
            }))
        );
        assert_eq!(
            paste_chord(PasteShortcut::ShiftInsert),
            KeyStep::Press(Chord {
                modifiers: Modifiers {
                    shift: true,
                    ..Modifiers::default()
                },
                key: Key::Vk(VK_INSERT),
            })
        );
        assert_eq!(
            paste_chord(PasteShortcut::CtrlShiftV),
            KeyStep::Press(Chord {
                modifiers: Modifiers {
                    ctrl: true,
                    shift: true,
                    ..Modifiers::default()
                },
                key: Key::Char('v'),
            })
        );
    }

    #[test]
    fn empty_show_result_is_a_noop() {
        let options = std::collections::HashMap::new();
        let inv = Invocation {
            full_text: "hello",
            matched: "hello",
            html: None,
            markdown: None,
            options: &options,
            boolean_options: None,
            number_options: None,
            item: None,
            modifiers: Modifiers::default(),
            can_paste: true,
            can_cut: true,
            app_name: "test",
            process: "test.exe",
            copy_shortcut: CopyShortcut::default(),
            paste_shortcut: PasteShortcut::default(),
            paste_settle_ms: None,
        };
        assert_eq!(
            after(Step::ShowResult, Some(""), &inv, false).unwrap(),
            Effect::None
        );
        assert_eq!(
            after(Step::PreviewResult, Some(""), &inv, false).unwrap(),
            Effect::None
        );
    }
}
