//! Clipboard fallback — the last resort when no accessibility API yields text.
//!
//! Ported from selection-hook's `GetTextViaClipboard`, `SendCopyKey`,
//! `ShouldProcessViaClipboard`, `ShouldKeyInterruptViaClipboard`
//! (`src/windows/selection_hook.cc`) and `src/windows/lib/clipboard.cc`,
//! MIT, (c) 2025 0xfullex. See the NOTICE file at the repository root.
//!
//! # This blocks
//!
//! Worst case is roughly a second: half of it polling for the target app to
//! respond, the rest waiting for the clipboard lock itself when something else
//! is holding it. It must never run on
//! a UI thread: synthesising Ctrl+C and then waiting for the target app to
//! respond, while that app is waiting on the same thread, is a deadlock. Cherry
//! Studio ships exactly that bug in its Electron main process.
//!
//! # This is destructive
//!
//! It makes the foreground app copy over the user's clipboard, then puts the
//! original back. Every early return after the app has copied has to restore,
//! which is why the flow below looks repetitive.
//!
//! It deliberately does **not** clear the clipboard first, though the code this
//! was ported from does. Clearing fires `WM_CLIPBOARDUPDATE`, which wakes every
//! clipboard manager on the desktop into grabbing the clipboard lock -- so the
//! act of clearing is itself what makes putting it back fail. Worse, if the app
//! then declines to copy, the user has lost their clipboard in exchange for
//! nothing at all. Nothing needed the clearing: a copy is detected by the
//! sequence number moving, which happens on any write regardless.

mod backup;
mod session;

pub use backup::ClipboardBackup;
pub use session::{
    extract_cf_html_fragment, read_html, read_text, write_file_drop, write_image, write_text,
    write_transient_text,
};
pub(crate) use session::{holder_name, holder_window, note_slow_holder};

static LAST_CAPTURED_HTML: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(super) fn set_last_captured_html(html: Option<String>) {
    if let Ok(mut slot) = LAST_CAPTURED_HTML.lock() {
        *slot = html;
    }
}

pub fn take_last_captured_html() -> Option<String> {
    LAST_CAPTURED_HTML.lock().ok().and_then(|mut s| s.take())
}

use windows::Win32::System::DataExchange::{GetClipboardOwner, GetClipboardSequenceNumber};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, SendInput, VK_INSERT, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_HAND, IDC_IBEAM, LoadCursorW};

use uiautomation::controls::ControlType;

use crate::hook::gesture::Trigger;
use session::{ClipboardSession, read_text_locked};

/// Polling granularity while waiting for the target app to fill the clipboard,
/// once the dense phase below is over.
const POLL_INTERVAL_MS: u64 = 2;
/// How long to wait for the app to act on the copy key.
const CTRL_C_BUDGET: std::time::Duration = std::time::Duration::from_millis(60);
/// Extended copy budget for explicit hotkey-triggered capture.
const CTRL_C_BUDGET_USER: std::time::Duration = std::time::Duration::from_millis(80);
/// Maximum time to wait for hotkey modifiers (`Ctrl`/`Alt`/`Shift`/`Win`) to be physically
/// released before synthesizing `Ctrl+C`, so Windows menu-bar activation and chord pollution
/// cannot swallow the copy shortcut.
const MODIFIER_RELEASE_WAIT: std::time::Duration = std::time::Duration::from_millis(150);
const MODIFIER_POLL_MS: u64 = 5;
const MODIFIER_SETTLE_MS: u64 = 5;
/// How long to spin rather than sleep while waiting for that response.
///
/// Noticing the app's write late is not a harmless few milliseconds. The
/// instant it closes the clipboard, every clipboard manager on the desktop has
/// been woken by the same change and is reaching for the lock — and whoever
/// gets there first decides what the wait costs everybody. Reaching it first
/// means an app that renders its text on demand renders with no lock held, in
/// no time at all; reaching it second can mean waiting out the winner's own
/// timeout, measured here at ~990 ms.
///
/// `sleep` cannot be trusted below the system timer granularity — ask for 2 ms
/// and Windows may give 4 — so a sleeping poll shows up to that race five to
/// ten milliseconds late, which is enough to lose it. Spinning costs one core
/// for the handful of milliseconds an app takes to answer a copy key.
const RESPONSE_SPIN: std::time::Duration = std::time::Duration::from_millis(30);
/// How many times to ask for the clipboard before giving up.
///
/// `OpenClipboard` fails immediately when another process holds the lock rather
/// than waiting for it, and holders are common: the app we just told to copy is
/// still writing, or a clipboard manager woke up to read what it wrote. One
/// attempt is not enough — and the cost of losing is the user's clipboard, so
/// the budget is generous.
pub(super) const OPEN_ATTEMPTS: u32 = 60;
/// Base gap between attempts, in milliseconds.
///
/// Short and jittered, both on purpose. A clipboard manager that polls on its
/// own timer can stay in lockstep with a fixed retry interval, so the two never
/// overlap and the wait looks like a solid block of contention when it is
/// really just two alarm clocks ringing in phase. Varying the gap breaks that;
/// sampling densely catches whatever gaps do exist.
pub(super) const OPEN_RETRY_MS: u64 = 2;
/// Attempts made without sleeping at all before the sleeping starts.
///
/// `thread::sleep` cannot be trusted below the system timer granularity: ask
/// for 2 ms on Windows and you may well wait 15. Asking for a millisecond in a
/// loop therefore does not sample densely — it samples *sparsely* while
/// claiming otherwise, and the elapsed time this module reports would be
/// dominated by the sleeps rather than by the holder. Yielding instead costs
/// microseconds, so the first stretch of attempts genuinely is dense: a holder
/// that lets go within a few milliseconds is caught immediately.
pub(super) const OPEN_SPIN_ATTEMPTS: u32 = 40;
/// A restore that failed inline gets handed to a background thread with a much
/// larger budget. It is not on the path to showing the bar, so it can afford to
/// wait out a clipboard manager that holds the lock for seconds at a time.
///
/// Each round samples the lock densely rather than once: a manager that polls
/// the clipboard every few milliseconds is unlocked most of the time, and a
/// single attempt per round can miss every open window by pure aliasing.
pub(super) const RESTORE_ROUNDS: u32 = 40;
pub(super) const RESTORE_ROUND_ATTEMPTS: u32 = 25;
pub(super) const RESTORE_INTERVAL_MS: u64 = 50;
/// Budget for the one acquisition that both reads the result and gives the
/// clipboard back. Much larger than a plain open, for two reasons: failing it
/// costs the whole capture, and it is measured against a real desktop where a
/// clipboard manager took ~1.3 s to let go after every change. Under that, the
/// choice is a late bar or no bar at all.
///
/// Costs only this thread. Nothing on the UI side is waiting, and the hook's
/// queue holds discrete button events — not motion — so a second and a half of
/// backlog is a handful of entries in a 512-slot channel.
pub(super) const TAKE_RESULT_ATTEMPTS: u32 = 900;
/// After this many clipboards we could not give back, stop provoking copies.
///
/// Some desktops have a program on them that holds the clipboard so persistently
/// that this tier cannot be run safely at all. Coverage is worth less than the
/// user's clipboard, so mioclip stands down and says so rather than continuing
/// to take things it cannot put back.
pub(super) const MAX_LOST_RESTORES: u32 = 2;

/// Consecutive restores that never completed. Process-wide, because it is a
/// property of the desktop rather than of any one capture.
pub(super) static LOST_RESTORES: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0);

/// Whether this tier has stood down after losing too many clipboards.
pub fn stood_down() -> bool {
    LOST_RESTORES.load(std::sync::atomic::Ordering::Relaxed) >= MAX_LOST_RESTORES
}

const VK_C: i32 = b'C' as i32;

#[derive(Default)]
pub struct ClipboardTier;

impl ClipboardTier {
    /// Whether it is worth disturbing the clipboard at all.
    ///
    /// The gate is the cursor shape at press and release, modulated by declarative
    /// rule flags (`suppress_non_ibeam` and `cursor_exempt`).
    #[allow(clippy::too_many_arguments)]
    pub fn should_attempt(
        &self,
        trigger: &Trigger,
        control_type: Option<ControlType>,
        triggered_by_user: bool,
        suppress_non_ibeam: bool,
        cursor_exempt: bool,
        is_browser: bool,
        chromium_cold_woke: bool,
    ) -> bool {
        if stood_down() {
            return false;
        }
        if triggered_by_user {
            return true;
        }

        let ibeam = load_cursor(IDC_IBEAM);
        let arrow = load_cursor(IDC_ARROW);
        let hand = load_cursor(IDC_HAND);

        if trigger.down_cursor == ibeam || trigger.up_cursor == ibeam {
            return true;
        }

        if suppress_non_ibeam
            || (trigger.hwnd != 0
                && crate::win::is_desktop_or_taskbar_window(crate::win::to_hwnd(trigger.hwnd)))
        {
            return false;
        }

        if trigger.up_cursor != arrow && trigger.up_cursor != hand {
            return cursor_exempt;
        }

        // Arrow or hand: allow Chromium document/text/group controls, dragged links in browsers,
        // and a single cold-start browser drag fallback while Chromium's AXTree is warming up.
        matches!(
            control_type,
            Some(ControlType::Group | ControlType::Document | ControlType::Text)
        ) || (is_browser
            && trigger.kind == crate::hook::gesture::TriggerKind::Drag
            && (control_type == Some(ControlType::Hyperlink)
                || (chromium_cold_woke
                    && matches!(
                        control_type,
                        None | Some(ControlType::Pane | ControlType::Window)
                    ))))
    }

    /// Make the foreground app copy its selection using the default `Ctrl+C`, and read it back.
    pub fn fetch_on_demand(
        &self,
        staged_write_ms: Option<u32>,
        allow_ctrl_c: bool,
    ) -> Option<String> {
        let shortcut = if allow_ctrl_c {
            crate::manifest::CopyShortcut::CtrlC
        } else {
            crate::manifest::CopyShortcut::None
        };
        self.fetch_on_demand_with(staged_write_ms, shortcut)
    }

    /// Make the foreground app copy its selection using the rule-configured copy shortcut.
    pub fn fetch_on_demand_with(
        &self,
        staged_write_ms: Option<u32>,
        copy_shortcut: crate::manifest::CopyShortcut,
    ) -> Option<String> {
        self.fetch_with_budget(staged_write_ms, copy_shortcut, CTRL_C_BUDGET, false)
    }

    /// Hotkey-triggered copy capture: wait briefly for physical hotkey modifiers to release,
    /// then allow a slightly wider copy response budget.
    pub fn fetch_on_demand_for_user(
        &self,
        staged_write_ms: Option<u32>,
        copy_shortcut: crate::manifest::CopyShortcut,
    ) -> Option<String> {
        self.fetch_with_budget(staged_write_ms, copy_shortcut, CTRL_C_BUDGET_USER, true)
    }

    fn fetch_with_budget(
        &self,
        staged_write_ms: Option<u32>,
        copy_shortcut: crate::manifest::CopyShortcut,
        copy_budget: std::time::Duration,
        wait_modifiers: bool,
    ) -> Option<String> {
        if matches!(
            copy_shortcut,
            crate::manifest::CopyShortcut::None | crate::manifest::CopyShortcut::Unknown
        ) {
            return None;
        }
        let (mod_wait_ms, still_held_any) = if wait_modifiers {
            (
                wait_for_modifiers_release(MODIFIER_RELEASE_WAIT),
                HeldModifiers::sample().any_down(),
            )
        } else {
            (0, false)
        };
        let started = std::time::Instant::now();

        let snapshot_started = std::time::Instant::now();
        let backup = ClipboardBackup::snapshot()?;
        let snapshot_ms = snapshot_started.elapsed().as_millis() as u64;

        let result = self.try_copy(&backup, staged_write_ms, copy_shortcut, copy_budget);

        tracing::debug!(
            mod_wait_ms,
            still_held_any,
            total_ms = started.elapsed().as_millis() as u64,
            snapshot_ms,
            got_text = result.is_some(),
            "clipboard tier finished"
        );
        result
    }

    fn try_copy(
        &self,
        backup: &ClipboardBackup,
        staged_write_ms: Option<u32>,
        copy_shortcut: crate::manifest::CopyShortcut,
        polls: std::time::Duration,
    ) -> Option<String> {
        // No "is Ctrl held?" veto here, deliberately.
        //
        // There used to be one, twice, from when this ran off a gesture: a held
        // Ctrl might have been a copy of the user's own, and fighting them was
        // worse than capturing nothing. Nothing runs off a gesture any more.
        // This is reached only from a click on the bar, and a modifier held
        // during that click is a modifier *for the action being clicked* —
        // `mioclip_exec::current_modifiers` reads it for exactly that purpose.
        // Refusing on it would break every modifier-click in the apps that need
        // this path, which are the ones with no other way in.
        //
        // `send_copy_shortcut` already does the right thing with a held Ctrl: it
        // leaves it alone rather than pressing and releasing its own.
        let before = sequence_number();
        let sent_at = std::time::Instant::now();
        send_copy_shortcut(copy_shortcut);

        let mut changed = false;
        while sent_at.elapsed() < polls {
            if sequence_number() != before {
                changed = true;
                break;
            }
            // Dense at first, then sparse. See `RESPONSE_SPIN`: the first few
            // milliseconds are the ones worth paying for.
            if sent_at.elapsed() < RESPONSE_SPIN {
                std::thread::yield_now();
            } else {
                sleep_ms(POLL_INTERVAL_MS);
            }
        }

        if !changed {
            // The most common reason for a well-behaved app to yield nothing:
            // it simply did not act on the key. Logged because from the outside
            // it is indistinguishable from "nothing was selected".
            tracing::debug!("the app did not write the clipboard");
            // No restore: the clipboard was never cleared and the app wrote
            // nothing, so it still holds exactly what the user put there. This
            // is the path that used to lose people's clipboards.
            return None;
        }

        tracing::debug!(
            responded_ms = sent_at.elapsed().as_millis() as u64,
            "the app wrote the clipboard"
        );

        if let Some(ms) = staged_write_ms
            && ms > 0
        {
            sleep_ms(ms as u64);
        }

        // No blanket settling delay here, deliberately.
        //
        // Waiting for the app to "finish writing" is something the read already
        // does by itself: the clipboard stays locked until the writer closes
        // it, so a read that succeeds is by construction reading a finished
        // write. Sleeping first buys nothing — and costs the race.
        //
        // The instant the writer closes is contended. Every clipboard manager
        // on the desktop has just been woken by the same change and is reaching
        // for the same lock, and whoever gets there first is the one that makes
        // a delayed-rendering app render. If they do that the old way, holding
        // the lock across the render, everyone behind them waits out the app's
        // internal timeout — a measured ~970 ms. Ten milliseconds of politeness
        // here is enough to lose that race. Apps that genuinely write in more
        // than one session are the real exception, and they are handled above
        // by name.

        // The app has written something, so it is ours to read. The second Ctrl
        // veto that used to stand here is gone for the reason given above: a
        // held modifier now belongs to the click, not to a copy in progress.
        backup.read_result_and_restore().filter(|t| !t.is_empty())
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct HeldModifiers {
    lctrl: bool,
    rctrl: bool,
    lalt: bool,
    ralt: bool,
    lshift: bool,
    rshift: bool,
    lwin: bool,
    rwin: bool,
}

impl HeldModifiers {
    fn sample() -> Self {
        Self {
            lctrl: key_down(VK_LCONTROL.0 as i32),
            rctrl: key_down(VK_RCONTROL.0 as i32),
            lalt: key_down(VK_LMENU.0 as i32),
            ralt: key_down(VK_RMENU.0 as i32),
            lshift: key_down(VK_LSHIFT.0 as i32),
            rshift: key_down(VK_RSHIFT.0 as i32),
            lwin: key_down(VK_LWIN.0 as i32),
            rwin: key_down(VK_RWIN.0 as i32),
        }
    }

    fn any_down(self) -> bool {
        self.lctrl
            || self.rctrl
            || self.lalt
            || self.ralt
            || self.lshift
            || self.rshift
            || self.lwin
            || self.rwin
    }
}

/// Wait briefly for physical modifier keys (`Ctrl`/`Alt`/`Shift`/`Win`) to be released so a
/// global hotkey chord does not interfere with synthesized `Ctrl+C` or activate menus on `Alt`.
pub fn wait_for_modifiers_release(timeout: std::time::Duration) -> u64 {
    if !HeldModifiers::sample().any_down() {
        return 0;
    }
    let started = std::time::Instant::now();
    while started.elapsed() < timeout {
        sleep_ms(MODIFIER_POLL_MS);
        if !HeldModifiers::sample().any_down() {
            // Give the foreground app a brief moment to process physical key-up messages.
            sleep_ms(MODIFIER_SETTLE_MS);
            return started.elapsed().as_millis() as u64;
        }
    }
    started.elapsed().as_millis() as u64
}

fn build_copy_inputs(
    shortcut: crate::manifest::CopyShortcut,
    held: HeldModifiers,
    c_down: bool,
    insert_down: bool,
) -> Vec<INPUT> {
    use crate::manifest::CopyShortcut;

    let ctrl_held = held.lctrl || held.rctrl;
    let shift_held = held.lshift || held.rshift;

    let (target_vk, need_shift) = match shortcut {
        CopyShortcut::None | CopyShortcut::Unknown => return Vec::new(),
        CopyShortcut::CtrlC => {
            if ctrl_held && c_down {
                return Vec::new();
            }
            (VK_C as u16, false)
        }
        CopyShortcut::CtrlInsert => {
            if ctrl_held && insert_down {
                return Vec::new();
            }
            (VK_INSERT.0, false)
        }
        CopyShortcut::CtrlShiftC => {
            if ctrl_held && shift_held && c_down {
                return Vec::new();
            }
            (VK_C as u16, true)
        }
    };

    let mut inputs: Vec<INPUT> = Vec::with_capacity(14);
    // Press Ctrl before releasing Alt so Win32 does not interpret Alt-up as SC_KEYMENU focus.
    if !ctrl_held {
        inputs.push(key_input(VK_RCONTROL.0, false));
    }
    if held.lalt {
        inputs.push(key_input(VK_LMENU.0, true));
    }
    if held.ralt {
        inputs.push(key_input(VK_RMENU.0, true));
    }
    if held.lwin {
        inputs.push(key_input(VK_LWIN.0, true));
    }
    if held.rwin {
        inputs.push(key_input(VK_RWIN.0, true));
    }
    if !need_shift {
        if held.lshift {
            inputs.push(key_input(VK_LSHIFT.0, true));
        }
        if held.rshift {
            inputs.push(key_input(VK_RSHIFT.0, true));
        }
    }
    if need_shift && !shift_held {
        inputs.push(key_input(VK_LSHIFT.0, false));
    }
    inputs.push(key_input(target_vk, false));
    inputs.push(key_input(target_vk, true));
    if need_shift && !shift_held {
        inputs.push(key_input(VK_LSHIFT.0, true));
    }
    if !ctrl_held {
        inputs.push(key_input(VK_RCONTROL.0, true));
    }
    inputs
}

/// Synthesise the configured copy shortcut (`Ctrl+C`, `Ctrl+Insert`, or `Ctrl+Shift+C`).
///
/// Releases any unwanted held Alt/Win/Shift first so chords do not collide with unrelated bindings.
fn send_copy_shortcut(shortcut: crate::manifest::CopyShortcut) {
    let inputs = build_copy_inputs(
        shortcut,
        HeldModifiers::sample(),
        key_down(VK_C),
        key_down(VK_INSERT.0 as i32),
    );
    if !inputs.is_empty() {
        unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    }
}

fn key_input(vk: u16, up: bool) -> INPUT {
    let mut flags = if up {
        KEYEVENTF_KEYUP
    } else {
        Default::default()
    };
    if vk == VK_INSERT.0
        || vk == VK_RCONTROL.0
        || vk == VK_RMENU.0
        || vk == VK_RSHIFT.0
        || vk == VK_LWIN.0
        || vk == VK_RWIN.0
    {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[derive(Debug, PartialEq, Eq)]
enum AutoCopyOutcome {
    Ready(String),
    RetryEmpty(u32),
    RetryStale,
}

fn classify_auto_copy_sample(
    before_seq: u32,
    locked_seq: u32,
    seq_after: u32,
    still_current: bool,
    text: Option<String>,
) -> AutoCopyOutcome {
    if !fresh_copy(before_seq, locked_seq) || seq_after != locked_seq || !still_current {
        return AutoCopyOutcome::RetryStale;
    }
    match text {
        Some(t) if !t.trim().is_empty() => AutoCopyOutcome::Ready(t),
        _ => AutoCopyOutcome::RetryEmpty(locked_seq),
    }
}

// Polls an app's auto-copy clipboard write within `window_ms` for a fresh sequence owned by the window.
pub(super) fn read_auto_copy(
    trigger: &crate::hook::gesture::Trigger,
    window_ms: u32,
) -> Option<String> {
    use crate::win;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let hwnd = win::to_hwnd(trigger.hwnd);
    let same_fg = || win::foreground_window().is_some_and(|fg| win::same_root_window(fg, hwnd));
    let current = || same_fg() && win::tick_count().wrapping_sub(trigger.release_ms) <= window_ms;
    let max_cold_ms = window_ms.max(2_000);
    let mut checked_seq: Option<u32> = None;
    let mut attempted_initial_sample = false;
    while {
        let elapsed = win::tick_count().wrapping_sub(trigger.release_ms);
        same_fg() && (elapsed <= window_ms || (!attempted_initial_sample && elapsed <= max_cold_ms))
    } {
        let is_initial_sample = !attempted_initial_sample;
        attempted_initial_sample = true;
        let seq = sequence_number();
        if fresh_copy(trigger.clipboard_sequence, seq) && checked_seq != Some(seq) {
            let outcome = 'lock: {
                let Some(_guard) = ClipboardSession::open_with(1) else {
                    break 'lock None;
                };
                let locked_seq = sequence_number();
                if !fresh_copy(trigger.clipboard_sequence, locked_seq)
                    || checked_seq == Some(locked_seq)
                {
                    break 'lock None;
                }
                // SAFETY: read only window ownership while holding the clipboard.
                unsafe {
                    if let Ok(owner) = GetClipboardOwner() {
                        let (mut source, mut writer) = (0, 0);
                        GetWindowThreadProcessId(hwnd, Some(&mut source));
                        GetWindowThreadProcessId(owner, Some(&mut writer));
                        if writer == 0 || source != writer {
                            tracing::debug!(
                                before_seq = trigger.clipboard_sequence,
                                locked_seq,
                                source_pid = source,
                                writer_pid = writer,
                                "auto-copy aborted: clipboard owner does not match trigger window"
                            );
                            return None;
                        }
                    }
                }
                let text = read_text_locked();
                let seq_after = sequence_number();
                let within_window = win::tick_count().wrapping_sub(trigger.release_ms) <= window_ms;
                Some(classify_auto_copy_sample(
                    trigger.clipboard_sequence,
                    locked_seq,
                    seq_after,
                    same_fg() && (within_window || is_initial_sample),
                    text,
                ))
            };
            // `_guard` is dropped before sleeping or retrying.
            if let Some(outcome) = outcome {
                match outcome {
                    AutoCopyOutcome::Ready(text) => return Some(text),
                    AutoCopyOutcome::RetryEmpty(empty_seq) => {
                        checked_seq = Some(empty_seq);
                    }
                    AutoCopyOutcome::RetryStale => {}
                }
            }
        }
        if !current() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    tracing::debug!(
        before_seq = trigger.clipboard_sequence,
        last_seq = sequence_number(),
        checked_seq,
        elapsed_ms = win::tick_count().wrapping_sub(trigger.release_ms),
        window_ms,
        same_fg = same_fg(),
        "auto-copy window elapsed without readable text"
    );
    None
}

fn fresh_copy(before: u32, after: u32) -> bool {
    before != 0 && after != 0 && before != after
}

#[test]
fn auto_copy_sample_retries_transient_races_and_returns_ready_text() {
    // Sequence advanced between pre-check and lock acquisition (e.g. EmptyClipboard -> SetClipboardData).
    assert_eq!(
        classify_auto_copy_sample(10, 12, 12, true, Some("hello".into())),
        AutoCopyOutcome::Ready("hello".into())
    );
    // Transient empty clipboard or whitespace-only payload retries within window_ms.
    assert_eq!(
        classify_auto_copy_sample(10, 11, 11, true, None),
        AutoCopyOutcome::RetryEmpty(11)
    );
    assert_eq!(
        classify_auto_copy_sample(10, 11, 11, true, Some("   \n".into())),
        AutoCopyOutcome::RetryEmpty(11)
    );
    // Mid-read sequence update does not poison checked_seq.
    assert_eq!(
        classify_auto_copy_sample(10, 11, 12, true, None),
        AutoCopyOutcome::RetryStale
    );
    assert_eq!(
        classify_auto_copy_sample(10, 11, 12, true, Some("partial".into())),
        AutoCopyOutcome::RetryStale
    );
    // Expired window or lost foreground never emits Ready.
    assert_eq!(
        classify_auto_copy_sample(10, 12, 12, false, Some("hello".into())),
        AutoCopyOutcome::RetryStale
    );
}

#[test]
fn adapter_policy_guards_ctrl_c_and_stale_clipboard() {
    assert!(!fresh_copy(10, 10));
    assert!(!fresh_copy(0, 10));
    assert!(!fresh_copy(10, 0));
    assert!(fresh_copy(10, 11));
    assert!(ClipboardTier.fetch_on_demand(None, false).is_none());
}

#[test]
fn should_attempt_does_not_bypass_suppress_non_ibeam_via_saw_ibeam() {
    use crate::hook::gesture::TriggerKind;
    use crate::types::{Point, PosLevel};

    let trigger = Trigger {
        kind: TriggerKind::Drag,
        mouse_start: Point::new(10, 10),
        mouse_end: Point::new(300, 200),
        fallback_pos_level: PosLevel::MouseDual,
        hwnd: 1,
        down_cursor: 0,
        up_cursor: 0,
        saw_ibeam: true,
        release_ms: 0,
        clipboard_sequence: 0,
    };
    assert!(!ClipboardTier.should_attempt(
        &trigger,
        Some(ControlType::Button),
        false,
        true,
        false,
        false,
        false,
    ));
    assert!(!ClipboardTier.should_attempt(
        &trigger,
        Some(ControlType::Button),
        false,
        false,
        false,
        false,
        false,
    ));
}

#[test]
fn should_attempt_allows_hyperlink_only_for_browser_drags() {
    use crate::hook::gesture::TriggerKind;
    use crate::types::{Point, PosLevel};

    let hand = load_cursor(IDC_HAND);
    let drag = Trigger {
        kind: TriggerKind::Drag,
        mouse_start: Point::new(10, 10),
        mouse_end: Point::new(300, 200),
        fallback_pos_level: PosLevel::MouseDual,
        hwnd: 0,
        down_cursor: hand,
        up_cursor: hand,
        saw_ibeam: false,
        release_ms: 0,
        clipboard_sequence: 0,
    };
    let dbl = Trigger {
        kind: TriggerKind::DoubleClick,
        ..drag
    };

    assert!(ClipboardTier.should_attempt(
        &drag,
        Some(ControlType::Hyperlink),
        false,
        false,
        false,
        true,
        false,
    ));
    assert!(!ClipboardTier.should_attempt(
        &drag,
        Some(ControlType::Hyperlink),
        false,
        false,
        false,
        false,
        false,
    ));
    assert!(!ClipboardTier.should_attempt(
        &dbl,
        Some(ControlType::Hyperlink),
        false,
        false,
        false,
        true,
        false,
    ));
    assert!(!ClipboardTier.should_attempt(
        &drag,
        Some(ControlType::Hyperlink),
        false,
        true,
        false,
        true,
        false,
    ));
}

#[test]
fn should_attempt_allows_cold_chromium_browser_drag_only() {
    use crate::hook::gesture::TriggerKind;
    use crate::types::{Point, PosLevel};

    let arrow = load_cursor(IDC_ARROW);
    let drag = Trigger {
        kind: TriggerKind::Drag,
        mouse_start: Point::new(10, 10),
        mouse_end: Point::new(220, 40),
        fallback_pos_level: PosLevel::MouseDual,
        hwnd: 0,
        down_cursor: arrow,
        up_cursor: arrow,
        saw_ibeam: false,
        release_ms: 0,
        clipboard_sequence: 0,
    };
    let dbl = Trigger {
        kind: TriggerKind::DoubleClick,
        ..drag
    };

    for ct in [None, Some(ControlType::Pane), Some(ControlType::Window)] {
        assert!(
            ClipboardTier.should_attempt(&drag, ct, false, false, false, true, true),
            "expected cold browser drag allowed for {ct:?}"
        );
        assert!(
            !ClipboardTier.should_attempt(&drag, ct, false, false, false, true, false),
            "expected warm browser drag blocked for {ct:?}"
        );
        assert!(
            !ClipboardTier.should_attempt(&dbl, ct, false, false, false, true, true),
            "expected double-click blocked for {ct:?}"
        );
        assert!(
            !ClipboardTier.should_attempt(&drag, ct, false, false, false, false, true),
            "expected non-browser blocked for {ct:?}"
        );
        assert!(
            !ClipboardTier.should_attempt(&drag, ct, false, true, false, true, true),
            "expected suppress_non_ibeam blocked for {ct:?}"
        );
    }

    for chrome in [ControlType::Button, ControlType::ScrollBar] {
        assert!(
            !ClipboardTier.should_attempt(&drag, Some(chrome), false, false, false, true, true),
            "expected chrome control {chrome:?} blocked even on cold wake"
        );
    }
}

fn sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn key_down(vk: i32) -> bool {
    (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
}

fn load_cursor(name: windows::core::PCWSTR) -> isize {
    unsafe { LoadCursorW(None, name) }
        .map(|c| c.0 as isize)
        .unwrap_or(0)
}

/// Returns true if `cursor` matches the standard Windows arrow or hand cursor.
pub(super) fn is_arrow_or_hand_cursor(cursor: isize) -> bool {
    cursor != 0 && (cursor == load_cursor(IDC_ARROW) || cursor == load_cursor(IDC_HAND))
}

pub(super) fn sleep_ms(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}

#[cfg(test)]
mod tests {
    #[cfg(test)]
    mod tests_formats {
        use crate::capture::clipboard::backup::is_skipped_format;
        use windows::Win32::System::Ole::{
            CF_BITMAP, CF_ENHMETAFILE, CF_GDIOBJFIRST, CF_GDIOBJLAST, CF_LOCALE, CF_METAFILEPICT,
            CF_OEMTEXT, CF_PALETTE, CF_PRIVATEFIRST, CF_PRIVATELAST, CF_TEXT, CF_UNICODETEXT,
        };

        #[test]
        fn synthesized_text_formats_are_skipped() {
            // Windows regenerates these from CF_UNICODETEXT, so backing them up
            // would duplicate data and can corrupt the restore.
            assert!(is_skipped_format(CF_TEXT.0 as u32));
            assert!(is_skipped_format(CF_OEMTEXT.0 as u32));
            assert!(is_skipped_format(CF_LOCALE.0 as u32));
        }

        #[test]
        fn synthesized_image_formats_are_skipped() {
            assert!(is_skipped_format(CF_BITMAP.0 as u32));
            assert!(is_skipped_format(CF_PALETTE.0 as u32));
            assert!(is_skipped_format(CF_METAFILEPICT.0 as u32));
        }

        #[test]
        fn private_and_gdi_ranges_are_skipped() {
            assert!(is_skipped_format(CF_PRIVATEFIRST.0 as u32));
            assert!(is_skipped_format(CF_PRIVATELAST.0 as u32));
            assert!(is_skipped_format(CF_GDIOBJFIRST.0 as u32));
            assert!(is_skipped_format(CF_GDIOBJLAST.0 as u32));
        }

        #[test]
        fn formats_we_must_preserve_are_not_skipped() {
            assert!(!is_skipped_format(CF_UNICODETEXT.0 as u32));
            assert!(!is_skipped_format(CF_ENHMETAFILE.0 as u32));
            // Registered formats (RTF, HTML Format, …) live above 0xC000.
            assert!(!is_skipped_format(0xC001));
        }
    }

    #[cfg(test)]
    mod tests_copy_inputs {
        use super::super::*;
        use crate::manifest::CopyShortcut;

        fn unpack(inputs: &[INPUT]) -> Vec<(u16, bool, bool)> {
            inputs
                .iter()
                .map(|i| unsafe {
                    let ki = i.Anonymous.ki;
                    (
                        ki.wVk.0,
                        ki.dwFlags.contains(KEYEVENTF_KEYUP),
                        ki.dwFlags.contains(KEYEVENTF_EXTENDEDKEY),
                    )
                })
                .collect()
        }

        #[test]
        fn clean_state_synthesizes_rctrl_and_c() {
            let events = unpack(&build_copy_inputs(
                CopyShortcut::CtrlC,
                HeldModifiers::default(),
                false,
                false,
            ));
            assert_eq!(
                events,
                vec![
                    (VK_RCONTROL.0, false, true),
                    (VK_C as u16, false, false),
                    (VK_C as u16, true, false),
                    (VK_RCONTROL.0, true, true),
                ]
            );
        }

        #[test]
        fn ctrl_alt_held_releases_lalt_without_repressing_ctrl() {
            let held = HeldModifiers {
                lctrl: true,
                lalt: true,
                ..Default::default()
            };
            let events = unpack(&build_copy_inputs(CopyShortcut::CtrlC, held, false, false));
            assert_eq!(
                events,
                vec![
                    (VK_LMENU.0, true, false),
                    (VK_C as u16, false, false),
                    (VK_C as u16, true, false),
                ]
            );
        }

        #[test]
        fn alt_only_held_presses_ctrl_before_releasing_alt() {
            let held = HeldModifiers {
                lalt: true,
                ..Default::default()
            };
            let events = unpack(&build_copy_inputs(CopyShortcut::CtrlC, held, false, false));
            assert_eq!(
                events,
                vec![
                    (VK_RCONTROL.0, false, true),
                    (VK_LMENU.0, true, false),
                    (VK_C as u16, false, false),
                    (VK_C as u16, true, false),
                    (VK_RCONTROL.0, true, true),
                ]
            );
        }

        #[test]
        fn win_alt_held_releases_win_with_extended_flag_and_alt() {
            let held = HeldModifiers {
                lalt: true,
                lwin: true,
                ..Default::default()
            };
            let events = unpack(&build_copy_inputs(CopyShortcut::CtrlC, held, false, false));
            assert_eq!(
                events,
                vec![
                    (VK_RCONTROL.0, false, true),
                    (VK_LMENU.0, true, false),
                    (VK_LWIN.0, true, true),
                    (VK_C as u16, false, false),
                    (VK_C as u16, true, false),
                    (VK_RCONTROL.0, true, true),
                ]
            );
        }

        #[test]
        fn ctrl_shift_held_releases_shift_for_ctrl_c_but_keeps_for_ctrl_shift_c() {
            let held = HeldModifiers {
                lctrl: true,
                lshift: true,
                ..Default::default()
            };
            let ctrl_c = unpack(&build_copy_inputs(CopyShortcut::CtrlC, held, false, false));
            assert_eq!(
                ctrl_c,
                vec![
                    (VK_LSHIFT.0, true, false),
                    (VK_C as u16, false, false),
                    (VK_C as u16, true, false),
                ]
            );

            let ctrl_shift_c = unpack(&build_copy_inputs(
                CopyShortcut::CtrlShiftC,
                held,
                false,
                false,
            ));
            assert_eq!(
                ctrl_shift_c,
                vec![(VK_C as u16, false, false), (VK_C as u16, true, false),]
            );
        }
    }
}
