//! Gesture recognition — pure state machine, no Win32.
//!
//! Ported from selection-hook's `ProcessMouseEvent` (`src/windows/selection_hook.cc`)
//! and `HasWindowMoved` (`src/windows/lib/utils.cc`), MIT, (c) 2025 0xfullex.
//! See the NOTICE file at the repository root.
//!
//! Two deliberate departures from the original:
//!
//! * Detection is split out of the hook callback. The original decides on the
//!   consumer thread using instance state; we snapshot in the hook and decide
//!   here. Same information, same order, but it makes the rules testable
//!   without a desktop — and the low-level hook callback *must* stay trivial,
//!   since Windows silently drops hooks that exceed `LowLevelHooksTimeout`
//!   (300 ms by default).
//! * [`Event::Dismiss`] is ours. selection-hook has no such concept; Cherry
//!   Studio implements bar dismissal a layer above it. mioclip needs it here.

use crate::types::{Point, PosLevel, Rect};

/// Minimum travel, in px, before a press-release counts as a drag.
const MIN_DRAG_DISTANCE: i32 = 8;
/// Unconditional base window for drags before continuous activity renewal applies.
const BASE_DRAG_TIME_MS: u32 = 5_000;
/// Maximum idle gap between drag activities (pointer move >= 8px or wheel) to keep renewing.
const DRAG_RENEWAL_IDLE_MS: u32 = 4_000;
/// Maximum total duration for an actively renewed plain drag.
const MAX_DRAG_TIME_MS: u32 = 15_000;
/// Maximum total duration for an actively renewed wheel-assisted or I-Beam text drag.
const MAX_EXTENDED_DRAG_TIME_MS: u32 = 30_000;
/// How far the clicks of a double-click may stray from each other.
const DOUBLE_CLICK_MAX_DISTANCE: i32 = 3;
/// Tolerance for [`Rect::moved_beyond`] when rejecting window drags.
const WINDOW_MOVE_TOLERANCE: i32 = 2;

/// Raw mouse event, snapshotted at the instant the hook fired.
///
/// Every field is captured eagerly rather than queried later. The queue between
/// the hook thread and the consumer can drain arbitrarily late, by which time
/// `GetAsyncKeyState`, the cursor shape and the window rect have all moved on —
/// the original carries a long comment to this effect, having evidently been
/// bitten by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawMouseEvent {
    pub kind: MouseEventKind,
    pub point: Point,
    /// `MSLLHOOKSTRUCT.time`: ms since boot, wrapping every ~49.7 days.
    ///
    /// Deliberately not `GetTickCount()` read at drain time — that would
    /// collapse the real interval between events whenever the consumer stalls,
    /// turning a slow double-click into a fast one.
    pub time_ms: u32,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// `WindowFromPoint`, falling back to `GetForegroundWindow`.
    pub hwnd: isize,
    /// Top-level `GA_ROOT` window of `hwnd`.
    pub root_hwnd: isize,
    /// That window's screen rect.
    pub window_rect: Rect,
    /// `GetForegroundWindow()` sampled at the instant the hook fired.
    pub foreground_hwnd: isize,
    /// That foreground window's screen rect.
    pub foreground_rect: Rect,
    /// `CURSORINFO.hCursor`. Only sampled on left button down/up; the clipboard
    /// tier uses it to tell an I-beam (text) from an arrow (not text).
    pub cursor: isize,
    /// Whether an I-beam cursor was observed at any point during the left-button drag.
    pub saw_ibeam: bool,
    /// `GetClipboardSequenceNumber()`, sampled before the target receives left button up.
    pub clipboard_sequence: u32,
    /// Signed vertical scroll wheel delta (`WHEEL_DELTA` units where 120 = 1 notch,
    /// or macOS continuous points when `wheel_continuous` is `true`).
    pub wheel_dy: i32,
    /// Signed horizontal scroll wheel delta (same units as `wheel_dy`).
    pub wheel_dx: i32,
    /// Whether `wheel_dy`/`wheel_dx` are continuous scroll points rather than `WHEEL_DELTA` units.
    pub wheel_continuous: bool,
}

impl RawMouseEvent {
    /// Synthetic wake-up event with no gesture side effects.
    pub fn wake() -> Self {
        Self {
            kind: MouseEventKind::Wake,
            point: Point::new(0, 0),
            time_ms: 0,
            shift: false,
            ctrl: false,
            alt: false,
            hwnd: 0,
            root_hwnd: 0,
            window_rect: Rect::default(),
            foreground_hwnd: 0,
            foreground_rect: Rect::default(),
            cursor: 0,
            saw_ibeam: false,
            clipboard_sequence: 0,
            wheel_dy: 0,
            wheel_dx: 0,
            wheel_continuous: false,
        }
    }

    /// Synthetic keyboard press event emitted by the low-level keyboard hook
    /// to dismiss the floating action bar when the user starts typing.
    pub fn key_down(time_ms: u32) -> Self {
        Self {
            kind: MouseEventKind::KeyDown,
            point: Point::new(0, 0),
            time_ms,
            shift: false,
            ctrl: false,
            alt: false,
            hwnd: 0,
            root_hwnd: 0,
            window_rect: Rect::default(),
            foreground_hwnd: 0,
            foreground_rect: Rect::default(),
            cursor: 0,
            saw_ibeam: false,
            clipboard_sequence: 0,
            wheel_dy: 0,
            wheel_dx: 0,
            wheel_continuous: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEventKind {
    LeftDown,
    LeftUp,
    Move,
    Wheel,
    /// Any non-left button going down.
    OtherDown,
    /// A real non-modifier key press while the action bar is visible.
    KeyDown,
    /// Internal wake-up signal so the capture thread reacts without polling.
    Wake,
}

/// Which gesture produced a selection. Decides how the mouse-derived fallback
/// position is filled in when the capture layer returns no real geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerKind {
    Drag,
    DoubleClick,
    ShiftClick,
    /// The button held still past the long-press time. Not a selection: there
    /// is nothing selected. The capture layer reads the clipboard instead and
    /// offers paste-flavoured actions — PopClip's "hold the button" trigger.
    Hold,
}

/// A completed selection gesture: capture text now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trigger {
    pub kind: TriggerKind,
    pub mouse_start: Point,
    pub mouse_end: Point,
    /// Position level to use if the capture layer yields no text geometry.
    pub fallback_pos_level: PosLevel,
    pub hwnd: isize,
    /// Cursor shape at press and release, for the clipboard tier's gating.
    pub down_cursor: isize,
    pub up_cursor: isize,
    /// Whether an I-beam cursor was seen anywhere along a drag gesture.
    pub saw_ibeam: bool,
    /// Release timestamp and clipboard sequence before the application handles it.
    pub release_ms: u32,
    pub clipboard_sequence: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Trigger(Trigger),
    /// mioclip-specific: whatever bar is showing should go away.
    Dismiss,
}

pub struct GestureDetector {
    double_click_time_ms: u32,

    last_down_time: u32,
    last_down_pos: Point,
    last_up_time: u32,
    last_up_pos: Point,
    /// Two-deep history: shift-click spans from the *previous* release to this
    /// one, so it needs the position before last.
    prev_up_pos: Point,

    last_hwnd: isize,
    last_root_hwnd: isize,
    last_window_rect: Rect,
    last_foreground_hwnd: isize,
    last_foreground_rect: Rect,

    /// Whether the previous click was a quick press rather than a long hold.
    last_click_was_quick: bool,

    down_cursor: isize,

    /// Long-press tracking. The button is down between `LeftDown` and `LeftUp`.
    button_down: bool,
    /// Whether this press already produced its [`TriggerKind::Hold`], so the
    /// eventual release is not also classified.
    hold_fired: bool,
    /// Furthest the pointer has strayed from the press point while held. A
    /// press that turns into a drag must not fire a hold halfway through.
    hold_travel_sq: i64,
    /// Whether the mouse wheel scrolled while the left button was held down.
    /// Allows scroll-assisted selections whose start and end cursor positions
    /// end up close together while cancelling pending long-press holds.
    drag_scrolled: bool,
    /// Timestamp of the last drag activity (`LeftDown`, move >= 8px, or wheel).
    last_activity_time: u32,
    /// Position of the last move-activity sample (starts at `last_down_pos`).
    last_activity_pos: Point,
    /// Latched once an active drag exceeds its allowed idle gap so a late jitter
    /// right before release cannot resurrect an already-expired drag.
    drag_expired: bool,
}

impl GestureDetector {
    /// `double_click_time_ms` should come from `GetDoubleClickTime()`; the
    /// original defaults it to 500 and overwrites it at startup.
    pub fn new(double_click_time_ms: u32) -> Self {
        Self {
            double_click_time_ms,
            last_down_time: 0,
            last_down_pos: Point::new(0, 0),
            last_up_time: 0,
            last_up_pos: Point::new(0, 0),
            prev_up_pos: Point::new(0, 0),
            last_hwnd: 0,
            last_root_hwnd: 0,
            last_window_rect: Rect::default(),
            last_foreground_hwnd: 0,
            last_foreground_rect: Rect::default(),
            last_click_was_quick: false,
            down_cursor: 0,
            button_down: false,
            hold_fired: false,
            hold_travel_sq: 0,
            drag_scrolled: false,
            last_activity_time: 0,
            last_activity_pos: Point::new(0, 0),
            drag_expired: false,
        }
    }

    pub fn on_event(&mut self, ev: RawMouseEvent) -> Option<Event> {
        match ev.kind {
            MouseEventKind::LeftDown => {
                self.last_down_time = ev.time_ms;
                self.last_down_pos = ev.point;
                self.last_hwnd = ev.hwnd;
                self.last_root_hwnd = ev.root_hwnd;
                self.last_window_rect = ev.window_rect;
                self.last_foreground_hwnd = ev.foreground_hwnd;
                self.last_foreground_rect = ev.foreground_rect;
                self.down_cursor = ev.cursor;
                self.button_down = true;
                self.hold_fired = false;
                self.hold_travel_sq = 0;
                self.drag_scrolled = false;
                self.last_activity_time = ev.time_ms;
                self.last_activity_pos = ev.point;
                self.drag_expired = false;
                Some(Event::Dismiss)
            }

            MouseEventKind::LeftUp => {
                self.button_down = false;
                let kind = self.classify_release(&ev);

                // History updates happen unconditionally, after classification,
                // mirroring the original's ordering: the trigger below reads
                // the *updated* `last_up_pos`, which by then equals this point.
                self.prev_up_pos = self.last_up_pos;
                self.last_up_time = ev.time_ms;
                self.last_up_pos = ev.point;

                kind.map(|kind| Event::Trigger(self.build_trigger(kind, &ev)))
            }

            MouseEventKind::Wheel => {
                // Keep tracking an active left-button drag so wheel-assisted
                // selections still classify on release, while cancelling hold.
                if self.button_down {
                    self.drag_scrolled = true;
                    self.record_drag_activity(ev.time_ms);
                }
                Some(Event::Dismiss)
            }
            MouseEventKind::OtherDown => {
                // Another button while the left is held is not our gesture;
                // cancel any pending long press along with everything else.
                self.button_down = false;
                self.hold_fired = false;
                self.drag_scrolled = false;
                self.drag_expired = false;
                Some(Event::Dismiss)
            }
            MouseEventKind::Move => {
                if self.button_down {
                    self.hold_travel_sq = self
                        .hold_travel_sq
                        .max(ev.point.distance_sq(self.last_down_pos));
                    if ev.point.distance_sq(self.last_activity_pos)
                        >= (MIN_DRAG_DISTANCE as i64).pow(2)
                    {
                        self.last_activity_pos = ev.point;
                        self.record_drag_activity(ev.time_ms);
                    }
                }
                None
            }
            MouseEventKind::KeyDown => Some(Event::Dismiss),
            MouseEventKind::Wake => None,
        }
    }

    /// Milliseconds remaining until a pending long-press reaches `hold_ms`,
    /// or `None` when no hold can fire for the current state.
    pub fn hold_remaining_ms(&self, now_ms: u32, hold_ms: u32) -> Option<u32> {
        if !self.button_down || self.hold_fired || self.drag_scrolled {
            return None;
        }
        if self.hold_travel_sq >= (MIN_DRAG_DISTANCE as i64).pow(2) {
            return None;
        }
        let held_ms = now_ms.wrapping_sub(self.last_down_time);
        Some(hold_ms.saturating_sub(held_ms))
    }

    /// Time-based half of the recognizer.
    ///
    /// A long press is defined by the *absence* of events: the button goes
    /// down, nothing moves, and the only thing that changes is the clock. So
    /// the consumer polls this between events — every 40 ms in mioclip — and
    /// the press crosses the threshold here.
    ///
    /// Fires at most once per press, and never for a press that has travelled
    /// beyond the drag threshold: that one is on its way to being a selection.
    pub fn tick(&mut self, now_ms: u32, hold_ms: u32) -> Option<Event> {
        if !self.button_down || self.hold_fired || self.drag_scrolled {
            return None;
        }
        if self.hold_travel_sq >= (MIN_DRAG_DISTANCE as i64).pow(2) {
            return None;
        }
        let held_ms = now_ms.wrapping_sub(self.last_down_time);
        if held_ms < hold_ms {
            return None;
        }

        self.hold_fired = true;
        tracing::debug!(held_ms, "gesture kind=Hold");
        Some(Event::Trigger(Trigger {
            kind: TriggerKind::Hold,
            mouse_start: self.last_down_pos,
            mouse_end: self.last_down_pos,
            fallback_pos_level: PosLevel::MouseSingle,
            hwnd: self.last_hwnd,
            down_cursor: self.down_cursor,
            up_cursor: self.down_cursor,
            saw_ibeam: false,
            release_ms: 0,
            clipboard_sequence: 0,
        }))
    }

    fn record_drag_activity(&mut self, now_ms: u32) {
        if self.drag_expired {
            return;
        }
        let since_down = now_ms.wrapping_sub(self.last_down_time);
        let since_last = now_ms.wrapping_sub(self.last_activity_time);
        let allowed_gap = if since_down <= BASE_DRAG_TIME_MS {
            BASE_DRAG_TIME_MS
        } else {
            DRAG_RENEWAL_IDLE_MS
        };
        if since_last > allowed_gap {
            self.drag_expired = true;
        } else {
            self.last_activity_time = now_ms;
        }
    }

    fn classify_release(&mut self, ev: &RawMouseEvent) -> Option<TriggerKind> {
        let scrolled = std::mem::take(&mut self.drag_scrolled);
        let expired = std::mem::take(&mut self.drag_expired);
        // A press that already fired its hold has shown its bar; the release
        // is just the tail of that gesture, not the start of a new one.
        if self.hold_fired {
            tracing::debug!(
                held_ms = ev.time_ms.wrapping_sub(self.last_down_time),
                "release ignored because hold already fired"
            );
            self.last_click_was_quick = false;
            return None;
        }
        let held_ms = ev.time_ms.wrapping_sub(self.last_down_time);
        let this_click_quick = held_ms <= self.double_click_time_ms;
        let travel_sq = ev.point.distance_sq(self.last_down_pos);
        let max_cap = if scrolled || ev.saw_ibeam {
            MAX_EXTENDED_DRAG_TIME_MS
        } else {
            MAX_DRAG_TIME_MS
        };
        let idle_ms = ev.time_ms.wrapping_sub(self.last_activity_time);
        let drag_time_ok = held_ms <= BASE_DRAG_TIME_MS
            || (!expired && held_ms <= max_cap && idle_ms <= DRAG_RENEWAL_IDLE_MS);

        let detected = if !drag_time_ok {
            // Too slow to be either a drag or a click. Note this does not rule
            // out the shift-click branch below — the original checks that last,
            // outside this ladder.
            None
        } else if travel_sq >= (MIN_DRAG_DISTANCE as i64).pow(2) || scrolled {
            self.drag_window_allowed(ev).then_some(TriggerKind::Drag)
        } else if self.last_click_was_quick
            && this_click_quick
            && travel_sq <= (DOUBLE_CLICK_MAX_DISTANCE as i64).pow(2)
            // Near where the previous click was released...
            && ev.point.distance_sq(self.last_up_pos) <= (DOUBLE_CLICK_MAX_DISTANCE as i64).pow(2)
            // ...and soon after it. This measures the *gap* between the last
            // release and this press, which is what "double" actually means;
            // press-to-press would let a long first hold pass.
            && self.last_down_time.wrapping_sub(self.last_up_time) <= self.double_click_time_ms
        {
            self.same_unmoved_window(ev)
                .then_some(TriggerKind::DoubleClick)
        } else {
            None
        };

        // Shift extends an existing selection. Checked only when nothing else
        // matched, and — faithfully to the original — without the same-window
        // or window-moved guards, and without the drag-time limit.
        let detected = detected
            .or_else(|| (ev.shift && !ev.ctrl && !ev.alt).then_some(TriggerKind::ShiftClick));

        // Set unconditionally, and *not* cleared when a double-click fires: a
        // third quick click re-triggers, which is what you want, since triple
        // click selects the whole line in most editors and the bar must follow.
        self.last_click_was_quick = this_click_quick;

        // Runs on the capture thread, not in the hook callback, so this is safe
        // to log. Worth logging: a release that does not classify produces no
        // trace anywhere else, which from the outside is indistinguishable from
        // a capture that ran and found nothing.
        match detected {
            Some(kind) => tracing::debug!(?kind, held_ms, "gesture"),
            None => tracing::debug!(
                held_ms,
                idle_ms,
                expired,
                scrolled,
                travel_px = (travel_sq as f64).sqrt() as i32,
                min_travel_px = MIN_DRAG_DISTANCE,
                same_window = self.same_unmoved_window(ev),
                drag_window_ok = self.drag_window_allowed(ev),
                hwnd_same = ev.hwnd == self.last_hwnd,
                root_same = ev.root_hwnd == self.last_root_hwnd,
                fg_same = ev.foreground_hwnd == self.last_foreground_hwnd,
                start = ?self.last_down_pos,
                end = ?ev.point,
                quick = this_click_quick,
                prev_quick = self.last_click_was_quick,
                "release did not look like a selection"
            ),
        }

        detected
    }

    fn drag_window_allowed(&self, ev: &RawMouseEvent) -> bool {
        if self.same_unmoved_window(ev) {
            return true;
        }
        let same_unmoved_fg = ev.foreground_hwnd != 0
            && ev.foreground_hwnd == self.last_foreground_hwnd
            && !ev
                .foreground_rect
                .moved_beyond(self.last_foreground_rect, WINDOW_MOVE_TOLERANCE);
        if same_unmoved_fg {
            let same_root = ev.root_hwnd != 0 && ev.root_hwnd == self.last_root_hwnd;
            let overshot_from_fg = self.last_hwnd != 0
                && self.last_root_hwnd != 0
                && self.last_root_hwnd == self.last_foreground_hwnd;
            return same_root || overshot_from_fg;
        }
        // On a direct drag into an unfocused window, WH_MOUSE_LL can observe
        // the previous foreground window on LeftDown while the clicked window
        // becomes foreground by LeftUp.
        let activated_on_down = self.last_root_hwnd != 0
            && ev.foreground_hwnd == self.last_root_hwnd
            && self.last_foreground_hwnd != ev.foreground_hwnd;
        if activated_on_down {
            if self.last_hwnd == self.last_root_hwnd {
                return !ev
                    .foreground_rect
                    .moved_beyond(self.last_window_rect, WINDOW_MOVE_TOLERANCE);
            }
            let r = self.last_window_rect;
            let f = ev.foreground_rect;
            return r.left >= f.left - WINDOW_MOVE_TOLERANCE
                && r.top >= f.top - WINDOW_MOVE_TOLERANCE
                && r.right <= f.right + WINDOW_MOVE_TOLERANCE
                && r.bottom <= f.bottom + WINDOW_MOVE_TOLERANCE;
        }
        false
    }

    fn same_unmoved_window(&self, ev: &RawMouseEvent) -> bool {
        ev.hwnd != 0
            && ev.hwnd == self.last_hwnd
            && !ev
                .window_rect
                .moved_beyond(self.last_window_rect, WINDOW_MOVE_TOLERANCE)
    }

    fn build_trigger(&self, kind: TriggerKind, ev: &RawMouseEvent) -> Trigger {
        let (mouse_start, mouse_end, fallback_pos_level) = match kind {
            TriggerKind::Drag => (self.last_down_pos, self.last_up_pos, PosLevel::MouseDual),
            // Both ends collapse onto the click itself — there is no span.
            TriggerKind::DoubleClick => (self.last_up_pos, self.last_up_pos, PosLevel::MouseSingle),
            // Spans from the previous click to this one, which is the range the
            // user just extended over.
            TriggerKind::ShiftClick => (self.prev_up_pos, self.last_up_pos, PosLevel::MouseDual),
            // Holds never reach this constructor — `tick` builds theirs — but
            // the arm keeps the match honest about the enum it lives over.
            TriggerKind::Hold => (
                self.last_down_pos,
                self.last_down_pos,
                PosLevel::MouseSingle,
            ),
        };

        Trigger {
            kind,
            mouse_start,
            mouse_end,
            fallback_pos_level,
            hwnd: if kind == TriggerKind::Drag {
                self.last_hwnd
            } else {
                ev.hwnd
            },
            down_cursor: self.down_cursor,
            up_cursor: ev.cursor,
            saw_ibeam: kind == TriggerKind::Drag && ev.saw_ibeam,
            release_ms: ev.time_ms,
            clipboard_sequence: ev.clipboard_sequence,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HWND: isize = 0x1234;
    const DBL: u32 = 500;

    fn detector() -> GestureDetector {
        GestureDetector::new(DBL)
    }

    fn ev(kind: MouseEventKind, x: i32, y: i32, time_ms: u32) -> RawMouseEvent {
        let window_rect = Rect {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        RawMouseEvent {
            kind,
            point: Point::new(x, y),
            time_ms,
            shift: false,
            ctrl: false,
            alt: false,
            hwnd: HWND,
            root_hwnd: HWND,
            window_rect,
            foreground_hwnd: HWND,
            foreground_rect: window_rect,
            cursor: 0,
            saw_ibeam: false,
            clipboard_sequence: 0,
            wheel_dy: 0,
            wheel_dx: 0,
            wheel_continuous: false,
        }
    }

    fn trigger(e: Option<Event>) -> Option<Trigger> {
        match e {
            Some(Event::Trigger(t)) => Some(t),
            _ => None,
        }
    }

    /// Press then release; returns the release's verdict.
    fn click(d: &mut GestureDetector, down: RawMouseEvent, up: RawMouseEvent) -> Option<Trigger> {
        d.on_event(down);
        trigger(d.on_event(up))
    }

    #[test]
    fn hold_fires_once_after_the_threshold() {
        let mut d = detector();
        assert!(matches!(
            d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 1_000)),
            Some(Event::Dismiss)
        ));

        // Below the threshold: nothing, however often the poll ticks.
        assert!(d.tick(1_400, 500).is_none());
        // At it: a hold, anchored on the press point.
        let t = trigger(d.tick(1_500, 500)).expect("fires at the threshold");
        assert_eq!(t.kind, TriggerKind::Hold);
        assert_eq!(t.mouse_start, Point::new(100, 100));
        assert_eq!(t.mouse_end, Point::new(100, 100));
        // And never twice for the same press.
        assert!(d.tick(1_800, 500).is_none());
    }

    #[test]
    fn hold_release_does_not_classify() {
        let mut d = detector();
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 1_000));
        assert!(trigger(d.tick(1_600, 500)).is_some());
        // The release must be inert: no drag, no shift-click capture.
        assert!(
            d.on_event(ev(MouseEventKind::LeftUp, 105, 100, 1_700))
                .is_none()
        );
    }

    #[test]
    fn a_press_that_drags_never_fires_a_hold() {
        let mut d = detector();
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 1_000));
        // Strays past the drag threshold while held…
        d.on_event(ev(MouseEventKind::Move, 120, 100, 1_200));
        // …so the clock alone must not fire a hold.
        assert!(d.tick(1_600, 500).is_none());
        // And the release still classifies as the drag it became.
        let t = trigger(d.on_event(ev(MouseEventKind::LeftUp, 130, 100, 1_300)))
            .expect("drag as usual");
        assert_eq!(t.kind, TriggerKind::Drag);
    }

    #[test]
    fn a_quick_press_never_reaches_the_hold_threshold() {
        let mut d = detector();
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 1_000));
        d.on_event(ev(MouseEventKind::LeftUp, 100, 100, 1_100));
        assert!(d.tick(1_200, 500).is_none());
    }

    #[test]
    fn drag_past_threshold_selects() {
        let mut d = detector();
        let t = click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1000),
            ev(MouseEventKind::LeftUp, 180, 100, 1400),
        )
        .unwrap();

        assert_eq!(t.kind, TriggerKind::Drag);
        assert_eq!(t.mouse_start, Point::new(100, 100));
        assert_eq!(t.mouse_end, Point::new(180, 100));
        assert_eq!(t.fallback_pos_level, PosLevel::MouseDual);
    }

    /// Regression: an earlier version used Manhattan distance, which
    /// overestimates diagonals and fired on movements the original treats as
    /// clicks. (5,4) is 9 by Manhattan but 6.4 Euclidean, under the 8 threshold.
    #[test]
    fn diagonal_jitter_under_euclidean_threshold_is_not_a_drag() {
        let mut d = detector();
        let t = click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1000),
            ev(MouseEventKind::LeftUp, 105, 104, 1100),
        );
        assert_eq!(t, None);
    }

    #[test]
    fn diagonal_past_euclidean_threshold_is_a_drag() {
        let mut d = detector();
        // (6,6) is 8.49 Euclidean, just over.
        let t = click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1000),
            ev(MouseEventKind::LeftUp, 106, 106, 1100),
        );
        assert_eq!(t.map(|t| t.kind), Some(TriggerKind::Drag));
    }

    #[test]
    fn drag_held_too_long_is_rejected() {
        let mut d = detector();
        let t = click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1_000),
            ev(
                MouseEventKind::LeftUp,
                300,
                100,
                1_000 + MAX_DRAG_TIME_MS + 1,
            ),
        );
        assert_eq!(t, None);
    }

    #[test]
    fn two_quick_clicks_in_place_are_a_double_click() {
        let mut d = detector();
        click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1000),
            ev(MouseEventKind::LeftUp, 100, 100, 1050),
        );
        let t = click(
            &mut d,
            ev(MouseEventKind::LeftDown, 101, 100, 1200),
            ev(MouseEventKind::LeftUp, 101, 100, 1250),
        )
        .unwrap();

        assert_eq!(t.kind, TriggerKind::DoubleClick);
        assert_eq!(t.fallback_pos_level, PosLevel::MouseSingle);
        assert_eq!(t.mouse_start, t.mouse_end);
        assert_eq!(t.mouse_end, Point::new(101, 100));
    }

    /// The gap that matters runs from the first *release* to the second
    /// *press*, so a long first hold does not shorten it.
    #[test]
    fn long_gap_between_release_and_next_press_is_not_a_double_click() {
        let mut d = detector();
        click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1000),
            ev(MouseEventKind::LeftUp, 100, 100, 1100),
        );
        let t = click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1100 + DBL + 1),
            ev(MouseEventKind::LeftUp, 100, 100, 1100 + DBL + 40),
        );
        assert_eq!(t, None);
    }

    #[test]
    fn slow_first_press_disqualifies_the_pair() {
        let mut d = detector();
        // First click held longer than the double-click time.
        click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1000),
            ev(MouseEventKind::LeftUp, 100, 100, 1000 + DBL + 1),
        );
        let t = click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1600),
            ev(MouseEventKind::LeftUp, 100, 100, 1650),
        );
        assert_eq!(t, None);
    }

    #[test]
    fn distant_second_click_is_not_a_double_click() {
        let mut d = detector();
        click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1000),
            ev(MouseEventKind::LeftUp, 100, 100, 1050),
        );
        let t = click(
            &mut d,
            ev(MouseEventKind::LeftDown, 400, 400, 1200),
            ev(MouseEventKind::LeftUp, 400, 400, 1250),
        );
        assert_eq!(t, None);
    }

    /// Faithful to the original: the quick-click flag is not consumed, so a
    /// third click fires again. Triple-click selects a line, and the bar has to
    /// follow that newly widened selection.
    #[test]
    fn triple_click_fires_again() {
        let mut d = detector();
        for t in [1000, 1200] {
            click(
                &mut d,
                ev(MouseEventKind::LeftDown, 100, 100, t),
                ev(MouseEventKind::LeftUp, 100, 100, t + 50),
            );
        }
        let third = click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, 1400),
            ev(MouseEventKind::LeftUp, 100, 100, 1450),
        );
        assert_eq!(third.map(|t| t.kind), Some(TriggerKind::DoubleClick));
    }

    #[test]
    fn shift_click_spans_from_the_previous_release() {
        let mut d = detector();
        click(
            &mut d,
            ev(MouseEventKind::LeftDown, 50, 50, 1000),
            ev(MouseEventKind::LeftUp, 50, 50, 1050),
        );

        let mut down = ev(MouseEventKind::LeftDown, 300, 50, 2000);
        down.shift = true;
        let mut up = ev(MouseEventKind::LeftUp, 300, 50, 2050);
        up.shift = true;

        let t = click(&mut d, down, up).unwrap();
        assert_eq!(t.kind, TriggerKind::ShiftClick);
        assert_eq!(t.mouse_start, Point::new(50, 50));
        assert_eq!(t.mouse_end, Point::new(300, 50));
        assert_eq!(t.fallback_pos_level, PosLevel::MouseDual);
    }

    #[test]
    fn ctrl_shift_click_is_ignored() {
        let mut d = detector();
        let mut down = ev(MouseEventKind::LeftDown, 100, 100, 1000);
        down.shift = true;
        down.ctrl = true;
        let mut up = ev(MouseEventKind::LeftUp, 100, 100, 1050);
        up.shift = true;
        up.ctrl = true;
        assert_eq!(click(&mut d, down, up), None);
    }

    /// Shift-click deliberately skips the drag-time limit, matching the
    /// original's ordering: it is tested after the ladder, not inside it.
    #[test]
    fn shift_click_survives_a_slow_hold() {
        let mut d = detector();
        let mut down = ev(MouseEventKind::LeftDown, 100, 100, 1000);
        down.shift = true;
        let mut up = ev(
            MouseEventKind::LeftUp,
            100,
            100,
            1000 + MAX_DRAG_TIME_MS + 500,
        );
        up.shift = true;
        assert_eq!(
            click(&mut d, down, up).map(|t| t.kind),
            Some(TriggerKind::ShiftClick)
        );
    }

    #[test]
    fn release_over_a_different_window_is_ignored() {
        let mut d = detector();
        let mut up = ev(MouseEventKind::LeftUp, 300, 100, 1400);
        up.hwnd = 0x9999;
        up.root_hwnd = 0x9999;
        up.foreground_hwnd = 0x9999;
        assert_eq!(
            click(&mut d, ev(MouseEventKind::LeftDown, 100, 100, 1000), up),
            None
        );
    }

    #[test]
    fn drag_into_sibling_child_control_same_root_still_selects() {
        let mut d = detector();
        let mut down = ev(MouseEventKind::LeftDown, 100, 100, 1000);
        down.hwnd = 0x2001;
        down.root_hwnd = HWND;
        let mut up = ev(MouseEventKind::LeftUp, 780, 100, 1400);
        up.hwnd = 0x2002;
        up.root_hwnd = HWND;
        let t = click(&mut d, down, up).expect("same top-level window should select");
        assert_eq!(t.kind, TriggerKind::Drag);
        assert_eq!(t.hwnd, 0x2001);
    }

    #[test]
    fn drag_overshoot_outside_window_same_unmoved_foreground_still_selects() {
        let mut d = detector();
        let mut up = ev(MouseEventKind::LeftUp, 2200, 900, 1400);
        up.hwnd = 0x9999;
        up.root_hwnd = 0x9999;
        up.foreground_hwnd = HWND;
        let t = click(&mut d, ev(MouseEventKind::LeftDown, 100, 100, 1000), up)
            .expect("overshoot with unchanged foreground window should still select");
        assert_eq!(t.kind, TriggerKind::Drag);
        assert_eq!(t.hwnd, HWND);
    }

    #[test]
    fn drag_outside_window_when_foreground_moved_is_rejected() {
        let mut d = detector();
        let mut up = ev(MouseEventKind::LeftUp, 2200, 900, 1400);
        up.hwnd = 0x9999;
        up.root_hwnd = 0x9999;
        up.foreground_hwnd = HWND;
        up.foreground_rect = Rect {
            left: 120,
            top: 40,
            right: 920,
            bottom: 640,
        };
        assert_eq!(
            click(&mut d, ev(MouseEventKind::LeftDown, 100, 100, 1000), up),
            None
        );
    }

    #[test]
    fn dragging_the_window_by_its_title_bar_is_not_a_selection() {
        let mut d = detector();
        let mut up = ev(MouseEventKind::LeftUp, 300, 100, 1400);
        up.window_rect = Rect {
            left: 200,
            top: 0,
            right: 1000,
            bottom: 600,
        };
        up.foreground_rect = up.window_rect;
        assert_eq!(
            click(&mut d, ev(MouseEventKind::LeftDown, 100, 100, 1000), up),
            None
        );
    }

    /// A resize anchored at the top-left moves no origin, so comparing only
    /// `left`/`top` would miss it.
    #[test]
    fn resizing_by_the_bottom_right_corner_is_not_a_selection() {
        let mut d = detector();
        let mut up = ev(MouseEventKind::LeftUp, 300, 100, 1400);
        up.window_rect = Rect {
            left: 0,
            top: 0,
            right: 1200,
            bottom: 900,
        };
        up.foreground_rect = up.window_rect;
        assert_eq!(
            click(&mut d, ev(MouseEventKind::LeftDown, 100, 100, 1000), up),
            None
        );
    }

    #[test]
    fn window_jitter_within_tolerance_still_selects() {
        let mut d = detector();
        let mut up = ev(MouseEventKind::LeftUp, 300, 100, 1400);
        up.window_rect = Rect {
            left: 2,
            top: 1,
            right: 802,
            bottom: 601,
        };
        assert_eq!(
            click(&mut d, ev(MouseEventKind::LeftDown, 100, 100, 1000), up).map(|t| t.kind),
            Some(TriggerKind::Drag)
        );
    }

    #[test]
    fn press_scroll_and_other_buttons_dismiss() {
        let mut d = detector();
        assert_eq!(
            d.on_event(ev(MouseEventKind::LeftDown, 10, 10, 1000)),
            Some(Event::Dismiss)
        );
        assert_eq!(
            d.on_event(ev(MouseEventKind::Wheel, 10, 10, 1100)),
            Some(Event::Dismiss)
        );
        assert_eq!(
            d.on_event(ev(MouseEventKind::OtherDown, 10, 10, 1200)),
            Some(Event::Dismiss)
        );
    }

    #[test]
    fn key_down_dismisses_without_disturbing_gesture_state() {
        let mut d = detector();
        assert_eq!(
            d.on_event(RawMouseEvent::key_down(1000)),
            Some(Event::Dismiss)
        );

        // Subsequent drag still classifies normally.
        assert_eq!(
            click(
                &mut d,
                ev(MouseEventKind::LeftDown, 100, 100, 1100),
                ev(MouseEventKind::LeftUp, 220, 100, 1250),
            )
            .map(|t| t.kind),
            Some(TriggerKind::Drag)
        );

        // KeyDown mid-press dismisses without wiping button_down / history.
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 1400));
        assert_eq!(
            d.on_event(RawMouseEvent::key_down(1420)),
            Some(Event::Dismiss)
        );
        assert_eq!(
            trigger(d.on_event(ev(MouseEventKind::LeftUp, 220, 100, 1550))).map(|t| t.kind),
            Some(TriggerKind::Drag)
        );
    }

    #[test]
    fn move_events_are_inert() {
        let mut d = detector();
        assert_eq!(d.on_event(ev(MouseEventKind::Move, 10, 10, 1000)), None);
        assert_eq!(d.on_event(RawMouseEvent::wake()), None);
    }

    #[test]
    fn hold_remaining_ms_tracks_countdown_and_stops_when_idle_or_dragged() {
        let mut d = detector();
        assert_eq!(d.hold_remaining_ms(1_000, 500), None);

        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 1_000));
        assert_eq!(d.hold_remaining_ms(1_000, 500), Some(500));
        assert_eq!(d.hold_remaining_ms(1_350, 500), Some(150));
        assert_eq!(d.hold_remaining_ms(1_600, 500), Some(0));

        // Dragging past 8px cancels pending hold immediately.
        d.on_event(ev(MouseEventKind::Move, 120, 100, 1_200));
        assert_eq!(d.hold_remaining_ms(1_300, 500), None);

        // Fresh press that fires hold returns None afterwards.
        d.on_event(ev(MouseEventKind::LeftUp, 120, 100, 1_300));
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 2_000));
        assert!(trigger(d.tick(2_500, 500)).is_some());
        assert_eq!(d.hold_remaining_ms(2_600, 500), None);
    }

    #[test]
    fn timestamps_wrapping_past_u32_max_still_measure_correctly() {
        let mut d = detector();
        let start = u32::MAX - 100;
        let t = click(
            &mut d,
            ev(MouseEventKind::LeftDown, 100, 100, start),
            ev(MouseEventKind::LeftUp, 200, 100, start.wrapping_add(300)),
        );
        assert_eq!(t.map(|t| t.kind), Some(TriggerKind::Drag));
    }

    #[test]
    fn cursor_and_clipboard_snapshots_reach_the_trigger() {
        let mut d = detector();
        let mut down = ev(MouseEventKind::LeftDown, 100, 100, 1000);
        down.cursor = 0xBEEF;
        down.clipboard_sequence = 42;
        let mut up = ev(MouseEventKind::LeftUp, 200, 100, 1200);
        up.cursor = 0xCAFE;
        up.clipboard_sequence = 43;

        let t = click(&mut d, down, up).unwrap();
        assert_eq!(t.down_cursor, 0xBEEF);
        assert_eq!(t.up_cursor, 0xCAFE);
        assert_eq!(t.clipboard_sequence, 43);
        assert_eq!(t.release_ms, 1200);
    }

    #[test]
    fn saw_ibeam_propagates_for_drag_only() {
        let mut d = detector();
        let down = ev(MouseEventKind::LeftDown, 100, 100, 1000);
        let mut up = ev(MouseEventKind::LeftUp, 220, 180, 1200);
        up.saw_ibeam = true;
        let t = click(&mut d, down, up).unwrap();
        assert_eq!(t.kind, TriggerKind::Drag);
        assert!(t.saw_ibeam);

        let mut d2 = detector();
        assert!(
            click(
                &mut d2,
                ev(MouseEventKind::LeftDown, 100, 100, 1000),
                ev(MouseEventKind::LeftUp, 100, 100, 1050)
            )
            .is_none()
        );
        let mut up2 = ev(MouseEventKind::LeftUp, 100, 100, 1180);
        up2.saw_ibeam = true;
        let t2 = click(&mut d2, ev(MouseEventKind::LeftDown, 100, 100, 1120), up2).unwrap();
        assert_eq!(t2.kind, TriggerKind::DoubleClick);
        assert!(!t2.saw_ibeam);
    }

    #[test]
    fn plain_drag_past_five_seconds_without_activity_is_rejected() {
        let mut d = detector();
        assert_eq!(
            click(
                &mut d,
                ev(MouseEventKind::LeftDown, 100, 100, 1_000),
                ev(MouseEventKind::LeftUp, 300, 100, 5_900),
            )
            .map(|t| t.kind),
            Some(TriggerKind::Drag)
        );
        assert_eq!(
            click(
                &mut d,
                ev(MouseEventKind::LeftDown, 100, 100, 10_000),
                ev(MouseEventKind::LeftUp, 300, 100, 16_000),
            ),
            None
        );
    }

    #[test]
    fn plain_drag_renews_with_moves_up_to_fifteen_seconds_and_stops_after_idle_gap() {
        let mut d = detector();
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 1_000));
        for (i, t) in [4_000_u32, 7_000, 10_000, 13_000].into_iter().enumerate() {
            d.on_event(ev(MouseEventKind::Move, 100 + (i as i32 + 1) * 40, 100, t));
        }
        assert_eq!(
            trigger(d.on_event(ev(MouseEventKind::LeftUp, 300, 100, 14_000))).map(|t| t.kind),
            Some(TriggerKind::Drag)
        );

        // Mid-drag stall (> 4s after base window) cannot be resurrected by a late move.
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 20_000));
        d.on_event(ev(MouseEventKind::Move, 160, 100, 22_000));
        d.on_event(ev(MouseEventKind::Move, 220, 100, 27_500));
        assert_eq!(
            trigger(d.on_event(ev(MouseEventKind::LeftUp, 260, 100, 30_000))),
            None
        );

        // Continuous moves past the 15s plain cap are still rejected.
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 40_000));
        for (i, t) in [43_000_u32, 46_000, 49_000, 52_000, 55_000]
            .into_iter()
            .enumerate()
        {
            d.on_event(ev(MouseEventKind::Move, 100 + (i as i32 + 1) * 40, 100, t));
        }
        assert_eq!(
            trigger(d.on_event(ev(MouseEventKind::LeftUp, 340, 100, 56_000))),
            None
        );
    }

    #[test]
    fn wheel_drag_renews_up_to_thirty_seconds_and_rejects_idle_or_over_cap() {
        let mut d = detector();
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 1_000));
        for t in [
            4_000_u32, 7_000, 10_000, 13_000, 16_000, 19_000, 22_000, 25_000,
        ] {
            d.on_event(ev(MouseEventKind::Wheel, 100, 100, t));
        }
        assert_eq!(
            trigger(d.on_event(ev(MouseEventKind::LeftUp, 120, 100, 28_000))).map(|t| t.kind),
            Some(TriggerKind::Drag)
        );

        // Idle gap > 4s after wheel rejects release.
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 40_000));
        d.on_event(ev(MouseEventKind::Wheel, 100, 100, 44_000));
        assert_eq!(
            trigger(d.on_event(ev(MouseEventKind::LeftUp, 120, 100, 50_000))),
            None
        );

        // Over 30s total cap is rejected even with continuous wheel events.
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 60_000));
        for t in (63_000_u32..=90_000).step_by(3_000) {
            d.on_event(ev(MouseEventKind::Wheel, 100, 100, t));
        }
        assert_eq!(
            trigger(d.on_event(ev(MouseEventKind::LeftUp, 120, 100, 91_000))),
            None
        );
    }

    #[test]
    fn ibeam_drag_renews_up_to_thirty_seconds_and_rejects_over_cap() {
        let mut d = detector();
        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 1_000));
        for (i, t) in (4_000_u32..=25_000).step_by(3_000).enumerate() {
            d.on_event(ev(MouseEventKind::Move, 100 + (i as i32 + 1) * 30, 100, t));
        }
        let mut up_ok = ev(MouseEventKind::LeftUp, 360, 100, 28_000);
        up_ok.saw_ibeam = true;
        assert_eq!(
            trigger(d.on_event(up_ok)).map(|t| t.kind),
            Some(TriggerKind::Drag)
        );

        d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 40_000));
        for (i, t) in (43_000_u32..=70_000).step_by(3_000).enumerate() {
            d.on_event(ev(MouseEventKind::Move, 100 + (i as i32 + 1) * 30, 100, t));
        }
        let mut up_over = ev(MouseEventKind::LeftUp, 420, 100, 71_000);
        up_over.saw_ibeam = true;
        assert_eq!(trigger(d.on_event(up_over)), None);
    }

    #[test]
    fn wheel_while_holding_left_button_selects_with_small_travel_and_cancels_hold() {
        let mut d = detector();
        assert_eq!(
            d.on_event(ev(MouseEventKind::LeftDown, 100, 100, 1_000)),
            Some(Event::Dismiss)
        );
        assert_eq!(
            d.on_event(ev(MouseEventKind::Wheel, 100, 100, 1_200)),
            Some(Event::Dismiss)
        );
        assert_eq!(d.hold_remaining_ms(1_300, 500), None);
        assert!(d.tick(1_700, 500).is_none());
        let t = trigger(d.on_event(ev(MouseEventKind::LeftUp, 102, 100, 2_000)))
            .expect("wheel-assisted drag should trigger even with < 8px travel");
        assert_eq!(t.kind, TriggerKind::Drag);
    }

    #[test]
    fn drag_activating_unfocused_window_and_overshooting_edge_selects() {
        let mut d = detector();
        let mut down = ev(MouseEventKind::LeftDown, 100, 100, 1_000);
        down.foreground_hwnd = 0xAAAA;
        down.foreground_rect = Rect {
            left: 900,
            top: 0,
            right: 1600,
            bottom: 800,
        };
        let mut up = ev(MouseEventKind::LeftUp, 100, 750, 2_000);
        up.hwnd = 0x9999;
        up.root_hwnd = 0x9999;
        up.foreground_hwnd = HWND;
        let t = click(&mut d, down, up)
            .expect("overshoot after activating unfocused window should select");
        assert_eq!(t.kind, TriggerKind::Drag);
        assert_eq!(t.hwnd, HWND);
    }

    #[test]
    fn dragging_unfocused_window_title_bar_is_still_rejected() {
        let mut d = detector();
        let mut down = ev(MouseEventKind::LeftDown, 100, 100, 1_000);
        down.foreground_hwnd = 0xAAAA;
        let mut up = ev(MouseEventKind::LeftUp, 250, 100, 2_000);
        up.hwnd = 0x9999;
        up.root_hwnd = 0x9999;
        up.foreground_hwnd = HWND;
        up.foreground_rect = Rect {
            left: 150,
            top: 0,
            right: 950,
            bottom: 600,
        };
        assert_eq!(click(&mut d, down, up), None);
    }
}
