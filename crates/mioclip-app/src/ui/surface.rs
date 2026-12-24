//! Card surfaces and page transition motion.

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::ui::icons::{IconName, icon};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowMaterial {
    #[default]
    Window,
    Hud,
    None,
}

impl WindowMaterial {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "hud" => Self::Hud,
            "none" => Self::None,
            _ => Self::Window,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Hud => "hud",
            Self::None => "none",
        }
    }

    pub fn to_backdrop(self) -> nsh_core::desktop::Backdrop {
        match self {
            Self::Window => nsh_core::desktop::Backdrop::Window,
            Self::Hud => nsh_core::desktop::Backdrop::Hud,
            Self::None => nsh_core::desktop::Backdrop::None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct AppMaterial(WindowMaterial);

pub fn material() -> WindowMaterial {
    global::<AppMaterial>().get().0
}

pub fn set_material(m: WindowMaterial) {
    global::<AppMaterial>().set(AppMaterial(m));
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct AppUiScale(u8);

pub fn ui_scale_raw() -> u8 {
    global::<AppUiScale>().get().0
}

pub fn ui_scale() -> f32 {
    mioclip_runtime::settings::UiScale::factor_for_u8(ui_scale_raw())
}

pub fn set_ui_scale(raw: u8) {
    global::<AppUiScale>().set(AppUiScale(raw));
}

pub fn supports_native_backdrop() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

pub fn effective_material(m: WindowMaterial) -> WindowMaterial {
    if supports_native_backdrop() {
        m
    } else {
        WindowMaterial::None
    }
}

pub fn is_windows_acrylic(m: WindowMaterial) -> bool {
    cfg!(target_os = "windows") && effective_material(m) == WindowMaterial::Hud
}

pub fn is_frosted_glass() -> bool {
    effective_material(material()) == WindowMaterial::Hud
}

pub fn text_primary() -> AdaptiveColor {
    AdaptiveColor::rgb(0x1D1D1F, 0xF5F5F7)
}

pub fn text_muted() -> AdaptiveColor {
    AdaptiveColor::rgb(0x5C5C62, 0x98989D)
}

pub fn card_bg_color(acrylic: bool) -> AdaptiveColor {
    if acrylic {
        AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.46), rgb(0xFFFFFF).opacity(0.08))
    } else {
        AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.84), rgb(0x2B2B2E).opacity(0.78))
    }
}

pub fn card_border_color(acrylic: bool) -> AdaptiveColor {
    if acrylic {
        AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.45), rgb(0xFFFFFF).opacity(0.12))
    } else {
        AdaptiveColor::new(rgb(0x000000).opacity(0.06), rgb(0xFFFFFF).opacity(0.09))
    }
}

pub fn input_bg_color(acrylic: bool) -> AdaptiveColor {
    if acrylic {
        AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.46), rgb(0xFFFFFF).opacity(0.08))
    } else {
        AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.84), rgb(0x2B2B2E).opacity(0.78))
    }
}

pub fn input_border_color(acrylic: bool) -> AdaptiveColor {
    if acrylic {
        AdaptiveColor::new(rgb(0xFFFFFF).opacity(0.40), rgb(0xFFFFFF).opacity(0.12))
    } else {
        AdaptiveColor::new(rgb(0x000000).opacity(0.07), rgb(0xFFFFFF).opacity(0.09))
    }
}

pub fn style_card_surface(v: View) -> View {
    v.rounded(px(14.0))
        .border_1()
        .bg(move || card_bg_color(is_frosted_glass()))
        .border_color(move || card_border_color(is_frosted_glass()))
        .shadow_xs()
        .min_w(px(0.0))
        .flex_shrink_0()
}

pub fn style_input_surface(v: Input) -> Input {
    v.rounded(px(8.0))
        .border_1()
        .bg(move || input_bg_color(is_frosted_glass()))
        .border_color(move || input_border_color(is_frosted_glass()))
}

pub fn style_input_box(v: View) -> View {
    v.rounded(px(8.0))
        .border_1()
        .bg(move || input_bg_color(is_frosted_glass()))
        .border_color(move || input_border_color(is_frosted_glass()))
}

pub fn apple_card(
    title: impl IntoReactive<SharedString>,
    subtitle: Option<impl IntoReactive<SharedString>>,
    icon_name: Option<IconName>,
    icon_color: Option<AdaptiveColor>,
    right: Option<AnyElement>,
    body: impl IntoElement,
) -> View {
    apple_card_spaced(title, subtitle, icon_name, icon_color, right, None, body)
}

pub fn apple_card_spaced(
    title: impl IntoReactive<SharedString>,
    subtitle: Option<impl IntoReactive<SharedString>>,
    icon_name: Option<IconName>,
    icon_color: Option<AdaptiveColor>,
    right: Option<AnyElement>,
    body_gap: Option<f32>,
    body: impl IntoElement,
) -> View {
    let title_rx = title.into_reactive();
    let has_title = untracked(|| !title_rx.get().is_empty());
    let has_header = has_title || right.is_some();
    let pad_top = if has_header { px(4.0) } else { px(16.0) };

    let header = if has_header {
        let icon_col = icon_color;
        Some(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .pt(px(14.0))
                .pb_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .min_w(px(0.0))
                        .flex_1()
                        .child(icon_name.map(|name| match icon_col {
                            Some(col) => icon(name, 15.0, 1.8, col).into_element(),
                            None => {
                                icon(name, 15.0, 1.8, move || theme().foreground).into_element()
                            }
                        }))
                        .child(
                            view()
                                .min_w(px(0.0))
                                .flex_1()
                                .child(has_title.then(|| {
                                    text(title_rx)
                                        .role(AccessibilityRole::Header)
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .letter_spacing(px(-0.14))
                                        .text_color(text_primary)
                                        .number_of_lines(1)
                                }))
                                .child(subtitle.map(|sub| {
                                    let sub_rx = sub.into_reactive();
                                    let sub_vis = sub_rx.clone();
                                    when(
                                        move || !sub_vis.get().is_empty(),
                                        move || {
                                            let sub_txt = sub_rx.clone();
                                            text(move || sub_txt.get())
                                                .text_size(px(11.0))
                                                .text_color(text_muted)
                                                .number_of_lines(1)
                                        },
                                    )
                                })),
                        ),
                )
                .child(right.map(|r| {
                    view()
                        .flex_shrink_0()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(r)
                })),
        )
    } else {
        None
    };

    let mut body_wrap = view().px_4().pb_4().pt(pad_top);
    if let Some(g) = body_gap {
        body_wrap = body_wrap.gap(px(g));
    }

    style_card_surface(view())
        .child(header)
        .child(body_wrap.child(body))
}

pub fn apple_card_plain(body: impl IntoElement) -> View {
    apple_card("", None::<SharedString>, None, None, None, body)
}

pub fn apple_card_plain_spaced(gap: f32, body: impl IntoElement) -> View {
    apple_card_spaced("", None::<SharedString>, None, None, None, Some(gap), body)
}

pub fn ui_page_transition(key_id: impl Fn() -> usize + 'static, child: impl IntoElement) -> View {
    let page_motion = motion();
    let last_key = stored(None::<usize>);

    effect(move || {
        let next = key_id();
        let prev = last_key.with(|v| *v);
        if prev.is_none() {
            last_key.with(|v| *v = Some(next));
            return;
        }
        if prev == Some(next) {
            return;
        }
        last_key.with(|v| *v = Some(next));
        if reduce_motion() {
            page_motion.reset();
            return;
        }
        let spec = MotionSpec::new(KeyframeTiming::new(180.0))
            .values(MotionChannel::Opacity, [0.15, 1.0])
            .values(MotionChannel::TranslateY, [7.0, 0.0]);
        let _ = page_motion.play(spec);
    });

    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .bind_motion(&page_motion)
        .child(child)
}

/// Format a Unix epoch millisecond timestamp as local `YYYY-MM-DD HH:MM:SS`.
pub fn format_local_timestamp(epoch_ms: u64) -> String {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

        let intervals = epoch_ms
            .saturating_mul(10_000)
            .saturating_add(116_444_736_000_000_000);
        let ft = FILETIME {
            dwLowDateTime: intervals as u32,
            dwHighDateTime: (intervals >> 32) as u32,
        };
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        unsafe {
            if FileTimeToSystemTime(&ft, &mut utc).is_ok()
                && SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_ok()
            {
                return format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                    local.wYear,
                    local.wMonth,
                    local.wDay,
                    local.wHour,
                    local.wMinute,
                    local.wSecond
                );
            }
        }
    }

    #[cfg(unix)]
    {
        let secs = (epoch_ms / 1000) as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let ptr = unsafe { libc::localtime_r(&secs, &mut tm) };
        if !ptr.is_null() {
            return format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec
            );
        }
    }

    let total_secs = (epoch_ms / 1000) as i64;
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);

    format!("{y:04}-{m:02}-{d:02} {hour:02}:{minute:02}:{second:02}")
}
