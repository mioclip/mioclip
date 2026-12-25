//! Mixed-DPI monitor layout and physical-to-logical coordinate conversion.
//!
//! Mirrors `nsh-platform-windows`'s `Screens::layout` so anchors, work areas,
//! and cursor positions match `WindowRef::set_bounds` and `open_window` on
//! multi-monitor setups with different DPI scales.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PhysRect {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MonitorInput {
    pub(crate) native: PhysRect,
    pub(crate) work: PhysRect,
    pub(crate) scale: f32,
    pub(crate) primary: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LaidOutScreen {
    pub(crate) native: PhysRect,
    pub(crate) scale: f32,
    pub(crate) primary: bool,
    pub(crate) origin_x: f32,
    pub(crate) origin_y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) work_logical: [f32; 4],
}

impl LaidOutScreen {
    pub(crate) fn phys_x_to_logical(&self, x: i32) -> f64 {
        f64::from(self.origin_x) + (x - self.native.left) as f64 / f64::from(self.scale)
    }

    pub(crate) fn phys_y_to_logical(&self, y: i32) -> f64 {
        f64::from(self.origin_y) + (y - self.native.top) as f64 / f64::from(self.scale)
    }

    pub(crate) fn phys_point_to_logical(&self, pt: (i32, i32)) -> (f64, f64) {
        (self.phys_x_to_logical(pt.0), self.phys_y_to_logical(pt.1))
    }

    fn contains(&self, pt: (i32, i32)) -> bool {
        self.native.left <= pt.0
            && pt.0 < self.native.right
            && self.native.top <= pt.1
            && pt.1 < self.native.bottom
    }

    fn dist_sq_to(&self, pt: (i32, i32)) -> i64 {
        let clamped_x = pt.0.clamp(self.native.left, self.native.right);
        let clamped_y = pt.1.clamp(self.native.top, self.native.bottom);
        let dx = i64::from(pt.0) - i64::from(clamped_x);
        let dy = i64::from(pt.1) - i64::from(clamped_y);
        dx * dx + dy * dy
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ScreenLayout(Vec<LaidOutScreen>);

#[derive(Clone, Copy)]
enum Side {
    Right,
    Left,
    Below,
    Above,
}

fn overlaps(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    let ox = (a.0 + a.2).min(b.0 + b.2) - a.0.max(b.0);
    let oy = (a.1 + a.3).min(b.1 + b.3) - a.1.max(b.1);
    ox > 0.0 && oy > 0.0
}

fn adjacent(parent: &LaidOutScreen, child: &LaidOutScreen) -> Option<((f32, f32), Side)> {
    let p = parent.native;
    let c = child.native;
    let y = parent.origin_y + (c.top - p.top) as f32 / parent.scale;
    let x = parent.origin_x + (c.left - p.left) as f32 / parent.scale;
    if p.top.max(c.top) <= p.bottom.min(c.bottom) {
        if c.left == p.right {
            return Some(((parent.origin_x + parent.width, y), Side::Right));
        }
        if c.right == p.left {
            return Some(((parent.origin_x - child.width, y), Side::Left));
        }
    }
    if p.left.max(c.left) <= p.right.min(c.right) {
        if c.top == p.bottom {
            return Some(((x, parent.origin_y + parent.height), Side::Below));
        }
        if c.bottom == p.top {
            return Some(((x, parent.origin_y - child.height), Side::Above));
        }
    }
    None
}

impl ScreenLayout {
    pub(crate) fn from_monitors(mut inputs: Vec<MonitorInput>) -> Self {
        inputs.retain(|m| {
            m.native.right > m.native.left && m.native.bottom > m.native.top && m.scale > 0.0
        });
        inputs.sort_by_key(|m| (!m.primary, m.native.left, m.native.top));
        let Some(primary_scale) = inputs.first().map(|m| m.scale) else {
            return Self(Vec::new());
        };

        let mut screens: Vec<LaidOutScreen> = inputs
            .iter()
            .map(|m| LaidOutScreen {
                native: m.native,
                scale: m.scale,
                primary: m.primary,
                origin_x: m.native.left as f32 / primary_scale,
                origin_y: m.native.top as f32 / primary_scale,
                width: (m.native.right - m.native.left) as f32 / m.scale,
                height: (m.native.bottom - m.native.top) as f32 / m.scale,
                work_logical: [0.0; 4],
            })
            .collect();

        let mut placed = vec![false; screens.len()];
        placed[0] = true;
        loop {
            let mut changed = false;
            for child in 1..screens.len() {
                if placed[child] {
                    continue;
                }
                let child_w = screens[child].width;
                let child_h = screens[child].height;
                let mut best: Option<(f32, (f32, f32))> = None;
                for parent in (0..screens.len()).filter(|&i| placed[i]) {
                    let Some((start, side)) = adjacent(&screens[parent], &screens[child]) else {
                        continue;
                    };
                    let mut origin = start;
                    for _ in 0..screens.len() {
                        let bounds = (origin.0, origin.1, child_w, child_h);
                        let Some(other) = (0..screens.len())
                            .filter(|&i| placed[i])
                            .map(|i| {
                                let s = &screens[i];
                                (s.origin_x, s.origin_y, s.width, s.height)
                            })
                            .find(|other| overlaps(bounds, *other))
                        else {
                            break;
                        };
                        match side {
                            Side::Right => origin.0 = other.0 + other.2,
                            Side::Left => origin.0 = other.0 - child_w,
                            Side::Below => origin.1 = other.1 + other.3,
                            Side::Above => origin.1 = other.1 - child_h,
                        }
                    }
                    let moved = (origin.0 - start.0).abs() + (origin.1 - start.1).abs();
                    if best.is_none_or(|(least, _)| moved < least) {
                        best = Some((moved, origin));
                    }
                }
                if let Some((_, origin)) = best {
                    screens[child].origin_x = origin.0;
                    screens[child].origin_y = origin.1;
                    placed[child] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        for (screen, input) in screens.iter_mut().zip(inputs.iter()) {
            screen.work_logical = [
                screen.origin_x + (input.work.left - screen.native.left) as f32 / screen.scale,
                screen.origin_y + (input.work.top - screen.native.top) as f32 / screen.scale,
                screen.origin_x + (input.work.right - screen.native.left) as f32 / screen.scale,
                screen.origin_y + (input.work.bottom - screen.native.top) as f32 / screen.scale,
            ];
        }

        Self(screens)
    }

    pub(crate) fn screen_for_point(&self, pt: (i32, i32)) -> Option<&LaidOutScreen> {
        if let Some(hit) = self.0.iter().find(|s| s.contains(pt)) {
            return Some(hit);
        }
        self.0.iter().min_by(|a, b| {
            a.dist_sq_to(pt)
                .cmp(&b.dist_sq_to(pt))
                .then_with(|| (!a.primary).cmp(&(!b.primary)))
        })
    }

    pub(crate) fn phys_point_to_logical(&self, pt: (i32, i32)) -> Option<(f64, f64)> {
        self.screen_for_point(pt)
            .map(|s| s.phys_point_to_logical(pt))
    }

    #[cfg(windows)]
    pub(crate) fn work_area_for_logical_point(&self, pt: (f32, f32)) -> Option<[f32; 4]> {
        let hit = self.0.iter().find(|s| {
            pt.0 >= s.origin_x
                && pt.0 < s.origin_x + s.width
                && pt.1 >= s.origin_y
                && pt.1 < s.origin_y + s.height
        });
        if let Some(s) = hit {
            return Some(s.work_logical);
        }
        self.0
            .iter()
            .min_by(|a, b| {
                let da = {
                    let cx = pt.0.clamp(a.origin_x, a.origin_x + a.width);
                    let cy = pt.1.clamp(a.origin_y, a.origin_y + a.height);
                    (pt.0 - cx) * (pt.0 - cx) + (pt.1 - cy) * (pt.1 - cy)
                };
                let db = {
                    let cx = pt.0.clamp(b.origin_x, b.origin_x + b.width);
                    let cy = pt.1.clamp(b.origin_y, b.origin_y + b.height);
                    (pt.0 - cx) * (pt.0 - cx) + (pt.1 - cy) * (pt.1 - cy)
                };
                da.total_cmp(&db)
                    .then_with(|| (!a.primary).cmp(&(!b.primary)))
            })
            .map(|s| s.work_logical)
    }

    #[cfg(windows)]
    pub(crate) fn current() -> Self {
        use windows::{
            Win32::{
                Foundation::{LPARAM, RECT},
                Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
                UI::{
                    HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
                    WindowsAndMessaging::MONITORINFOF_PRIMARY,
                },
            },
            core::BOOL,
        };

        unsafe extern "system" fn collect(
            monitor: HMONITOR,
            _: HDC,
            _: *mut RECT,
            data: LPARAM,
        ) -> BOOL {
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: `info` declares its exact size; `data` points to the `Vec` owned by `current`.
            unsafe {
                if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                    return true.into();
                }
                let rc = info.rcMonitor;
                if rc.right <= rc.left || rc.bottom <= rc.top {
                    return true.into();
                }
                let (mut dpi_x, mut dpi_y) = (96_u32, 96_u32);
                let scale = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y)
                    .is_ok()
                    && dpi_x > 0
                {
                    dpi_x.max(96) as f32 / 96.0
                } else {
                    1.0
                };
                let work = info.rcWork;
                let out = &mut *(data.0 as *mut Vec<MonitorInput>);
                out.push(MonitorInput {
                    native: PhysRect {
                        left: rc.left,
                        top: rc.top,
                        right: rc.right,
                        bottom: rc.bottom,
                    },
                    work: PhysRect {
                        left: work.left,
                        top: work.top,
                        right: work.right,
                        bottom: work.bottom,
                    },
                    scale,
                    primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
                });
                true.into()
            }
        }

        let mut inputs = Vec::new();
        // SAFETY: `collect` executes synchronously during `EnumDisplayMonitors`.
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(collect),
                LPARAM(&mut inputs as *mut _ as isize),
            );
        }
        Self::from_monitors(inputs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> PhysRect {
        PhysRect {
            left,
            top,
            right,
            bottom,
        }
    }

    fn mon(native: PhysRect, scale: f32, primary: bool) -> MonitorInput {
        MonitorInput {
            native,
            work: native,
            scale,
            primary,
        }
    }

    /// Mirrors `nsh-platform-windows` `Screen::native_bounds` origin conversion.
    fn nsh_to_phys(screen: &LaidOutScreen, logical_x: f64, logical_y: f64) -> (i32, i32) {
        let px = screen.native.left
            + ((logical_x as f32 - screen.origin_x) * screen.scale).round() as i32;
        let py = screen.native.top
            + ((logical_y as f32 - screen.origin_y) * screen.scale).round() as i32;
        (px, py)
    }

    fn assert_disjoint(layout: &ScreenLayout) {
        for (i, a) in layout.0.iter().enumerate() {
            let ab = (a.origin_x, a.origin_y, a.width, a.height);
            for b in &layout.0[i + 1..] {
                let bb = (b.origin_x, b.origin_y, b.width, b.height);
                assert!(!overlaps(ab, bb), "{ab:?} and {bb:?} overlap");
            }
        }
    }

    #[test]
    fn issue_9_secondary_150_below_primary_100_has_zero_drift() {
        let mut secondary = mon(rect(0, 1440, 2560, 3040), 1.5, false);
        secondary.work.bottom -= 72;
        let layout =
            ScreenLayout::from_monitors(vec![secondary, mon(rect(0, 0, 2560, 1440), 1.0, true)]);

        let sec = layout.screen_for_point((500, 2000)).unwrap();
        assert!(!sec.primary);
        assert_eq!((sec.origin_x, sec.origin_y), (0.0, 1440.0));
        assert_eq!(sec.work_logical[0], 0.0);
        assert_eq!(sec.work_logical[1], 1440.0);
        assert!((sec.work_logical[2] - 2560.0 / 1.5).abs() < 1e-3);
        assert!((sec.work_logical[3] - (1440.0 + (1600.0 - 72.0) / 1.5)).abs() < 1e-3);

        for pt in [(100, 1440), (800, 1800), (1280, 2160), (2400, 2900)] {
            let (lx, ly) = layout.phys_point_to_logical(pt).unwrap();
            assert_eq!(nsh_to_phys(sec, lx, ly), pt);
        }
    }

    #[test]
    fn round_trips_mixed_scales_and_negative_positions() {
        for primary_scale in [1.0, 1.25, 1.5, 2.0] {
            for other_scale in [1.0, 1.25, 1.5, 2.0] {
                for other_rect in [
                    rect(1920, 0, 4480, 1440),
                    rect(-2560, 0, 0, 1440),
                    rect(0, -1440, 2560, 0),
                    rect(0, 1080, 2560, 2520),
                ] {
                    let layout = ScreenLayout::from_monitors(vec![
                        mon(other_rect, other_scale, false),
                        mon(rect(0, 0, 1920, 1080), primary_scale, true),
                    ]);
                    assert_disjoint(&layout);
                    for s in &layout.0 {
                        let pt = (s.native.left + 123, s.native.top + 456);
                        let (lx, ly) = layout.phys_point_to_logical(pt).unwrap();
                        let picked = layout.screen_for_point(pt).unwrap();
                        assert_eq!(picked.native, s.native);
                        assert_eq!(nsh_to_phys(picked, lx, ly), pt);
                    }
                }
            }
        }
    }

    #[test]
    fn three_monitor_mixed_dpi_stacked_layout_stays_disjoint() {
        for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
            let all = [
                mon(rect(0, 0, 3840, 2160), 2.0, true),
                mon(rect(3840, 0, 5760, 1080), 1.0, false),
                mon(rect(3840, 1080, 5760, 2160), 1.0, false),
            ];
            let layout = ScreenLayout::from_monitors(order.into_iter().map(|i| all[i]).collect());
            assert_disjoint(&layout);

            let upper = layout.screen_for_point((4200, 300)).unwrap();
            let lower = layout.screen_for_point((4200, 1400)).unwrap();
            assert_eq!((upper.origin_x, upper.origin_y), (1920.0, 0.0));
            assert_eq!((lower.origin_x, lower.origin_y), (1920.0, 1080.0));

            let pt = (4500, 1750);
            let (lx, ly) = layout.phys_point_to_logical(pt).unwrap();
            assert_eq!(nsh_to_phys(lower, lx, ly), pt);
        }
    }

    #[test]
    fn top_edge_avoid_top_converted_on_anchor_screen_stays_below_work_top() {
        let layout = ScreenLayout::from_monitors(vec![
            mon(rect(0, 0, 2560, 1440), 1.0, true),
            mon(rect(0, 1440, 2560, 3040), 1.5, false),
        ]);
        let anchor_screen = layout.screen_for_point((500, 1460)).unwrap();
        assert_eq!(anchor_screen.origin_y, 1440.0);

        let avoid_top = 1430;
        let bar_h = 34.0;
        let above_y = anchor_screen.phys_y_to_logical(avoid_top) - bar_h;
        assert!(above_y < f64::from(anchor_screen.work_logical[1]));
        assert!((above_y - (1440.0 - 10.0 / 1.5 - bar_h)).abs() < 1e-6);
    }
}
