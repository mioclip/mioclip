//! Floating startup HUD toast.

use std::time::Duration;

use nsh_core::{
    desktop::{
        Backdrop, WindowAttributes, WindowFrameStyle, WindowKind, WindowLevel, WindowPointerEvents,
        WindowPosition,
    },
    element::desktop::window as app_window,
    prelude::*,
};

use crate::i18n::t_owned;
use crate::ui::sidebar::app_icon;

pub const HUD_CARD_WIDTH: f32 = 352.0;
pub const HUD_CARD_HEIGHT: f32 = 78.0;
pub const HUD_PAD: f32 = 28.0;
pub const HUD_WIDTH: f32 = HUD_CARD_WIDTH + HUD_PAD * 2.0;
pub const HUD_HEIGHT: f32 = HUD_CARD_HEIGHT + HUD_PAD * 2.0;
pub const HUD_TRACK_WIDTH: f32 = HUD_CARD_WIDTH - 32.0;

pub fn startup_hud_surface(
    subtitle: impl IntoReactive<SharedString>,
    bar_motion: Option<Motion>,
    on_press: impl Fn() + 'static,
) -> View {
    let mut progress_fill = view()
        .h_full()
        .w(px(HUD_TRACK_WIDTH))
        .rounded_full()
        .bg(AdaptiveColor::rgb(0x007AFF, 0x0A84FF));
    if let Some(m) = bar_motion {
        progress_fill = progress_fill.bind_motion(&m);
    }

    view()
        .role(AccessibilityRole::Button)
        .accessible(true)
        .label(|| format!("MioClip — {}", t_owned("已在后台就绪")))
        .on_press(on_press)
        .w(px(HUD_CARD_WIDTH))
        .rounded(px(20.0))
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.97),
            rgb(0x242426).opacity(0.97),
        ))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.08),
            rgb(0xFFFFFF).opacity(0.13),
        ))
        .shadow_xl()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(14.0))
                .px_4()
                .pt(px(14.0))
                .pb(px(10.0))
                .child(image(app_icon()).size(px(42.0)).flex_shrink_0())
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap_1()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    text("MioClip")
                                        .text_size(px(14.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .letter_spacing(px(-0.22))
                                        .text_color(AdaptiveColor::rgb(0x1D1D1F, 0xF5F5F7)),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(AdaptiveColor::new(
                                            rgb(0x34C759).opacity(0.14),
                                            rgb(0x30D158).opacity(0.18),
                                        ))
                                        .child(
                                            view()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .bg(AdaptiveColor::rgb(0x248A3D, 0x30D158)),
                                        )
                                        .child(
                                            text(|| t_owned("已在后台就绪"))
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(AdaptiveColor::rgb(0x248A3D, 0x30D158)),
                                        ),
                                ),
                        )
                        .child(
                            text(subtitle)
                                .text_size(px(12.0))
                                .text_color(AdaptiveColor::rgb(0x6E6E73, 0x98989D))
                                .number_of_lines(1),
                        ),
                ),
        )
        .child(
            view()
                .mx_4()
                .mb(px(10.0))
                .h(px(3.0))
                .rounded_full()
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.055),
                    rgb(0xFFFFFF).opacity(0.09),
                ))
                .overflow_hidden()
                .child(progress_fill),
        )
}

#[derive(Clone, Copy)]
pub struct StartupHudState {
    pub open: Signal<bool>,
    pub subtitle: Signal<SharedString>,
}

impl Default for StartupHudState {
    fn default() -> Self {
        Self::new()
    }
}

impl StartupHudState {
    pub fn new() -> Self {
        Self {
            open: signal(false),
            subtitle: signal(SharedString::default()),
        }
    }

    pub fn show(&self, subtitle: impl Into<SharedString>) {
        self.subtitle.set(subtitle.into());
        self.open.set(true);
    }

    pub fn dismiss(&self) {
        let _ = self.open.try_set(false);
    }
}

pub fn startup_hud_window(
    hud: StartupHudState,
    on_open_main: impl Fn() + 'static,
) -> impl IntoElement {
    let on_open_main = std::rc::Rc::new(on_open_main);
    let mut attrs = WindowAttributes::for_kind(WindowKind::Overlay);
    attrs.transparent = Some(true);
    attrs.shadow = Some(false);
    attrs.focusable = Some(false);
    attrs.activate = Some(false);
    attrs.taskbar = Some(false);
    attrs.resizable = Some(false);
    attrs.frame = Some(WindowFrameStyle::None);
    attrs.backdrop = Some(Backdrop::None);
    attrs.level = Some(WindowLevel::Floating);
    // Avoid `BoxNone` on macOS transparent `WindowKind::Overlay` (`NshPanel`) to
    // bypass `nsh-platform-macos`'s `box_none.rs` global `MouseMoved` monitor /
    // `ignoresMouseEvents` toggling (see `ui::shell` selection overlay note);
    // macOS WindowServer natively passes through fully transparent pixels, while
    // omitting `pointer_events` would fall back to `Overlay`'s `None` default.
    #[cfg(target_os = "macos")]
    {
        attrs.pointer_events = Some(WindowPointerEvents::Auto);
    }
    #[cfg(not(target_os = "macos"))]
    {
        attrs.pointer_events = Some(WindowPointerEvents::BoxNone);
    }

    app_window()
        .id("startup-hud")
        .title("MioClip")
        .kind(WindowKind::Overlay)
        .open(move || hud.open.get())
        .default_position(WindowPosition::Center)
        .default_size(size(px(HUD_WIDTH), px(HUD_HEIGHT)))
        .attributes(attrs)
        .content(move || {
            let on_open = on_open_main.clone();
            let card_motion = motion();
            let bar_motion = motion();
            card_motion.value(MotionChannel::Opacity).set(0.0);
            card_motion.value(MotionChannel::TranslateY).set(14.0);
            card_motion.value(MotionChannel::ScaleX).set(0.94);
            card_motion.value(MotionChannel::ScaleY).set(0.94);
            bar_motion.value(MotionChannel::TranslateX).set(0.0);

            spawn(async move {
                timer(Duration::from_millis(60)).await;
                if !untracked(|| hud.open.try_get()).unwrap_or(false) {
                    return;
                }
                let enter_spec =
                    MotionSpec::new(KeyframeTiming::new(280.0).easing(Easing::EaseOut))
                        .values(MotionChannel::Opacity, [0.0, 1.0])
                        .values(MotionChannel::TranslateY, [14.0, 0.0])
                        .values(MotionChannel::ScaleX, [0.94, 1.0])
                        .values(MotionChannel::ScaleY, [0.94, 1.0]);
                let _ = card_motion.play_ignoring_reduce_motion(enter_spec);

                let bar_spec = MotionSpec::new(KeyframeTiming::new(2400.0).easing(Easing::Linear))
                    .values(MotionChannel::TranslateX, [0.0, -HUD_TRACK_WIDTH]);
                let _ = bar_motion.play_ignoring_reduce_motion(bar_spec);

                timer(Duration::from_millis(2180)).await;
                if !untracked(|| hud.open.try_get()).unwrap_or(false) {
                    return;
                }
                let exit_spec = MotionSpec::new(KeyframeTiming::new(240.0).easing(Easing::EaseIn))
                    .values(MotionChannel::Opacity, [1.0, 0.0])
                    .values(MotionChannel::TranslateY, [0.0, -10.0])
                    .values(MotionChannel::ScaleX, [1.0, 0.96])
                    .values(MotionChannel::ScaleY, [1.0, 0.96]);
                let _ = card_motion.play_ignoring_reduce_motion(exit_spec);

                timer(Duration::from_millis(270)).await;
                hud.dismiss();
            });

            view()
                .flex_1()
                .pointer_events(PointerEvents::BoxNone)
                .items_center()
                .justify_center()
                .p(px(HUD_PAD))
                .child(view().bind_motion(&card_motion).child(startup_hud_surface(
                    move || hud.subtitle.get(),
                    Some(bar_motion),
                    move || {
                        hud.dismiss();
                        on_open();
                    },
                )))
        })
}
