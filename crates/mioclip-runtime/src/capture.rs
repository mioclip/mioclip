//! The capture thread.
//!
//! Owns the COM apartment and the blocking clipboard tier, and is therefore
//! never the UI thread — see `docs/REQUIREMENTS.md` §8.2. It reads its settings
//! from atomics rather than being told about changes, so a toggle in the main
//! window never has to reach across a thread boundary to take effect.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use mioclip_core::hook::MouseHook;
use mioclip_core::hook::gesture::{MouseEventKind, Trigger, TriggerKind};
use mioclip_core::{Engine, Event, GestureDetector, PosLevel, Selection, win};

#[derive(Debug, Default)]
struct WheelDismissGuard {
    active_until: u32,
    raw_net_y: i64,
    raw_net_x: i64,
    raw_travel: i64,
    pts_net_y: i64,
    pts_net_x: i64,
    pts_travel: i64,
}

impl WheelDismissGuard {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// Returns `true` once signed per-axis scroll displacement (or total absolute
    /// travel backstop) exceeds the post-show protection threshold.
    fn should_dismiss(&mut self, grace_until: u32, dy: i32, dx: i32, continuous: bool) -> bool {
        if self.active_until != grace_until {
            self.reset();
            self.active_until = grace_until;
        }
        if continuous {
            let dy = i64::from(dy);
            let dx = i64::from(dx);
            self.pts_net_y = self.pts_net_y.saturating_add(dy);
            self.pts_net_x = self.pts_net_x.saturating_add(dx);
            self.pts_travel = self
                .pts_travel
                .saturating_add(dy.saturating_abs())
                .saturating_add(dx.saturating_abs());
            self.pts_net_y.saturating_abs()
                > mioclip_core::tools_trigger::MIDDLE_HOLD_DISMISS_WHEEL_POINTS
                || self.pts_net_x.saturating_abs()
                    > mioclip_core::tools_trigger::MIDDLE_HOLD_DISMISS_WHEEL_POINTS
                || self.pts_travel
                    > mioclip_core::tools_trigger::MIDDLE_HOLD_DISMISS_WHEEL_POINTS_TRAVEL
        } else {
            let (dy, dx) = if dy == 0 && dx == 0 {
                (
                    mioclip_core::tools_trigger::MIDDLE_HOLD_WHEEL_DELTA_PER_NOTCH,
                    0,
                )
            } else {
                (i64::from(dy), i64::from(dx))
            };
            self.raw_net_y = self.raw_net_y.saturating_add(dy);
            self.raw_net_x = self.raw_net_x.saturating_add(dx);
            self.raw_travel = self
                .raw_travel
                .saturating_add(dy.saturating_abs())
                .saturating_add(dx.saturating_abs());
            self.raw_net_y.saturating_abs()
                > mioclip_core::tools_trigger::MIDDLE_HOLD_DISMISS_WHEEL_RAW_DELTA
                || self.raw_net_x.saturating_abs()
                    > mioclip_core::tools_trigger::MIDDLE_HOLD_DISMISS_WHEEL_RAW_DELTA
                || self.raw_travel
                    > mioclip_core::tools_trigger::MIDDLE_HOLD_DISMISS_WHEEL_RAW_TRAVEL
        }
    }
}

/// Settings the capture thread watches, shared with the UI thread.
#[derive(Debug, Default)]
pub struct Shared {
    /// Whether a mouse gesture pops the bar by itself.
    pub auto_trigger: AtomicBool,
    pub clipboard_fallback: AtomicBool,
    /// Whether holding the button still pops a paste-flavoured bar. Part of
    /// the auto family: it, too, requires `auto_trigger`.
    pub hold_trigger: AtomicBool,
    /// How long the button must be held still, in milliseconds.
    pub hold_ms: AtomicU32,
    /// Raised by the hotkey handler on the UI thread, cleared here.
    pub hotkey_requested: AtomicBool,
    /// The action bar's own window, published once it exists.
    ///
    /// The mouse hook is global: it sees the press that lands *on* the bar just
    /// as it sees every other one. Without knowing which window is ours, that
    /// press reads as "the user clicked somewhere else" and dismisses the bar
    /// out from under the click it was about to deliver.
    pub bar_hwnd: AtomicIsize,
    /// Timestamp (`win::tick_count()`) when the bar was last shown, encoded as
    /// `0` for `None` or `(1u64 << 32) | u64::from(ts)` for `Some(ts)`.
    ///
    /// Shared across threads so `trigger_actions` / `deliver` called from a UI
    /// extension or hotkey cannot be immediately killed by an in-flight
    /// `Event::Dismiss` from the click/key press that triggered it.
    pub bar_shown_at: AtomicU64,
    /// Configured application capture strategy rules.
    pub app_rules: std::sync::RwLock<Vec<mioclip_core::AppRule>>,
    /// Unified compiled capture & adapter ruleset (user rules + subscriptions).
    pub compiled_rules: std::sync::RwLock<Arc<mioclip_core::manifest::CompiledRules>>,
    /// Monotonically increasing generation counter for real-time rule updates.
    pub app_rules_generation: AtomicU64,
    /// Deadline on `win::tick_count()` clock (`0` = unset) during which scroll wheel
    /// events must exceed a distance threshold to dismiss a bar just summoned by middle-button hold.
    pub wheel_dismiss_grace_until: AtomicU32,
}

impl Shared {
    pub fn new(
        auto_trigger: bool,
        clipboard_fallback: bool,
        hold_trigger: bool,
        hold_ms: u32,
        app_rules: Vec<mioclip_core::AppRule>,
    ) -> Arc<Self> {
        let compiled = Arc::new(mioclip_core::manifest::CompiledRules::from_local(
            &app_rules,
            &[],
        ));
        Arc::new(Self {
            auto_trigger: AtomicBool::new(auto_trigger),
            clipboard_fallback: AtomicBool::new(clipboard_fallback),
            hold_trigger: AtomicBool::new(hold_trigger),
            hold_ms: AtomicU32::new(hold_ms),
            hotkey_requested: AtomicBool::new(false),
            bar_hwnd: AtomicIsize::new(0),
            bar_shown_at: AtomicU64::new(0),
            app_rules: std::sync::RwLock::new(app_rules),
            compiled_rules: std::sync::RwLock::new(compiled),
            app_rules_generation: AtomicU64::new(1),
            wheel_dismiss_grace_until: AtomicU32::new(0),
        })
    }

    /// Records that the action/tools bar was shown outside the capture loop (e.g.
    /// Tools Bar hotkey or middle-button hold) so queued pre-show events do not
    /// immediately dismiss it, and optionally sets a wheel-dismiss grace window
    /// to absorb scroll-wheel rebound when releasing the middle button.
    pub fn record_external_bar_shown(&self, wheel_grace_ms: u32) {
        let now = win::tick_count();
        self.mark_bar_shown(now);
        if wheel_grace_ms > 0 {
            let until = now.wrapping_add(wheel_grace_ms);
            let until = if until == 0 { 1 } else { until };
            self.wheel_dismiss_grace_until
                .store(until, Ordering::Release);
        } else {
            self.wheel_dismiss_grace_until.store(0, Ordering::Release);
        }
    }

    /// Update the local application rules in real-time when settings change.
    pub fn update_app_rules(&self, rules: Vec<mioclip_core::AppRule>) {
        let compiled = Arc::new(mioclip_core::manifest::CompiledRules::from_local(
            &rules,
            &[],
        ));
        if let Ok(mut lock) = self.app_rules.write() {
            *lock = rules;
        }
        self.update_compiled_rules(compiled);
    }

    /// Update the unified compiled ruleset in real-time across threads.
    pub fn update_compiled_rules(&self, rules: Arc<mioclip_core::manifest::CompiledRules>) {
        match self.compiled_rules.write() {
            Ok(mut lock) => {
                *lock = rules;
                self.app_rules_generation.fetch_add(1, Ordering::Release);
                MouseHook::wake();
            }
            Err(e) => {
                tracing::warn!("failed to acquire write lock on compiled_rules: {e}");
            }
        }
    }

    pub fn mark_bar_shown(&self, ts: u32) {
        self.bar_shown_at
            .store((1u64 << 32) | u64::from(ts), Ordering::Release);
    }

    pub fn clear_bar_shown(&self) {
        self.bar_shown_at.store(0, Ordering::Release);
        self.wheel_dismiss_grace_until.store(0, Ordering::Release);
    }

    pub fn bar_shown_at(&self) -> Option<u32> {
        let v = self.bar_shown_at.load(Ordering::Acquire);
        (v != 0).then_some(v as u32)
    }

    /// Publish the bar's window handle, once the event loop has created it.
    pub fn set_bar_hwnd(&self, hwnd: isize) {
        self.bar_hwnd.store(hwnd, Ordering::Release);
    }

    /// Ask for a one-off capture, whatever the auto-trigger setting says.
    pub fn request_hotkey_capture(&self) {
        self.hotkey_requested.store(true, Ordering::Release);
        MouseHook::wake();
    }
}

/// What the capture thread hands to the UI thread.
pub enum Message {
    Show(Box<Selection>, bool),
    Dismiss,
}

/// Start capturing. `sink` is called from this thread and is expected to hand
/// the message over to the event loop rather than act on it.
pub fn spawn(shared: Arc<Shared>, sink: fn(Message)) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("mioclip-capture".into())
        .stack_size(512 * 1024)
        .spawn(move || run(&shared, sink))
        .map(|_| ())
}

fn run(shared: &Shared, sink: fn(Message)) {
    let mut engine = Engine::new();
    let mut clipboard_enabled = shared.clipboard_fallback.load(Ordering::Acquire);
    engine.set_clipboard_enabled(clipboard_enabled);

    let mut last_app_rules_gen = 0;
    let initial_gen = shared.app_rules_generation.load(Ordering::Acquire);
    match shared.compiled_rules.read() {
        Ok(rules) => {
            engine.set_compiled_rules(Arc::clone(&rules));
            last_app_rules_gen = initial_gen;
        }
        Err(e) => {
            tracing::warn!("failed to read compiled_rules at startup: {e}");
        }
    }

    let mut detector = GestureDetector::new(win::double_click_time_ms());

    let (_hook, events) = {
        #[cfg(target_os = "macos")]
        {
            let mut logged = false;
            loop {
                if !win::accessibility_trusted() {
                    if !logged {
                        tracing::warn!(
                            "waiting for macOS Accessibility permission before installing CGEventTap"
                        );
                        logged = true;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
                match MouseHook::start() {
                    Ok(pair) => {
                        if logged {
                            tracing::info!(
                                "macOS Accessibility permission granted; mouse hook started automatically"
                            );
                        }
                        win::warm_up_running_apps();
                        break pair;
                    }
                    Err(e) => {
                        if !logged {
                            tracing::warn!(
                                "waiting for macOS Accessibility permission to install CGEventTap: {e}"
                            );
                            logged = true;
                        }
                        std::thread::sleep(Duration::from_secs(2));
                    }
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            match MouseHook::start() {
                Ok(pair) => pair,
                Err(e) => {
                    tracing::error!("could not install the mouse hook: {e}");
                    return;
                }
            }
        }
    };

    // When the bar was last put on screen, on the hook's clock.
    //
    // A capture blocks this thread — up to a second when something else on the
    // desktop is sitting on the clipboard — and the user does not wait politely
    // through it. Every click they make meanwhile is queued behind us and would
    // otherwise dismiss the bar the instant it appears. A press that happened
    // *before* the bar existed cannot be a press that dismisses it, so the
    // comparison is against when the event happened, never when it arrived.
    let mut wheel_guard = WheelDismissGuard::default();

    loop {
        let tutorial_active = mioclip_core::tutorial_allow_own_window();
        let wanted = shared.clipboard_fallback.load(Ordering::Acquire) || tutorial_active;
        if wanted != clipboard_enabled {
            clipboard_enabled = wanted;
            engine.set_clipboard_enabled(wanted);
            tracing::info!(enabled = wanted, "clipboard fallback toggled");
        }

        let current_gen = shared.app_rules_generation.load(Ordering::Acquire);
        if current_gen != last_app_rules_gen {
            match shared.compiled_rules.read() {
                Ok(rules) => {
                    engine.set_compiled_rules(Arc::clone(&rules));
                    last_app_rules_gen = current_gen;
                    tracing::debug!(
                        gen = current_gen,
                        active_rules = rules.active_rule_count(),
                        "synchronized updated ruleset to capture engine"
                    );
                }
                Err(e) => {
                    tracing::warn!("failed to read compiled_rules in capture loop: {e}");
                }
            }
        }

        // Taken, not merely read: a second press while this one is being
        // serviced should not queue up a duplicate capture.
        if shared.hotkey_requested.swap(false, Ordering::AcqRel)
            && let Some(selection) = capture_at_cursor(&engine)
        {
            sink(Message::Show(Box::new(selection), true));
            shared.mark_bar_shown(mioclip_core::win::tick_count());
        }

        let hold_enabled = shared.hold_trigger.load(Ordering::Acquire) || tutorial_active;
        let hold_ms = if tutorial_active {
            shared.hold_ms.load(Ordering::Acquire).clamp(250, 500)
        } else {
            shared.hold_ms.load(Ordering::Acquire)
        };

        // The long press lives on a dynamic deadline: only arm a bounded wait
        // while a stationary left-press hold is actually in flight.
        if hold_enabled
            && let Some(Event::Trigger(trigger)) =
                detector.tick(mioclip_core::win::tick_count(), hold_ms)
            && trigger.kind == TriggerKind::Hold
            && mioclip_core::win::selection_allowed()
            && let Some(selection) = engine.capture(&trigger, false)
        {
            sink(Message::Show(Box::new(selection), false));
            shared.mark_bar_shown(mioclip_core::win::tick_count());
        }

        let hold_wait_ms = if hold_enabled {
            detector.hold_remaining_ms(mioclip_core::win::tick_count(), hold_ms)
        } else {
            None
        };

        let raw = match hold_wait_ms {
            Some(ms) => match events.recv_timeout(Duration::from_millis(ms.max(1) as u64)) {
                Ok(raw) => raw,
                Err(RecvTimeoutError::Timeout) => continue,
                // The hook thread is gone; nothing more will ever arrive.
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match events.recv() {
                Ok(raw) => raw,
                Err(_) => break,
            },
        };

        if raw.kind == MouseEventKind::Wake {
            continue;
        }

        // Read before the detector consumes the event: the window under the
        // cursor is what says whether this press belongs to the bar.
        let bar_hwnd = shared.bar_hwnd.load(Ordering::Acquire);
        let on_bar = (bar_hwnd != 0 && (raw.hwnd == bar_hwnd || raw.root_hwnd == bar_hwnd))
            || win::is_current_process_overlay_window(win::to_hwnd(raw.hwnd))
            || win::is_current_process_overlay_window(win::to_hwnd(raw.root_hwnd));

        let happened_at = raw.time_ms;

        match detector.on_event(raw) {
            // Still fed to the detector above — the press is real and its
            // bookkeeping matters — but a click on the bar must not close the
            // bar before the button has had it.
            Some(Event::Dismiss) if on_bar => {}
            Some(Event::Dismiss) => {
                if raw.hwnd != 0
                    && raw.kind == mioclip_core::hook::gesture::MouseEventKind::LeftDown
                {
                    win::wake_chromium_uia(win::to_hwnd(raw.hwnd));
                }
                if let Some(shown) = shared.bar_shown_at()
                    && stale(happened_at, shown)
                {
                    tracing::debug!(
                        age_ms = shown.wrapping_sub(happened_at),
                        "ignoring a click from before the bar existed"
                    );
                    continue;
                }
                if raw.kind == MouseEventKind::Wheel {
                    let grace_until = shared.wheel_dismiss_grace_until.load(Ordering::Acquire);
                    if grace_until != 0 {
                        if stale(happened_at, grace_until) {
                            if !wheel_guard.should_dismiss(
                                grace_until,
                                raw.wheel_dy,
                                raw.wheel_dx,
                                raw.wheel_continuous,
                            ) {
                                tracing::debug!(
                                    remaining_ms = grace_until.wrapping_sub(happened_at),
                                    dy = raw.wheel_dy,
                                    dx = raw.wheel_dx,
                                    continuous = raw.wheel_continuous,
                                    "ignoring small wheel event during post-show protection"
                                );
                                continue;
                            }
                        } else {
                            shared.wheel_dismiss_grace_until.store(0, Ordering::Release);
                            wheel_guard.reset();
                        }
                    }
                }
                let was_shown = shared.bar_shown_at().is_some();
                shared.clear_bar_shown();
                wheel_guard.reset();
                if was_shown {
                    tracing::debug!(
                        kind = ?raw.kind,
                        hwnd = raw.hwnd,
                        happened_at,
                        "capture dismissing bar from input event"
                    );
                }
                sink(Message::Dismiss);
            }
            Some(Event::Trigger(trigger)) => {
                // Checked here rather than by not installing the hook: the
                // dismiss events above still matter in passive mode, and the
                // hook is what produces them.
                if !shared.auto_trigger.load(Ordering::Acquire) && !tutorial_active {
                    continue;
                }
                if !win::selection_allowed() {
                    tracing::debug!(kind = ?trigger.kind, "trigger skipped: selection_allowed() returned false");
                    continue;
                }
                let Some(selection) = engine.capture(&trigger, false) else {
                    continue;
                };

                // Measured from the mouse-up the hook stamped, not from when
                // this thread got around to it — this is the delay the user
                // actually feels, and the only number worth arguing about.
                tracing::debug!(
                    since_release_ms = win::tick_count().wrapping_sub(happened_at),
                    "capture finished"
                );
                // Stamp after `sink(Message::Show)` completes, not before:
                // `sink` runs `deliver()` synchronously (including
                // `match_actions` / `populate_module`), so stamping beforehand
                // lets any wheel/key/click arriving during `deliver()` pass
                // `!stale(happened_at, bar_shown_at)` and immediately overwrite
                // `Show` with `Dismiss` before the UI thread displays the bar.
                //
                // Deliberately *not* also checking whether the user clicked
                // during the capture. That test was here and had to go: on a
                // desktop where a capture takes a second, the user always
                // clicks — they click precisely because nothing has appeared
                // yet — and it threw away every selection that had been read
                // perfectly well. If they did start a new selection, the
                // trigger for it is right behind this one and its bar replaces
                // this one a moment later, which is the correct outcome anyway.
                sink(Message::Show(Box::new(selection), false));
                shared.mark_bar_shown(win::tick_count());
            }
            None => {}
        }
    }
}

/// Whether an event happened before the bar was shown.
///
/// Wrapping arithmetic: both values come from a `u32` millisecond counter that
/// rolls over about every 49.7 days, and a plain `<` would invert across it.
fn stale(happened_at: u32, bar_shown_at: u32) -> bool {
    (happened_at.wrapping_sub(bar_shown_at) as i32) < 0
}

/// Capture whatever is selected right now, with no gesture behind it.
///
/// The synthetic trigger carries no cursor shapes and no clipboard sequence,
/// which would normally make the clipboard tier refuse. `triggered_by_user`
/// is what tells it to go ahead anyway: the user pressed a key to ask for this,
/// and that is stronger evidence of intent than any heuristic.
fn capture_at_cursor(engine: &Engine) -> Option<Selection> {
    let point = win::cursor_pos();
    let fg = win::foreground_window();
    if let Some(fg_hwnd) = fg {
        win::wake_chromium_uia(fg_hwnd);
    }
    #[allow(clippy::unnecessary_cast)]
    let hwnd = fg.map_or(0, |h| h.0 as isize);
    let trigger = Trigger {
        kind: TriggerKind::Drag,
        mouse_start: point,
        mouse_end: point,
        fallback_pos_level: PosLevel::MouseSingle,
        hwnd,
        down_cursor: 0,
        up_cursor: 0,
        saw_ibeam: false,
        release_ms: 0,
        clipboard_sequence: 0,
    };
    engine.capture(&trigger, true)
}

#[cfg(test)]
mod tests {
    use super::stale;

    #[test]
    fn a_click_before_the_bar_is_stale() {
        assert!(stale(1_000, 1_050));
    }

    #[test]
    fn a_click_after_the_bar_is_not() {
        assert!(!stale(1_050, 1_000));
        assert!(!stale(1_000, 1_000), "the same instant counts as after");
    }

    /// The counter rolls over about every 49.7 days. A plain `<` would decide
    /// that every event after the rollover predates a bar shown just before it,
    /// and the bar would stop dismissing until the machine rebooted.
    #[test]
    fn comparisons_survive_the_u32_rollover() {
        let before = u32::MAX - 10;
        let after = 10u32; // 20 ms later, across the wrap
        assert!(!stale(after, before), "later, despite the smaller number");
        assert!(
            stale(before, after),
            "and the reverse still reads as earlier"
        );
    }

    #[test]
    fn shared_bar_shown_at_preserves_zero_and_max() {
        let shared = super::Shared::default();
        assert_eq!(shared.bar_shown_at(), None);

        shared.mark_bar_shown(0);
        assert_eq!(shared.bar_shown_at(), Some(0));

        shared.mark_bar_shown(u32::MAX);
        assert_eq!(shared.bar_shown_at(), Some(u32::MAX));

        shared.clear_bar_shown();
        assert_eq!(shared.bar_shown_at(), None);

        assert!(stale(95, 100));
        assert!(!stale(105, 100));
    }

    #[test]
    fn external_bar_shown_sets_and_clears_wheel_grace_window() {
        let shared = super::Shared::new(true, false, false, 600, Vec::new());
        assert_eq!(shared.bar_shown_at(), None);
        assert_eq!(
            shared
                .wheel_dismiss_grace_until
                .load(super::Ordering::Acquire),
            0
        );

        shared.record_external_bar_shown(800);
        let shown = shared.bar_shown_at().expect("bar_shown_at should be set");
        let until = shared
            .wheel_dismiss_grace_until
            .load(super::Ordering::Acquire);
        assert_ne!(until, 0);
        assert!(stale(shown, until));
        assert!(!stale(until, until));

        shared.clear_bar_shown();
        assert_eq!(shared.bar_shown_at(), None);
        assert_eq!(
            shared
                .wheel_dismiss_grace_until
                .load(super::Ordering::Acquire),
            0
        );
    }

    #[test]
    fn wheel_dismiss_guard_requires_distance_during_protection() {
        let mut g = super::WheelDismissGuard::default();

        // Discrete/raw deltas: 2 notches (240) and alternating +30/-30 stay open; 3rd notch dismisses.
        assert!(!g.should_dismiss(1000, 120, 0, false));
        assert!(!g.should_dismiss(1000, 120, 0, false));
        assert!(g.should_dismiss(1000, 1, 0, false));

        // Reset on new grace deadline: alternating jitter up to 6 notches (720) travel stays open.
        for _ in 0..12 {
            assert!(!g.should_dismiss(2000, 30, 0, false));
            assert!(!g.should_dismiss(2000, -30, 0, false));
        }
        assert!(g.should_dismiss(2000, 1, 0, false));

        // Orthogonal axes do not cancel each other.
        assert!(!g.should_dismiss(3000, 200, 0, false));
        assert!(!g.should_dismiss(3000, 0, -200, false));
        assert!(g.should_dismiss(3000, 41, 0, false));

        // Continuous points: up to 40pt net stays open, exceeding 40pt dismisses.
        assert!(!g.should_dismiss(4000, 20, 0, true));
        assert!(!g.should_dismiss(4000, 20, 0, true));
        assert!(g.should_dismiss(4000, 1, 0, true));
    }
}
