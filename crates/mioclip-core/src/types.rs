//! Core value types for a captured selection.
//!
//! Coordinates are **physical screen pixels** throughout. Converting to logical
//! units is the UI layer's job, since only it knows the target monitor's DPI.

/// Which capture strategy produced the text.
///
/// Numbering mirrors `selection-hook` so debug output is comparable against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaptureMethod {
    #[default]
    None = 0,
    /// UI Automation `TextPattern`. The only path that yields real geometry.
    UiAutomation = 1,
    /// UIA `LegacyIAccessible` pattern on the focused element.
    LegacyAccessible = 2,
    /// Raw MSAA `IAccessible::get_accSelection`.
    Accessible = 3,
    /// Synthesised Ctrl+C, read from the clipboard. Last resort.
    Clipboard = 99,
}

/// How much positional information we actually have.
///
/// Callers must branch on this rather than assuming the geometry fields are
/// populated: the clipboard fallback can never know where the text is on screen,
/// so it always degrades to a mouse-derived level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum PosLevel {
    /// Nothing usable. Fall back to the current cursor position.
    #[default]
    None = 0,
    /// A single mouse point (e.g. double-click to select a word).
    MouseSingle = 1,
    /// Mouse-down and mouse-up points (a drag).
    MouseDual = 2,
    /// Real text-range corners from `GetBoundingRectangles`.
    SelFull = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    /// Squared distance. Squared so thresholds stay in integer arithmetic —
    /// every comparison against it squares the threshold instead of taking a
    /// root, which keeps the results exact.
    pub fn distance_sq(self, other: Self) -> i64 {
        let dx = (self.x - other.x) as i64;
        let dy = (self.y - other.y) as i64;
        dx * dx + dy * dy
    }
}

/// Screen rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    /// Whether the window moved or resized between two samples.
    ///
    /// All four edges are compared, not just the origin: a resize with a pinned
    /// top-left (dragging the bottom-right corner) moves no origin at all, yet
    /// is just as surely not a text selection.
    pub fn moved_beyond(self, other: Self, tolerance: i32) -> bool {
        (self.left - other.left).abs() > tolerance
            || (self.top - other.top).abs() > tolerance
            || (self.right - other.right).abs() > tolerance
            || (self.bottom - other.bottom).abs() > tolerance
    }
}

/// Where the action bar should sit relative to [`Anchor::point`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Bar's top edge goes at the anchor.
    Below,
    /// Bar's bottom edge goes at the anchor.
    Above,
}

/// Where to put the bar: a band it must not cover, and a preferred side.
///
/// Deliberately not a single point. A point is only meaningful for one of the
/// two sides, and the bar has to be able to flip when the preferred side does
/// not fit — flipping around a point computed for "below" swings the bar back
/// over the very text it was clearing. Observed at the bottom of a screen: the
/// bar landed exactly on the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Anchor {
    /// Where the bar is centred horizontally.
    pub x: i32,
    /// Top of the region to keep clear — the selection, less its gap.
    pub avoid_top: i32,
    /// Bottom of the same region, plus its gap.
    pub avoid_bottom: i32,
    /// Which side to use when both fit.
    pub place: Place,
}

impl Anchor {
    /// An anchor around a single point, for callers with nothing to avoid.
    pub fn at(point: Point, place: Place) -> Self {
        Self {
            x: point.x,
            avoid_top: point.y,
            avoid_bottom: point.y,
            place,
        }
    }
}

/// Gap in logical pixels (DIP) between the selection and the bar.
const BAR_GAP_TEXT_DIP: f64 = 8.0;
/// Larger gap in logical pixels (DIP) when anchoring off the mouse, to clear the cursor glyph.
const BAR_GAP_MOUSE_DIP: f64 = 14.0;
/// Internal upward placement bias (`0.0..=1.0`).
/// `0.45` keeps the bar slightly biased below while letting selections ending
/// just above the midpoint pop above.
const ABOVE_BIAS: f64 = 0.45;

/// Assumed line height in logical pixels (DIP) when the capture layer reported no text geometry.
const TYPICAL_LINE_HEIGHT_DIP: f64 = 20.0;

/// A captured text selection plus everything needed to place a bar next to it.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub text: String,
    /// Optional rich HTML fragment captured alongside `text` (from Windows `CF_HTML`).
    pub html: Option<String>,
    /// Whether `text` is still unread.
    ///
    /// There is a selection — the cursor was over text and the app is one we
    /// can provoke a copy from — but reading it has been put off until someone
    /// asks for it. `text` is empty and must not be treated as the answer.
    ///
    /// # Why the text is not simply read
    ///
    /// Reading it means synthesising a copy and waiting for the clipboard, and
    /// on a desktop where anything else watches the clipboard that wait is
    /// about a second — a fixed window between the copying app and the watcher,
    /// which nothing on this side can shorten. Paying it before the bar appears
    /// makes every selection in such an app feel broken.
    ///
    /// Nothing about the bar needs the text: its position comes from the
    /// gesture, and its buttons can be offered unfiltered. Only *running* an
    /// action needs it, and by then the user has clicked, which both proves
    /// they want it and hides the wait behind their own reaction time. Most
    /// selections are never acted on at all, so most of the time the cost is
    /// never paid — and the user's clipboard is never disturbed either.
    pub deferred: bool,

    pub method: CaptureMethod,
    pub pos_level: PosLevel,

    /// Text-range corners. Meaningful only when `pos_level == SelFull`.
    pub start_top: Point,
    pub start_bottom: Point,
    pub end_top: Point,
    pub end_bottom: Point,

    /// Mouse-down / mouse-up points of the gesture that triggered capture.
    pub mouse_start: Point,
    pub mouse_end: Point,

    /// Foreground process executable basename, lowercased (e.g. `"chrome.exe"`).
    pub process: String,
    /// Foreground window handle at capture time, as a raw pointer value.
    pub hwnd: isize,
    /// The gesture kind that provoked this selection, if known.
    pub trigger_kind: Option<crate::hook::gesture::TriggerKind>,
    /// Whether the selection occurred in an editable control (e.g. input box, text editor).
    pub is_editable: bool,
    /// Optional placement side override from an `adapter` rule.
    pub prefer_place: Option<Place>,
}

impl Selection {
    /// Whether this selection was triggered by a mouse-hold gesture.
    pub fn is_hold(&self) -> bool {
        self.trigger_kind == Some(crate::hook::gesture::TriggerKind::Hold)
    }

    /// Whether the target selection supports pasting (editable control or hold gesture).
    pub fn can_paste(&self) -> bool {
        self.is_hold() || self.is_editable
    }

    /// Whether the target selection supports cutting (must be editable and not hold).
    pub fn can_cut(&self) -> bool {
        self.is_editable && !self.is_hold()
    }

    /// Whether there is nothing here worth showing a bar for.
    ///
    /// A [deferred](Self::deferred) selection or a [hold](Self::is_hold) is *not* empty.
    pub fn is_empty(&self) -> bool {
        if self.is_hold() || self.can_paste() {
            return false;
        }
        !self.deferred && self.text.trim().is_empty()
    }

    /// True when the gesture ran top-to-bottom, or left-to-right on one line.
    ///
    /// Drag direction decides which end of the selection the bar hangs off:
    /// dragging down means the user's attention — and cursor — ended at the
    /// bottom, so the bar goes there rather than jumping back to the start.
    ///
    /// The vertical comparison has to tolerate a wobble. A hand dragging along
    /// a line of text does not travel level, and an exact comparison hands the
    /// decision to a stray pixel: a left-to-right drag that ended 10 px above
    /// where it started was read as backwards, and the bar appeared at the far
    /// end of the selection from the cursor. Below one line of travel the
    /// gesture cannot have changed line, so `x` decides.
    fn dragged_forward_with(&self, line_h: i32) -> bool {
        let dy = self.mouse_end.y - self.mouse_start.y;
        if dy.abs() <= line_h {
            return self.mouse_end.x >= self.mouse_start.x;
        }
        dy > 0
    }

    /// Height of the selection's first line, when it is known.
    ///
    /// Only meaningful alongside `SelFull` geometry; the fallback covers the
    /// mouse-only levels and any app that reports a degenerate rect.
    fn line_height_scaled(&self, scale: f64) -> i32 {
        let measured = self.start_bottom.y - self.start_top.y;
        if measured > 0 {
            measured
        } else {
            (TYPICAL_LINE_HEIGHT_DIP * scale.max(1.0)).round() as i32
        }
    }

    /// Slightly below-biased automatic placement side following the user's release cursor.
    ///
    /// Uses an internal `0.45` upward bias:
    /// - Multi-line `SelFull`: `cut_y = sel_top + sel_height * 0.45`
    /// - Single-line `SelFull`: `cut_y = sel_top - 0.10 * line_h`
    /// - `MouseDual`: `threshold = 0.60 * line_h`
    /// - `MouseSingle` / `None`: `Place::Below`.
    fn auto_place(&self, line_h: i32) -> Place {
        let p = ABOVE_BIAS;
        match self.pos_level {
            PosLevel::SelFull => {
                // A clearly downward drag should stay Below even when a tall multi-block
                // selection pushes `cut_y` slightly below `mouse_end.y`.
                if self.mouse_start != Point::default()
                    && self.mouse_end != Point::default()
                    && self.mouse_end.y > self.mouse_start.y + (line_h / 2).max(6)
                {
                    return Place::Below;
                }
                let sel_top = self.start_top.y.min(self.end_top.y);
                let sel_bottom = self.start_bottom.y.max(self.end_bottom.y);
                let sel_height = (sel_bottom - sel_top).max(line_h);
                let cut_y = if sel_height > (line_h * 3) / 2 {
                    sel_top + (sel_height as f64 * p).round() as i32
                } else {
                    sel_top + ((p - 0.5) * 2.0 * line_h as f64).round() as i32
                };
                if self.mouse_end.y < cut_y {
                    Place::Above
                } else {
                    Place::Below
                }
            }
            PosLevel::MouseDual => {
                let threshold = ((0.75 - p) * 2.0 * line_h as f64).round() as i32;
                if self.mouse_end.y < self.mouse_start.y - threshold {
                    Place::Above
                } else {
                    Place::Below
                }
            }
            PosLevel::MouseSingle | PosLevel::None => Place::Below,
        }
    }

    /// Best anchor for the action bar, or `None` when the caller should fall
    /// back to the live cursor position.
    ///
    /// `extra_gap` is the user's spacing preference in logical pixels (DIP),
    /// added to the built-in logical gap.
    pub fn anchor(&self, extra_gap: i32) -> Option<Anchor> {
        self.anchor_with(extra_gap, 1.0)
    }

    /// Compute the action bar anchor using DIP-scaled gaps and the internal
    /// below-biased auto placement rule.
    pub fn anchor_with(&self, extra_gap_dip: i32, scale: f64) -> Option<Anchor> {
        let scale = scale.max(1.0);
        let line_h = self.line_height_scaled(scale);
        let text_gap = ((BAR_GAP_TEXT_DIP + extra_gap_dip as f64) * scale).round() as i32;
        let mouse_gap = ((BAR_GAP_MOUSE_DIP + extra_gap_dip as f64) * scale).round() as i32;
        let place = self.prefer_place.unwrap_or_else(|| self.auto_place(line_h));

        match self.pos_level {
            PosLevel::None => None,

            // Anchored to the text itself. Drag direction chooses the end the
            // cursor finished at; `avoid_top`/`avoid_bottom` cover the whole
            // selection so a flip at the screen edge still clears the text.
            PosLevel::SelFull => {
                let anchor_x = if self.mouse_end != Point::default() {
                    let start_mid = Point::new(
                        self.start_top.x,
                        (self.start_top.y + self.start_bottom.y) / 2,
                    );
                    let end_mid =
                        Point::new(self.end_bottom.x, (self.end_top.y + self.end_bottom.y) / 2);
                    let endpoint_x = if end_mid.distance_sq(self.mouse_end)
                        <= start_mid.distance_sq(self.mouse_end)
                    {
                        self.end_bottom.x
                    } else {
                        self.start_top.x
                    };
                    // If AX snapped the endpoint to a distant block edge (e.g. cross-block
                    // `<h2>` -> `<p>` selections), keep `x` anchored at the release cursor
                    // while preserving AX's vertical avoid band.
                    if (endpoint_x - self.mouse_end.x).abs() > (80.0 * scale).round() as i32 {
                        self.mouse_end.x
                    } else {
                        endpoint_x
                    }
                } else if self.dragged_forward_with(line_h) {
                    self.end_bottom.x
                } else {
                    self.start_top.x
                };
                let sel_top = self.start_top.y.min(self.end_top.y);
                let sel_bottom = self.start_bottom.y.max(self.end_bottom.y);
                Some(Anchor {
                    x: anchor_x,
                    avoid_top: sel_top - text_gap,
                    avoid_bottom: sel_bottom + text_gap,
                    place,
                })
            }

            // Anchored near the release cursor.
            PosLevel::MouseDual => Some(Anchor {
                x: self.mouse_end.x,
                avoid_top: self.mouse_start.y.min(self.mouse_end.y) - mouse_gap,
                avoid_bottom: self.mouse_start.y.max(self.mouse_end.y) + mouse_gap,
                place,
            }),
            PosLevel::MouseSingle => Some(Anchor {
                x: self.mouse_end.x,
                avoid_top: self.mouse_end.y - mouse_gap,
                avoid_bottom: self.mouse_end.y + mouse_gap,
                place,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(pos_level: PosLevel) -> Selection {
        Selection {
            text: "hello".into(),
            pos_level,
            start_top: Point::new(100, 200),
            start_bottom: Point::new(100, 220),
            end_top: Point::new(300, 200),
            end_bottom: Point::new(300, 220),
            ..Default::default()
        }
    }

    #[test]
    fn none_level_defers_to_cursor() {
        assert!(sel(PosLevel::None).anchor(0).is_none());
    }

    #[test]
    fn forward_drag_hangs_bar_below_selection_end() {
        let mut s = sel(PosLevel::SelFull);
        s.mouse_start = Point::new(100, 205);
        s.mouse_end = Point::new(300, 215);

        let a = s.anchor(0).unwrap();
        assert_eq!(a.place, Place::Below);
        assert_eq!((a.x, a.avoid_bottom), (300, 228));
    }

    #[test]
    fn single_line_right_to_left_on_balance_line_stays_below_at_mouse_end() {
        let mut s = sel(PosLevel::SelFull);
        s.mouse_start = Point::new(300, 215);
        s.mouse_end = Point::new(100, 205);

        let a = s.anchor(0).unwrap();
        assert_eq!(a.place, Place::Below);
        assert_eq!((a.x, a.avoid_bottom), (100, 228));
    }

    #[test]
    fn single_line_ending_above_top_edge_prefers_below_until_clear_rise() {
        let mut s = sel(PosLevel::SelFull);
        s.mouse_start = Point::new(300, 215);
        // At 0.45 bias, cut_y = 200 - 2 = 198.
        s.mouse_end = Point::new(100, 199);
        let below = s.anchor(0).unwrap();
        assert_eq!(below.place, Place::Below);
        assert_eq!((below.x, below.avoid_bottom), (100, 228));

        // Ending at 195 (< 198) flips to Above.
        s.mouse_end = Point::new(100, 195);
        let above = s.anchor(0).unwrap();
        assert_eq!(above.place, Place::Above);
        assert_eq!((above.x, above.avoid_top), (100, 192));
    }

    #[test]
    fn multiline_bottom_right_to_top_left_places_above_and_lower_prefers_below() {
        let mut s = sel(PosLevel::SelFull);
        s.start_top = Point::new(100, 200);
        s.start_bottom = Point::new(100, 220);
        s.end_top = Point::new(300, 260);
        s.end_bottom = Point::new(300, 280);
        s.mouse_start = Point::new(300, 272);
        // At 0.45 bias, cut_y = 200 + 80 * 0.45 = 236 (midline = 240).
        s.mouse_end = Point::new(100, 212);

        let a = s.anchor(0).unwrap();
        assert_eq!(a.place, Place::Above);
        assert_eq!((a.x, a.avoid_top), (100, 192));

        // Even dragging bottom-right to top-right inside upper 45% pops Above.
        s.mouse_end = Point::new(300, 212);
        assert_eq!(s.anchor(0).unwrap().place, Place::Above);

        // Just above the midline (y=235 < 236) pops Above.
        s.mouse_end = Point::new(100, 235);
        assert_eq!(s.anchor(0).unwrap().place, Place::Above);

        // At/below midline (y=240 >= 236) prefers Below.
        s.mouse_end = Point::new(100, 240);
        assert_eq!(s.anchor(0).unwrap().place, Place::Below);
    }

    #[test]
    fn same_line_drag_counts_as_forward() {
        let mut s = sel(PosLevel::SelFull);
        s.mouse_start = Point::new(100, 210);
        s.mouse_end = Point::new(300, 210);

        assert_eq!(s.anchor(0).unwrap().place, Place::Below);
    }

    /// From a real log: dragging left to right along one line, ending 10 px
    /// above where it started. An exact y comparison called that backwards and
    /// anchored the bar to the *left* end of the selection, far from the cursor.
    #[test]
    fn a_wobble_upward_does_not_reverse_a_left_to_right_drag() {
        let mut s = sel(PosLevel::SelFull);
        s.start_top = Point::new(-1451, 588);
        s.start_bottom = Point::new(-1451, 617);
        s.end_top = Point::new(-905, 588);
        s.end_bottom = Point::new(-905, 617);
        s.mouse_start = Point::new(-1449, 599);
        s.mouse_end = Point::new(-907, 589);

        let a = s.anchor(0).unwrap();
        assert_eq!(a.place, Place::Below);
        assert_eq!(a.x, -905, "the end the cursor finished at");
    }

    /// A drag starting below the line and ending clearly above the top edge
    /// anchors horizontally to `start_top.x` and flips Above.
    #[test]
    fn a_drag_up_a_whole_line_anchors_at_start() {
        let mut s = sel(PosLevel::SelFull);
        s.mouse_start = Point::new(300, 240); // one line below start_top
        s.mouse_end = Point::new(100, 185); // clearly above top edge (200 - 10)

        let a = s.anchor(0).unwrap();
        assert_eq!(a.place, Place::Above);
        assert_eq!(a.x, 100);
    }

    #[test]
    fn double_click_anchors_off_the_mouse_not_the_stale_text_rect() {
        let mut s = sel(PosLevel::MouseSingle);
        s.mouse_start = Point::new(150, 500);
        s.mouse_end = Point::new(150, 500);

        let a = s.anchor(0).unwrap();
        assert_eq!(a.place, Place::Below);
        assert_eq!((a.x, a.avoid_bottom), (150, 514));
    }

    /// Dragging upward past 0.6 line height (12px at 100% DPI) hangs the bar
    /// above the release cursor; a smaller upward drift prefers Below.
    #[test]
    fn an_upward_mouse_drag_hangs_above_the_release_cursor() {
        let mut s = sel(PosLevel::MouseDual);
        s.mouse_start = Point::new(300, 500);
        s.mouse_end = Point::new(100, 490); // -10px < 12px threshold
        assert_eq!(s.anchor(0).unwrap().place, Place::Below);

        s.mouse_end = Point::new(100, 475); // -25px > 12px threshold
        let a = s.anchor(0).unwrap();
        assert_eq!(a.place, Place::Above);
        assert_eq!(
            (a.x, a.avoid_top),
            (100, 461),
            "above y=475, near the release cursor, not below y=500"
        );

        let mut tall = sel(PosLevel::MouseDual);
        tall.mouse_start = Point::new(1200, 950);
        tall.mouse_end = Point::new(460, 465);

        let b = tall.anchor(0).unwrap();
        assert_eq!(b.place, Place::Above);
        assert_eq!((b.x, b.avoid_top), (460, 451));
    }

    #[test]
    fn a_downward_mouse_drag_hangs_below_the_release_cursor() {
        let mut s = sel(PosLevel::MouseDual);
        s.mouse_start = Point::new(100, 460);
        s.mouse_end = Point::new(300, 500);

        let a = s.anchor(0).unwrap();
        assert_eq!(a.place, Place::Below);
        assert_eq!((a.x, a.avoid_bottom), (300, 514));
    }

    #[test]
    fn the_user_gap_adds_to_the_built_in_one() {
        let mut s = sel(PosLevel::MouseDual);
        s.mouse_start = Point::new(100, 500);
        s.mouse_end = Point::new(100, 500);
        assert_eq!(s.anchor(10).unwrap().avoid_bottom, 500 + 14 + 10);

        let mut t = sel(PosLevel::SelFull);
        t.mouse_start = Point::new(100, 205);
        t.mouse_end = Point::new(300, 215);
        assert_eq!(t.anchor(10).unwrap().avoid_bottom, 220 + 8 + 10);
    }

    #[test]
    fn hidpi_scale_applies_to_gaps_offset_and_typical_line_height() {
        let mut s = sel(PosLevel::SelFull);
        s.mouse_start = Point::new(100, 205);
        s.mouse_end = Point::new(300, 215);
        let a = s.anchor_with(10, 2.0).unwrap();
        // (8 + 10) * 2.0 = 36 physical px = 18 logical DIP.
        assert_eq!(a.avoid_top, 200 - 36);
        assert_eq!(a.avoid_bottom, 220 + 36);

        let mut m = Selection {
            pos_level: PosLevel::MouseDual,
            mouse_start: Point::new(100, 500),
            mouse_end: Point::new(200, 480), // -20px at 200% DPI is < 0.6 * 40px (24px)
            ..Default::default()
        };
        let ma = m.anchor_with(10, 2.0).unwrap();
        assert_eq!(ma.place, Place::Below);
        // (14 + 10) * 2.0 = 48 physical px = 24 logical DIP.
        assert_eq!(ma.avoid_bottom, 500 + 48);

        m.mouse_end = Point::new(200, 470); // -30px exceeds 24px threshold
        assert_eq!(m.anchor_with(0, 2.0).unwrap().place, Place::Above);
    }

    /// The band covers the whole selection, not just the end it hangs off, so
    /// that a flip at the edge of the screen still clears the text.
    #[test]
    fn the_avoided_band_spans_the_whole_selection() {
        let mut s = sel(PosLevel::SelFull);
        s.mouse_start = Point::new(100, 205);
        s.mouse_end = Point::new(300, 215);

        let a = s.anchor(0).unwrap();
        assert_eq!(a.avoid_top, 200 - 8, "above the first line");
        assert_eq!(a.avoid_bottom, 220 + 8, "below the last line");
    }

    #[test]
    fn whitespace_only_selection_is_empty() {
        let mut s = sel(PosLevel::SelFull);
        s.text = "  \r\n\t ".into();
        assert!(s.is_empty());
    }

    /// The trap this guards: a deferred selection carries no text yet, and
    /// anything that reads that as "nothing was selected" drops every selection
    /// in the apps the deferred path exists for.
    #[test]
    fn a_deferred_selection_is_unread_not_empty() {
        let s = Selection {
            text: String::new(),
            deferred: true,
            pos_level: PosLevel::MouseDual,
            ..Default::default()
        };
        assert!(!s.is_empty());
    }

    /// The bar has to be placeable before the text exists — that is the whole
    /// point of deferring. Position comes from the gesture, which is known.
    #[test]
    fn a_deferred_selection_can_still_be_anchored() {
        let mut s = Selection {
            deferred: true,
            pos_level: PosLevel::MouseDual,
            ..Default::default()
        };
        s.mouse_start = Point::new(300, 480);
        s.mouse_end = Point::new(100, 500);

        let a = s.anchor(0).expect("the gesture is enough to place the bar");
        assert_eq!((a.x, a.avoid_bottom), (100, 514));
    }

    #[test]
    fn a_hold_selection_is_not_empty() {
        let s = Selection {
            text: String::new(),
            deferred: false,
            trigger_kind: Some(crate::hook::gesture::TriggerKind::Hold),
            ..Default::default()
        };
        assert!(s.is_hold());
        assert!(!s.is_empty());
    }

    #[test]
    fn a_hold_with_text_is_still_a_hold() {
        let s = Selection {
            text: "some text".into(),
            deferred: false,
            trigger_kind: Some(crate::hook::gesture::TriggerKind::Hold),
            ..Default::default()
        };
        assert!(s.is_hold());
        assert!(!s.is_empty());
    }

    #[test]
    fn test_selection_can_paste_and_can_cut() {
        // Read-only webpage selection: can_paste and can_cut must be false
        let readonly_sel = Selection {
            text: "read only text from github or wikipedia".into(),
            is_editable: false,
            ..Default::default()
        };
        assert!(!readonly_sel.can_paste());
        assert!(!readonly_sel.can_cut());

        // Editable input field selection: can_paste and can_cut must be true
        let editable_sel = Selection {
            text: "editable text in input or editor".into(),
            is_editable: true,
            ..Default::default()
        };
        assert!(editable_sel.can_paste());
        assert!(editable_sel.can_cut());

        // Hold gesture: can_paste must be true, can_cut false (since nothing selected to cut)
        let hold_sel = Selection {
            text: String::new(),
            is_editable: false,
            trigger_kind: Some(crate::hook::gesture::TriggerKind::Hold),
            ..Default::default()
        };
        assert!(hold_sel.can_paste());
        assert!(!hold_sel.can_cut());

        // Editable input field Hold gesture: can_paste must be true, can_cut false
        let editable_hold = Selection {
            text: String::new(),
            is_editable: true,
            trigger_kind: Some(crate::hook::gesture::TriggerKind::Hold),
            ..Default::default()
        };
        assert!(editable_hold.can_paste());
        assert!(!editable_hold.can_cut());

        // Empty selection in editable input field (e.g. double click on empty insertion point):
        // can_paste is true, and is_empty() must be false so the Paste button can be shown
        let empty_editable = Selection {
            text: String::new(),
            is_editable: true,
            trigger_kind: Some(crate::hook::gesture::TriggerKind::DoubleClick),
            ..Default::default()
        };
        assert!(empty_editable.can_paste());
        assert!(!empty_editable.is_empty());

        // Empty selection in non-editable area: is_empty() is true
        let empty_non_editable = Selection {
            text: String::new(),
            is_editable: false,
            trigger_kind: Some(crate::hook::gesture::TriggerKind::DoubleClick),
            ..Default::default()
        };
        assert!(!empty_non_editable.can_paste());
        assert!(empty_non_editable.is_empty());
    }

    #[test]
    fn prefer_place_overrides_auto_placement() {
        let mut s = sel(PosLevel::SelFull);
        s.mouse_start = Point::new(300, 215);
        s.mouse_end = Point::new(100, 185);
        assert_eq!(s.anchor(0).unwrap().place, Place::Above);

        s.prefer_place = Some(Place::Below);
        assert_eq!(s.anchor(0).unwrap().place, Place::Below);
    }

    #[test]
    fn diagonal_single_line_left_to_right_exceeding_line_height_anchors_at_end() {
        let mut s = sel(PosLevel::SelFull);
        s.start_top = Point::new(100, 300);
        s.start_bottom = Point::new(100, 316);
        s.end_top = Point::new(500, 300);
        s.end_bottom = Point::new(500, 316);
        s.mouse_start = Point::new(100, 320);
        s.mouse_end = Point::new(500, 295);

        assert_eq!(s.anchor(0).unwrap().x, 500);
    }

    #[test]
    fn diagonal_single_line_right_to_left_exceeding_line_height_anchors_at_start() {
        let mut s = sel(PosLevel::SelFull);
        s.start_top = Point::new(100, 300);
        s.start_bottom = Point::new(100, 316);
        s.end_top = Point::new(500, 300);
        s.end_bottom = Point::new(500, 316);
        s.mouse_start = Point::new(500, 295);
        s.mouse_end = Point::new(100, 325);

        assert_eq!(s.anchor(0).unwrap().x, 100);
    }

    #[test]
    fn downward_multiline_cross_block_drag_stays_below_near_cursor() {
        // Mirrors GitHub `<h2>All workflows</h2>` -> `<p>Showing runs from all workflows</p>`
        // where AX endpoint snapped to the left block edge (`x = 200`) far from cursor (`x = 430`).
        let s = Selection {
            text: "All workflows\nShowing runs from all workflows".into(),
            pos_level: PosLevel::SelFull,
            start_top: Point::new(200, 200),
            start_bottom: Point::new(200, 235),
            end_top: Point::new(200, 270),
            end_bottom: Point::new(200, 290),
            mouse_start: Point::new(225, 215),
            mouse_end: Point::new(430, 238),
            ..Default::default()
        };
        let a = s.anchor_with(0, 1.0).unwrap();
        assert_eq!(a.place, Place::Below);
        assert_eq!(a.x, 430);
        assert_eq!(a.avoid_bottom, 298);
    }

    #[test]
    fn upward_multiline_drag_still_places_above_near_top_left_cursor() {
        let s = Selection {
            text: "All workflows\nShowing runs from all workflows".into(),
            pos_level: PosLevel::SelFull,
            start_top: Point::new(200, 200),
            start_bottom: Point::new(200, 235),
            end_top: Point::new(450, 270),
            end_bottom: Point::new(450, 290),
            mouse_start: Point::new(450, 280),
            mouse_end: Point::new(205, 210),
            ..Default::default()
        };
        let a = s.anchor_with(0, 1.0).unwrap();
        assert_eq!(a.place, Place::Above);
        assert_eq!(a.x, 200);
        assert_eq!(a.avoid_top, 192);
    }
}
