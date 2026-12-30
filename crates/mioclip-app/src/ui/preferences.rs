//! Preferences page.

use std::rc::Rc;

use nsh_base::{SelectItem, button, theme};
use nsh_core::{
    element::desktop::{launch_at_login, set_launch_at_login},
    prelude::*,
};

use crate::{
    backend::{AppBackend, AppSnapshot},
    i18n::{t, t_owned},
    ui::{
        about::about_page,
        backup::backup_sync_section,
        controls::{
            SegmentedOption, apple_number_input, apple_segmented_auto, apple_select, choice,
            icon_button, setting_row,
        },
        diagnostic_log_modal::DiagnosticLogController,
        icons::IconName,
        shortcut_dialog::{keycap_badges, shortcut_recorder_dialog},
        surface::{apple_card_spaced, style_card_surface, text_muted, text_primary},
        theme::ACCENT_PRESETS,
    },
    updater::UpdaterController,
};

pub type ShortcutDoneCb = Box<dyn FnOnce(bool)>;
pub type ShortcutBindFn = Rc<dyn Fn(String, bool, bool, Option<ShortcutDoneCb>)>;

#[derive(Clone)]
pub struct ShortcutController {
    pub registered: Signal<Option<String>>,
    pub pending: Signal<bool>,
    pub error: Signal<Option<String>>,
    pub bind_fn: ShortcutBindFn,
    pub pause_fn: Rc<dyn Fn()>,
    pub resume_fn: Rc<dyn Fn()>,
}

impl ShortcutController {
    pub fn bind(&self, spec: impl Into<String>, enable: bool, save: bool) {
        (self.bind_fn)(spec.into(), enable, save, None);
    }

    pub fn bind_with_cb(
        &self,
        spec: impl Into<String>,
        enable: bool,
        save: bool,
        on_done: Option<ShortcutDoneCb>,
    ) {
        (self.bind_fn)(spec.into(), enable, save, on_done);
    }

    pub fn pause_for_recording(&self) {
        (self.pause_fn)();
    }

    pub fn resume_after_cancel(&self) {
        (self.resume_fn)();
    }

    pub fn is_registered(&self) -> bool {
        self.registered.get().is_some()
    }
}

pub struct PreferencesParams<F> {
    pub backend: Rc<dyn AppBackend>,
    pub on_refresh_snapshot: Rc<dyn Fn()>,
    pub get_snapshot: F,
    pub on_change: crate::ui::ChangeCallback,
    pub shortcut: ShortcutController,
    pub tools_shortcut: ShortcutController,
    pub clipboard_shortcut: ShortcutController,
    pub allow_login_item: bool,
    pub active_tab: Signal<SharedString>,
    pub updater: UpdaterController,
    pub has_update: Rc<dyn Fn() -> bool>,
    pub diag_log: DiagnosticLogController,
    pub on_replay_onboarding: Rc<dyn Fn()>,
}

pub fn preferences_page<F>(params: PreferencesParams<F>) -> impl IntoElement
where
    F: Fn() -> AppSnapshot + Clone + 'static,
{
    let active_tab = params.active_tab;
    let updater = params.updater;
    let has_update_tab = params.has_update;
    let on_replay_onboarding = params.on_replay_onboarding;
    let owner = Owner::current();
    let recorder_open = signal(false);
    let recorder_draft = signal(String::new());
    let recorder_hint = signal(None::<String>);
    let tools_recorder_open = signal(false);
    let tools_recorder_draft = signal(String::new());
    let tools_recorder_hint = signal(None::<String>);
    let cb_recorder_open = signal(false);
    let cb_recorder_draft = signal(String::new());
    let cb_recorder_hint = signal(None::<String>);
    let login_enabled = signal(false);
    let login_available = signal(false);
    let login_loaded = stored(false);
    let login_busy = signal(false);
    let login_err = signal(None::<String>);

    let already_loaded = login_loaded.with(|loaded| {
        let cur = *loaded;
        *loaded = true;
        cur
    });
    if !already_loaded && params.allow_login_item {
        owner.run(|| {
            spawn(async move {
                let cur = launch_at_login().await;
                let _ = login_enabled.try_set(cur);
                let _ = login_available.try_set(true);
            });
        });
    }

    let gs_lang = params.get_snapshot.clone();
    let gs_app = params.get_snapshot.clone();
    let gs_mat = params.get_snapshot.clone();
    let gs_scale = params.get_snapshot.clone();
    let gs_acc = params.get_snapshot.clone();
    let gs_auto = params.get_snapshot.clone();
    let gs_hold = params.get_snapshot.clone();
    let gs_fb = params.get_snapshot.clone();
    let gs_delay = params.get_snapshot.clone();
    let gs_off = params.get_snapshot.clone();
    let gs_cfb = params.get_snapshot.clone();
    let gs_hk = params.get_snapshot.clone();
    let gs_tools_hk = params.get_snapshot.clone();
    let gs_tools_extra = params.get_snapshot.clone();
    let gs_cb_hk = params.get_snapshot.clone();
    let gs_prio = params.get_snapshot.clone();
    let gs_backup = params.get_snapshot.clone();
    let gs_ext_upd = params.get_snapshot.clone();
    let gs_hide_tray = params.get_snapshot.clone();
    let gs_sil = params.get_snapshot;

    let ch_lang = params.on_change.clone();
    let ch_app = params.on_change.clone();
    let ch_mat = params.on_change.clone();
    let ch_scale = params.on_change.clone();
    let ch_acc = params.on_change.clone();
    let ch_auto = params.on_change.clone();
    let ch_hold = params.on_change.clone();
    let ch_fb = params.on_change.clone();
    let ch_delay = params.on_change.clone();
    let ch_off_y_val = params.on_change.clone();
    let ch_off_y_rst = params.on_change.clone();
    let ch_off_x_val = params.on_change.clone();
    let ch_off_x_rst = params.on_change.clone();
    let ch_cfb = params.on_change.clone();
    let ch_prio = params.on_change.clone();
    let ch_backup = params.on_change.clone();
    let ch_ext_upd = params.on_change.clone();
    let ch_tools_extra = params.on_change.clone();
    let ch_hide_tray = params.on_change.clone();
    let ch_sil = params.on_change;
    let shortcut = params.shortcut;
    let tools_shortcut = params.tools_shortcut;
    let clipboard_shortcut = params.clipboard_shortcut;

    let gs_off_y = gs_off.clone();
    let gs_off_x = gs_off;
    let gs_delay_items = gs_delay.clone();
    let backend_backup = params.backend.clone();
    let backend_diag_open = params.backend;
    let refresh_backup = params.on_refresh_snapshot;
    let diag_log = params.diag_log;

    let general_section = view()
        .gap(px(12.0))
        // 1. Appearance & Language card
        .child(apple_card_spaced(
            move || t_owned("Appearance and language"),
            None::<SharedString>,
            Some(IconName::Sliders),
            None,
            None,
            Some(4.0),
            view()
                .gap_1()
                .child(dynamic(move || {
                    let _ = crate::i18n::language();
                    let gs_l = gs_lang.clone();
                    let ch_l = ch_lang.clone();
                    untracked(move || {
                        let items: Vec<SelectItem> = crate::i18n::available_languages()
                            .into_iter()
                            .map(|opt| SelectItem::new(opt.code, opt.name))
                            .collect();
                        let gs_s = gs_l.clone();
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .py_2()
                            .child(
                                text(|| t_owned("Language"))
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        icon_button(
                                            IconName::Download,
                                            move || {
                                                SharedString::from(t("Export language template"))
                                            },
                                            false,
                                            false,
                                            false,
                                            move || {
                                                let _ = crate::i18n::export_language_template();
                                            },
                                        )
                                        .test_id("prefs-export-language-template"),
                                    )
                                    .child(
                                        icon_button(
                                            IconName::Folder,
                                            move || {
                                                SharedString::from(t("Open languages folder"))
                                            },
                                            false,
                                            false,
                                            false,
                                            move || {
                                                let _ = crate::i18n::open_languages_dir();
                                                crate::i18n::reload_external_languages();
                                            },
                                        )
                                        .test_id("prefs-open-languages-dir"),
                                    )
                                    .child(
                                        view().test_id("prefs-language-select").child(apple_select(
                                            items,
                                            move || {
                                                let s = gs_s();
                                                let code =
                                                    s.language_code.as_deref().unwrap_or(
                                                        match s.language {
                                                            1 => "zh-CN",
                                                            2 => "en",
                                                            _ => "auto",
                                                        },
                                                    );
                                                SharedString::from(code.to_owned())
                                            },
                                            move || t_owned("Language"),
                                            false,
                                            Some(168.0),
                                            move |next| ch_l("language", next, true),
                                        )),
                                    ),
                            )
                    })
                }))
                .child(pref_divider())
                .child(dynamic(move || {
                    let _ = crate::i18n::language();
                    let gs_a = gs_app.clone();
                    let ch_a = ch_app.clone();
                    untracked(move || {
                        segmented_pref_row(
                            t_owned("Appearance"),
                            vec![
                                SegmentedOption::new("0", t_owned("Follow System")),
                                SegmentedOption::new("1", t_owned("Dark")),
                                SegmentedOption::new("2", t_owned("Light")),
                            ],
                            move || SharedString::from(gs_a().appearance.to_string()),
                            move |next| ch_a("appearance", next, true),
                        )
                    })
                }))
                .child(crate::ui::surface::supports_native_backdrop().then(|| {
                    view()
                        .child(pref_divider())
                        .child(dynamic(move || {
                            let _ = crate::i18n::language();
                            let gs_m = gs_mat.clone();
                            let ch_m = ch_mat.clone();
                            untracked(move || {
                                #[cfg(target_os = "macos")]
                                let options = vec![
                                    SegmentedOption::new(
                                        "window",
                                        SharedString::from(t("Glass")),
                                    ),
                                    SegmentedOption::new(
                                        "hud",
                                        SharedString::from(t("HUD Glass")),
                                    ),
                                    SegmentedOption::new(
                                        "none",
                                        SharedString::from(t("Solid")),
                                    ),
                                ];
                                #[cfg(not(target_os = "macos"))]
                                let options = vec![
                                    SegmentedOption::new("window", t_owned("Mica")),
                                    SegmentedOption::new("hud", t_owned("Acrylic")),
                                    SegmentedOption::new("none", t_owned("Solid")),
                                ];
                                segmented_pref_row(
                                    t_owned("Window material"),
                                    options,
                                    move || SharedString::from(gs_m().material.clone()),
                                    move |next| ch_m("material", next, true),
                                )
                            })
                        }))
                }))
                .child(pref_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py_3()
                        .child(
                            text(|| t_owned("Interface scale"))
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(dynamic(move || {
                            let _ = crate::i18n::language();
                            let gs_sc = gs_scale.clone();
                            let ch_sc = ch_scale.clone();
                            untracked(move || {
                                apple_select(
                                    vec![
                                        SelectItem::new("0", "100%"),
                                        SelectItem::new("1", "110%"),
                                        SelectItem::new("2", "120%"),
                                        SelectItem::new("3", "130%"),
                                        SelectItem::new("4", "140%"),
                                        SelectItem::new("5", "150%"),
                                    ],
                                    move || SharedString::from(gs_sc().ui_scale.to_string()),
                                    move || t_owned("Interface scale"),
                                    false,
                                    Some(140.0),
                                    move |next| ch_sc("uiScale", next, true),
                                )
                            })
                        })),
                )
                .child({
                    let mut swatches = view().flex_row().items_center().gap(px(10.0));
                    for preset in ACCENT_PRESETS {
                        let g = gs_acc.clone();
                        let g_prop = g.clone();
                        let g_style = g.clone();
                        let g_when = g;
                        let ch = ch_acc.clone();
                        let pid = preset.id.as_str();
                        swatches = swatches.child(
                            button()
                                .test_id(&format!("accent-{pid}"))
                                .accessibility_label(move || Some(t_owned(preset.label)))
                                .selected(move || g_prop().accent == pid)
                                .w(px(24.0))
                                .h(px(24.0))
                                .rounded_full()
                                .items_center()
                                .justify_center()
                                .active(|s| if reduce_motion() { s } else { s.scale(0.9) })
                                .transition_transform()
                                .duration(150.0)
                                .style_with(move |s| {
                                    if g_style().accent == pid {
                                        s.border(px(1.5)).p(px(2.0)).border_color(
                                            AdaptiveColor::new(
                                                rgb(0x000000).opacity(0.28),
                                                rgb(0xFFFFFF).opacity(0.55),
                                            ),
                                        )
                                    } else {
                                        s
                                    }
                                })
                                .on_press(move || ch("accent", pid, true))
                                .child(
                                    view()
                                        .w(px(18.0))
                                        .h(px(18.0))
                                        .rounded_full()
                                        .items_center()
                                        .justify_center()
                                        .shadow_2xs()
                                        .bg(AdaptiveColor::new(
                                            rgb(preset.swatch_light),
                                            rgb(preset.swatch_dark),
                                        ))
                                        .child(when(
                                            move || g_when().accent == pid,
                                            || {
                                                view()
                                                    .w(px(6.0))
                                                    .h(px(6.0))
                                                    .rounded_full()
                                                    .bg(rgb(0xFFFFFF))
                                            },
                                        )),
                                ),
                        );
                    }
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .pt(px(10.0))
                        .border_t_1()
                        .border_color(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.05),
                            rgb(0xFFFFFF).opacity(0.06),
                        ))
                        .child(
                            text(|| t_owned("Accent color"))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(text_primary),
                        )
                        .child(swatches)
                }),
        ))
        // 6. System & Shortcuts card
        .child({
            let gs_hk_sw = gs_hk.clone();
            let gs_hk_btn = gs_hk.clone();
            let gs_hk_open = gs_hk;
            let hk_sw_chk = shortcut.clone();
            let hk_sw_act = shortcut.clone();
            let hk_open = shortcut.clone();
            let hk_open_sw = shortcut.clone();
            let hk_dlg = shortcut.clone();
            let hk_err_vis = shortcut.clone();
            let hk_err_txt = shortcut;
            let t_gs_sw = gs_tools_hk.clone();
            let t_gs_btn = gs_tools_hk.clone();
            let t_gs_open = gs_tools_hk;
            let t_extra_gs = gs_tools_extra.clone();
            let t_extra_ch = ch_tools_extra.clone();
            let t_sens_vis = gs_tools_extra.clone();
            let t_sens_gs = gs_tools_extra;
            let t_sens_ch = ch_tools_extra;
            let t_sw_chk = tools_shortcut.clone();
            let t_sw_act = tools_shortcut.clone();
            let t_open_sw = tools_shortcut.clone();
            let t_open = tools_shortcut.clone();
            let t_dlg = tools_shortcut.clone();
            let t_err_vis = tools_shortcut.clone();
            let t_err_txt = tools_shortcut;
            let cb_gs_sw = gs_cb_hk.clone();
            let cb_gs_btn = gs_cb_hk.clone();
            let cb_gs_open = gs_cb_hk;
            let cb_sw_chk = clipboard_shortcut.clone();
            let cb_sw_act = clipboard_shortcut.clone();
            let cb_open_sw = clipboard_shortcut.clone();
            let cb_open = clipboard_shortcut.clone();
            let cb_dlg = clipboard_shortcut.clone();
            let cb_err_vis = clipboard_shortcut.clone();
            let cb_err_txt = clipboard_shortcut;

            let open_cb_recorder = {
                let gs_open = cb_gs_open;
                let hk_p = cb_open;
                move || {
                    hk_p.pause_for_recording();
                    hk_p.error.set(None);
                    cb_recorder_hint.set(None);
                    cb_recorder_draft.set(gs_open().clipboard_hotkey);
                    cb_recorder_open.set(true);
                }
            };
            let open_cb_recorder_sw = open_cb_recorder.clone();

            let open_tools_recorder = {
                let gs_open = t_gs_open;
                let hk_p = t_open;
                move || {
                    hk_p.pause_for_recording();
                    hk_p.error.set(None);
                    tools_recorder_hint.set(None);
                    tools_recorder_draft.set(gs_open().tools_hotkey);
                    tools_recorder_open.set(true);
                }
            };
            let open_tools_recorder_sw = open_tools_recorder.clone();

            let open_recorder = {
                let gs_open = gs_hk_open;
                let hk_p = hk_open;
                move || {
                    hk_p.pause_for_recording();
                    hk_p.error.set(None);
                    recorder_hint.set(None);
                    recorder_draft.set(gs_open().hotkey);
                    recorder_open.set(true);
                }
            };
            let open_recorder_sw = open_recorder.clone();

            apple_card_spaced(
                move || t_owned("Shortcuts & triggers"),
                None::<SharedString>,
                Some(IconName::Zap),
                None,
                None,
                Some(4.0),
                view()
                    .gap(px(2.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .px(px(14.0))
                            .py(px(8.0))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        text(|| t_owned("Global shortcut"))
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(|| t_owned("Trigger action bar on selected text"))
                                            .text_size(px(11.5))
                                            .text_color(text_muted),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        button()
                                            .test_id("hotkey-recorder-trigger")
                                            .h(px(30.0))
                                            .px(px(10.0))
                                            .rounded(px(8.0))
                                            .border_1()
                                            .border_color(AdaptiveColor::new(
                                                rgb(0x000000).opacity(0.10),
                                                rgb(0xFFFFFF).opacity(0.12),
                                            ))
                                            .bg(AdaptiveColor::new(
                                                rgb(0xFFFFFF).opacity(0.80),
                                                rgb(0xFFFFFF).opacity(0.08),
                                            ))
                                            .hover(|s| {
                                                s.border_color(move || theme().primary.opacity(0.45))
                                                    .bg(move || theme().primary.opacity(0.06))
                                            })
                                            .active(|s| s.opacity(0.75))
                                            .items_center()
                                            .justify_center()
                                            .accessibility_label(move || {
                                                Some(SharedString::from(t("Set Global Shortcut")))
                                            })
                                            .on_press(open_recorder)
                                            .child(dynamic(move || {
                                                let hk = gs_hk_btn().hotkey;
                                                let _ = crate::i18n::language();
                                                untracked(|| {
                                                    if hk.trim().is_empty() {
                                                        text(|| {
                                                            SharedString::from(t("Click to record"))
                                                        })
                                                        .text_size(px(12.0))
                                                        .text_color(text_muted)
                                                        .into_element()
                                                    } else {
                                                        keycap_badges(&hk, false).into_element()
                                                    }
                                                })
                                            })),
                                    )
                                    .child(setting_row_switch(
                                        move || t_owned("Global shortcut"),
                                        move || hk_sw_chk.is_registered(),
                                        move |next| {
                                            let cur = gs_hk_sw();
                                            if next {
                                                if cur.hotkey.trim().is_empty() {
                                                    open_recorder_sw();
                                                } else {
                                                    hk_open_sw.error.set(None);
                                                    hk_sw_act.bind(cur.hotkey, true, true);
                                                }
                                            } else {
                                                hk_sw_act.bind(cur.hotkey, false, true);
                                            }
                                        },
                                    )),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .px(px(14.0))
                            .py(px(8.0))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        text(|| t_owned("Process clipboard shortcut"))
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(|| t_owned("Show actions for current clipboard text"))
                                            .text_size(px(11.5))
                                            .text_color(text_muted),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        button()
                                            .test_id("clipboard-hotkey-recorder-trigger")
                                            .h(px(30.0))
                                            .px(px(10.0))
                                            .rounded(px(8.0))
                                            .border_1()
                                            .border_color(AdaptiveColor::new(
                                                rgb(0x000000).opacity(0.10),
                                                rgb(0xFFFFFF).opacity(0.12),
                                            ))
                                            .bg(AdaptiveColor::new(
                                                rgb(0xFFFFFF).opacity(0.80),
                                                rgb(0xFFFFFF).opacity(0.08),
                                            ))
                                            .hover(|s| {
                                                s.border_color(move || theme().primary.opacity(0.45))
                                                    .bg(move || theme().primary.opacity(0.06))
                                            })
                                            .active(|s| s.opacity(0.75))
                                            .items_center()
                                            .justify_center()
                                            .accessibility_label(move || {
                                                Some(SharedString::from(t("Set Process Clipboard Shortcut")))
                                            })
                                            .on_press(open_cb_recorder)
                                            .child(dynamic(move || {
                                                let hk = cb_gs_btn().clipboard_hotkey;
                                                let _ = crate::i18n::language();
                                                untracked(|| {
                                                    if hk.trim().is_empty() {
                                                        text(|| {
                                                            SharedString::from(t("Click to record"))
                                                        })
                                                        .text_size(px(12.0))
                                                        .text_color(text_muted)
                                                        .into_element()
                                                    } else {
                                                        keycap_badges(&hk, false).into_element()
                                                    }
                                                })
                                            })),
                                    )
                                    .child(
                                        view().test_id("clipboard-hotkey-switch").child(
                                            setting_row_switch(
                                                move || t_owned("Process clipboard shortcut"),
                                                move || cb_sw_chk.is_registered(),
                                                move |next| {
                                                    let cur = cb_gs_sw();
                                                    if next {
                                                        if cur.clipboard_hotkey.trim().is_empty() {
                                                            open_cb_recorder_sw();
                                                        } else {
                                                            cb_open_sw.error.set(None);
                                                            cb_sw_act.bind(
                                                                cur.clipboard_hotkey,
                                                                true,
                                                                true,
                                                            );
                                                        }
                                                    } else {
                                                        cb_sw_act.bind(
                                                            cur.clipboard_hotkey,
                                                            false,
                                                            true,
                                                        );
                                                    }
                                                },
                                            ),
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .px(px(14.0))
                            .py(px(8.0))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        text(|| t_owned("Tools Bar Shortcut"))
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(|| t_owned("Summon extension commands bar at cursor"))
                                            .text_size(px(11.5))
                                            .text_color(text_muted),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        button()
                                            .test_id("tools-hotkey-recorder-trigger")
                                            .h(px(30.0))
                                            .px(px(10.0))
                                            .rounded(px(8.0))
                                            .border_1()
                                            .border_color(AdaptiveColor::new(
                                                rgb(0x000000).opacity(0.10),
                                                rgb(0xFFFFFF).opacity(0.12),
                                            ))
                                            .bg(AdaptiveColor::new(
                                                rgb(0xFFFFFF).opacity(0.80),
                                                rgb(0xFFFFFF).opacity(0.08),
                                            ))
                                            .hover(|s| {
                                                s.border_color(move || theme().primary.opacity(0.45))
                                                    .bg(move || theme().primary.opacity(0.06))
                                            })
                                            .active(|s| s.opacity(0.75))
                                            .items_center()
                                            .justify_center()
                                            .accessibility_label(move || {
                                                Some(SharedString::from(t("Set Tools Bar Shortcut")))
                                            })
                                            .on_press(open_tools_recorder)
                                            .child(dynamic(move || {
                                                let hk = t_gs_btn().tools_hotkey;
                                                let _ = crate::i18n::language();
                                                untracked(|| {
                                                    if hk.trim().is_empty() {
                                                        text(|| {
                                                            SharedString::from(t("Click to record"))
                                                        })
                                                        .text_size(px(12.0))
                                                        .text_color(text_muted)
                                                        .into_element()
                                                    } else {
                                                        keycap_badges(&hk, false).into_element()
                                                    }
                                                })
                                            })),
                                    )
                                    .child(
                                        view().test_id("tools-hotkey-switch").child(
                                            setting_row_switch(
                                                move || t_owned("Tools Bar Shortcut"),
                                                move || t_sw_chk.is_registered(),
                                                move |next| {
                                                    let cur = t_gs_sw();
                                                    if next {
                                                        if cur.tools_hotkey.trim().is_empty() {
                                                            open_tools_recorder_sw();
                                                        } else {
                                                            t_open_sw.error.set(None);
                                                            t_sw_act.bind(
                                                                cur.tools_hotkey,
                                                                true,
                                                                true,
                                                            );
                                                        }
                                                    } else {
                                                        t_sw_act.bind(
                                                            cur.tools_hotkey,
                                                            false,
                                                            true,
                                                        );
                                                    }
                                                },
                                            ),
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .min_h(px(46.0))
                            .items_center()
                            .gap_3()
                            .px(px(14.0))
                            .py(px(8.0))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        text(|| t_owned("Tools bar extra trigger"))
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(|| {
                                            t_owned("Trigger tools bar with mouse (auto-paused in games & fullscreen)")
                                        })
                                        .text_size(px(11.5))
                                        .text_color(text_muted),
                                    ),
                            )
                            .child(dynamic(move || {
                                let _ = crate::i18n::language();
                                let gs_val = t_extra_gs.clone();
                                let ch_val = t_extra_ch.clone();
                                untracked(move || {
                                    let items = vec![
                                        SelectItem::new("0", t_owned("Close")),
                                        SelectItem::new("1", t_owned("Hold middle mouse button")),
                                    ];
                                    view().test_id("tools-extra-trigger-select").child(
                                        apple_select(
                                            items,
                                            move || {
                                                SharedString::from(
                                                    gs_val().tools_extra_trigger.to_string(),
                                                )
                                            },
                                            t_owned("Tools bar extra trigger"),
                                            false,
                                            Some(168.0),
                                            move |next| {
                                                ch_val("toolsExtraTrigger", next, true);
                                            },
                                        ),
                                    )
                                })
                            })),
                    )
                    .child(when(
                        move || t_sens_vis().tools_extra_trigger == 1,
                        move || {
                            let gs_row = t_sens_gs.clone();
                            let ch_row = t_sens_ch.clone();
                            view()
                                .flex_row()
                                .min_h(px(46.0))
                                .items_center()
                                .gap_3()
                                .px(px(14.0))
                                .py(px(8.0))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .gap(px(2.0))
                                        .child(
                                            text(|| t_owned("Middle-hold sensitivity"))
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        )
                                        .child(
                                            text(|| t_owned("Allowed slight pointer movement while holding the middle button"))
                                                .text_size(px(11.5))
                                                .text_color(text_muted),
                                        ),
                                )
                                .child(dynamic(move || {
                                    let _ = crate::i18n::language();
                                    let gs_val = gs_row.clone();
                                    let ch_val = ch_row.clone();
                                    untracked(move || {
                                        let items = vec![
                                            SelectItem::new("0", t_owned("Strict")),
                                            SelectItem::new("1", t_owned("Standard")),
                                            SelectItem::new("2", t_owned("Relaxed")),
                                        ];
                                        view()
                                            .test_id("tools-middle-hold-sensitivity-select")
                                            .child(apple_select(
                                                items,
                                                move || {
                                                    SharedString::from(
                                                        gs_val()
                                                            .tools_middle_hold_sensitivity
                                                            .to_string(),
                                                    )
                                                },
                                                t_owned("Middle-hold sensitivity"),
                                                false,
                                                Some(168.0),
                                                move |next| {
                                                    ch_val(
                                                        "toolsMiddleHoldSensitivity",
                                                        next,
                                                        true,
                                                    );
                                                },
                                            ))
                                    })
                                }))
                        },
                    ))
                    .child(when(
                        move || {
                            hk_err_vis.error.get().is_some()
                                || t_err_vis.error.get().is_some()
                                || cb_err_vis.error.get().is_some()
                        },
                        move || {
                            let h = hk_err_txt.clone();
                            let th = t_err_txt.clone();
                            let cbh = cb_err_txt.clone();
                            text(move || {
                                SharedString::from(
                                    h.error
                                        .get()
                                        .or_else(|| th.error.get())
                                        .or_else(|| cbh.error.get())
                                        .unwrap_or_default(),
                                )
                            })
                            .px(px(14.0))
                            .text_size(px(12.0))
                            .text_color(move || theme().destructive)
                        },
                    ))
                    .child(shortcut_recorder_dialog(
                        recorder_open,
                        recorder_draft,
                        recorder_hint,
                        hk_dlg,
                    ))
                    .child(shortcut_recorder_dialog(
                        tools_recorder_open,
                        tools_recorder_draft,
                        tools_recorder_hint,
                        t_dlg,
                    ))
                    .child(shortcut_recorder_dialog(
                        cb_recorder_open,
                        cb_recorder_draft,
                        cb_recorder_hint,
                        cb_dlg,
                    )),
            )
        })
        // 3. Startup & System card
        .child({
            let login_owner = owner;
            apple_card_spaced(
                move || t_owned("Startup & system"),
                None::<SharedString>,
                Some(IconName::Settings),
                None,
                None,
                Some(4.0),
                view()
                    .gap(px(2.0))
                    .child(when(
                        move || login_available.get(),
                        move || {
                            setting_row(
                                move || t_owned("Launch at login"),
                                "",
                                move || login_enabled.get(),
                                move |next| {
                                    if login_busy.get_untracked() {
                                        return;
                                    }
                                    login_busy.set(true);
                                    login_err.set(None);
                                    login_owner.run(|| {
                                        spawn(async move {
                                            let res = set_launch_at_login(next).await;
                                            let _ = login_busy.try_set(false);
                                            match res {
                                                Ok(()) => {
                                                    let _ = login_enabled.try_set(next);
                                                }
                                                Err(_) => {
                                                    let _ = login_err.try_set(Some(t("Unable to change the system preference")));
                                                }
                                            }
                                        });
                                    });
                                },
                            )
                        },
                    ))
                    .child(setting_row(
                        move || t_owned("Silent startup"),
                        "",
                        move || gs_sil().silent_start,
                        move |next| ch_sil("silentStart", "", next),
                    ))
                    .child(setting_row(
                        move || t_owned("Hide tray icon"),
                        move || {
                            t_owned(
                                "Reopen MioClip from its shortcut or hotkey to show this setting again",
                            )
                        },
                        move || gs_hide_tray().hide_tray_icon,
                        move |next| ch_hide_tray("hideTrayIcon", "", next),
                    ))
                    .child(setting_row(
                        move || t_owned("Check extension updates on startup"),
                        "",
                        move || gs_ext_upd().check_ext_updates_on_startup,
                        move |next| ch_ext_upd("checkExtUpdatesOnStartup", "", next),
                    ))
                    .child({
                        let on_replay_prefs = Rc::clone(&on_replay_onboarding);
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .px(px(14.0))
                            .py(px(10.0))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        text(|| t_owned("Onboarding Guide"))
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(|| {
                                            t_owned("Replay selection, hold/double-click paste, and tools bar guide")
                                        })
                                        .text_size(px(11.5))
                                        .text_color(move || theme().muted_foreground),
                                    ),
                            )
                            .child(
                                choice(
                                    Some(IconName::Sparkles),
                                    move || t_owned("Open Guide"),
                                    false,
                                    false,
                                    move || on_replay_prefs(),
                                )
                                .test_id("prefs-replay-onboarding"),
                            )
                    })
                    .child(when(
                        move || login_err.get().is_some(),
                        move || {
                            text(move || SharedString::from(login_err.get().unwrap_or_default()))
                                .px(px(14.0))
                                .text_size(px(12.0))
                                .text_color(move || theme().destructive)
                        },
                    )),
            )
        })
        // 4. Diagnostic Log card
        .child(
            style_card_surface(view()).child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px(px(14.0))
                    .py(px(12.0))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(2.0))
                            .child(
                                text(|| t_owned("Diagnostic Log"))
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(|| t_owned("Logs warnings and errors by default (5 MiB cap, reset on launch). Toggle verbose logging in the viewer."))
                                    .text_size(px(11.5))
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                choice(
                                    Some(IconName::FileText),
                                    || t_owned("View log"),
                                    false,
                                    false,
                                    move || diag_log.open_all(),
                                )
                                .test_id("prefs-view-diag-log"),
                            )
                            .child(
                                choice(
                                    Some(IconName::ExternalLink),
                                    || t_owned("Open file"),
                                    false,
                                    false,
                                    move || {
                                        let _ = backend_diag_open.open_diagnostic_log();
                                    },
                                )
                                .test_id("prefs-open-diag-log"),
                            ),
                    ),
            ),
        );

    let trigger_section = view()
        .gap(px(12.0))
        // 1. Triggers panel (`选中文字后显示工具条` + `长按输入区`)
        .child(
            style_card_surface(view())
                .child(setting_row(
                    move || t_owned("Show toolbar on selection"),
                    "",
                    move || gs_auto().auto,
                    move |next| ch_auto("auto", "", next),
                ))
                .child(view().mx_4().h(px(1.0)).bg(move || theme().border))
                .child(setting_row(
                    move || t_owned("Press and hold in text fields"),
                    "",
                    move || gs_hold().hold,
                    move |next| ch_hold("hold", "", next),
                )),
        )
        // 2. Clipboard fallback panel
        .child(style_card_surface(view()).child(setting_row(
            move || t_owned("Clipboard fallback"),
            move || {
                t_owned("Temporarily use the clipboard if UI Automation cannot read the selection.")
            },
            move || gs_fb().fallback,
            move |next| ch_fb("fallback", "", next),
        )))
        // 3. Long-press duration, Toolbar offset, Size, Click feedback, Tooltip speed panel
        .child(
            style_card_surface(view())
                .px_4()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py_3()
                        .child(
                            text(|| t_owned("Press duration"))
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(dynamic(move || {
                            let _ = crate::i18n::language();
                            let gs_d_items = gs_delay_items.clone();
                            let gs_d = gs_delay.clone();
                            let ch_d = ch_delay.clone();
                            untracked(move || {
                                let cur = gs_d_items().delay;
                                let mut opts = vec![400_u32, 500, 600, 800, 1000];
                                if !opts.contains(&cur) {
                                    opts.push(cur);
                                    opts.sort_unstable();
                                }
                                let items: Vec<SelectItem> = opts
                                    .into_iter()
                                    .map(|ms| SelectItem::new(ms.to_string(), format!("{ms} ms")))
                                    .collect();
                                apple_select(
                                    items,
                                    move || SharedString::from(gs_d().delay.to_string()),
                                    move || t_owned("Press duration"),
                                    false,
                                    Some(120.0),
                                    move |next| ch_d("delay", next, true),
                                )
                            })
                        })),
                )
                .child(pref_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .py_3()
                        .child(
                            text(|| t_owned("Vertical offset"))
                                .flex_1()
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(apple_number_input(
                            t_owned("Vertical offset"),
                            "0",
                            true,
                            Some(-200.0),
                            Some(200.0),
                            Some(1.0),
                            Some("px".into()),
                            move || gs_off_y().offset.to_string(),
                            move |next| {
                                if let Ok(v) = next.trim().parse::<f64>()
                                    && v.is_finite()
                                {
                                    let clamped = (v.round() as i32).clamp(-200, 200);
                                    ch_off_y_val("offset", &clamped.to_string(), true);
                                }
                            },
                            Some("bar-offset-y".into()),
                        ))
                        .child(choice(
                            None,
                            move || t_owned("Reset"),
                            false,
                            false,
                            move || {
                                ch_off_y_rst("offset", "0", true);
                            },
                        )),
                )
                .child(pref_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .py_3()
                        .child(
                            text(|| t_owned("Horizontal offset"))
                                .flex_1()
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(apple_number_input(
                            t_owned("Horizontal offset"),
                            "0",
                            true,
                            Some(-200.0),
                            Some(200.0),
                            Some(1.0),
                            Some("px".into()),
                            move || gs_off_x().offset_x.to_string(),
                            move |next| {
                                if let Ok(v) = next.trim().parse::<f64>()
                                    && v.is_finite()
                                {
                                    let clamped = (v.round() as i32).clamp(-200, 200);
                                    ch_off_x_val("offsetX", &clamped.to_string(), true);
                                }
                            },
                            Some("bar-offset-x".into()),
                        ))
                        .child(choice(
                            None,
                            move || t_owned("Reset"),
                            false,
                            false,
                            move || {
                                ch_off_x_rst("offsetX", "0", true);
                            },
                        )),
                )
                .child(pref_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py_3()
                        .child(
                            text(|| t_owned("Action bar size"))
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(dynamic({
                            let gs_sz = gs_cfb.clone();
                            let ch_sz = ch_cfb.clone();
                            move || {
                                let _ = crate::i18n::language();
                                let gs_s = gs_sz.clone();
                                let ch_s = ch_sz.clone();
                                untracked(move || {
                                    apple_select(
                                        vec![
                                            SelectItem::new("0", t_owned("Compact")),
                                            SelectItem::new("1", t_owned("Standard")),
                                            SelectItem::new("2", t_owned("Large")),
                                            SelectItem::new("3", t_owned("Extra Large")),
                                        ],
                                        move || SharedString::from(gs_s().bar_size.to_string()),
                                        move || t_owned("Action bar size"),
                                        false,
                                        Some(140.0),
                                        move |next| ch_s("barSize", next, true),
                                    )
                                })
                            }
                        })),
                )
                .child(pref_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py_3()
                        .child(
                            text(|| t_owned("Tools bar size"))
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(dynamic({
                            let gs_tsz = gs_cfb.clone();
                            let ch_tsz = ch_cfb.clone();
                            move || {
                                let _ = crate::i18n::language();
                                let gs_s = gs_tsz.clone();
                                let ch_s = ch_tsz.clone();
                                untracked(move || {
                                    apple_select(
                                        vec![
                                            SelectItem::new("0", t_owned("Compact")),
                                            SelectItem::new("1", t_owned("Standard")),
                                            SelectItem::new("2", t_owned("Large")),
                                            SelectItem::new("3", t_owned("Extra Large")),
                                        ],
                                        move || {
                                            SharedString::from(gs_s().tools_bar_size.to_string())
                                        },
                                        move || t_owned("Tools bar size"),
                                        false,
                                        Some(140.0),
                                        move |next| ch_s("toolsBarSize", next, true),
                                    )
                                })
                            }
                        })),
                )
                .child(pref_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py_3()
                        .child(
                            text(|| t_owned("Max toolbar items"))
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(dynamic({
                            let gs_mx = gs_cfb.clone();
                            let ch_mx = ch_cfb.clone();
                            move || {
                                let _ = crate::i18n::language();
                                let gs_m = gs_mx.clone();
                                let ch_m = ch_mx.clone();
                                untracked(move || {
                                    apple_select(
                                        vec![
                                            SelectItem::new("0", t_owned("Unlimited")),
                                            SelectItem::new("6", t_owned("6")),
                                            SelectItem::new("8", t_owned("8")),
                                            SelectItem::new("10", t_owned("10")),
                                            SelectItem::new("12", t_owned("12")),
                                            SelectItem::new("15", t_owned("15")),
                                            SelectItem::new("20", t_owned("20")),
                                        ],
                                        move || {
                                            SharedString::from(gs_m().bar_max_items.to_string())
                                        },
                                        move || t_owned("Max toolbar items"),
                                        false,
                                        Some(140.0),
                                        move |next| ch_m("barMaxItems", next, true),
                                    )
                                })
                            }
                        })),
                )
                .child(pref_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py_3()
                        .child(
                            text(|| t_owned("Submenu layout"))
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(dynamic({
                            let gs_sl = gs_cfb.clone();
                            let ch_sl = ch_cfb.clone();
                            move || {
                                let _ = crate::i18n::language();
                                let gs_s = gs_sl.clone();
                                let ch_s = ch_sl.clone();
                                untracked(move || {
                                    apple_select(
                                        vec![
                                            SelectItem::new("0", t_owned("Horizontal icons")),
                                            SelectItem::new("1", t_owned("Vertical list")),
                                        ],
                                        move || {
                                            SharedString::from(gs_s().submenu_layout.to_string())
                                        },
                                        move || t_owned("Submenu layout"),
                                        false,
                                        Some(140.0),
                                        move |next| ch_s("submenuLayout", next, true),
                                    )
                                })
                            }
                        })),
                )
                .child(pref_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py_3()
                        .child(
                            text(|| t_owned("Click feedback"))
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(dynamic({
                            let gs_cfb = gs_cfb.clone();
                            let ch_cfb = ch_cfb.clone();
                            move || {
                                let _ = crate::i18n::language();
                                let gs_c = gs_cfb.clone();
                                let ch_c = ch_cfb.clone();
                                untracked(move || {
                                    apple_select(
                                        vec![
                                            SelectItem::new("1", t_owned("Confirmation pill")),
                                            SelectItem::new("0", t_owned("Close")),
                                        ],
                                        move || {
                                            SharedString::from(gs_c().click_feedback.to_string())
                                        },
                                        move || t_owned("Click feedback"),
                                        false,
                                        Some(140.0),
                                        move |next| ch_c("clickFeedback", next, true),
                                    )
                                })
                            }
                        })),
                )
                .child(pref_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py_3()
                        .child(
                            text(|| t_owned("Tooltip speed"))
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(dynamic(move || {
                            let _ = crate::i18n::language();
                            let gs_t = gs_cfb.clone();
                            let ch_t = ch_cfb.clone();
                            untracked(move || {
                                apple_select(
                                    vec![
                                        SelectItem::new("1", t_owned("Fast")),
                                        SelectItem::new("2", t_owned("Normal")),
                                        SelectItem::new("3", t_owned("Slow")),
                                        SelectItem::new("0", t_owned("Close")),
                                    ],
                                    move || SharedString::from(gs_t().tooltip_speed.to_string()),
                                    move || t_owned("Tooltip speed"),
                                    false,
                                    Some(140.0),
                                    move |next| ch_t("tooltipSpeed", next, true),
                                )
                            })
                        })),
                ),
        );

    view()
        .gap(px(12.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_start()
                .child(dynamic(move || {
                    let _ = crate::i18n::language();
                    let hu = has_update_tab.clone();
                    untracked(move || {
                        apple_segmented_auto(
                            false,
                            vec![
                                SegmentedOption::new("general", t_owned("General")),
                                SegmentedOption::new("trigger", t_owned("Trigger & Bar")),
                                SegmentedOption::new("backup", t_owned("Backup & Sync")),
                                SegmentedOption::new("about", t_owned("About")).with_dot(
                                    "about-tab-update-dot",
                                    {
                                        let hu_dot = hu.clone();
                                        move || hu_dot()
                                    },
                                ),
                            ],
                            move || active_tab.get(),
                            || false,
                            move |next| active_tab.set(SharedString::from(next.to_owned())),
                        )
                    })
                })),
        )
        .child(when(
            move || active_tab.get() == "general",
            move || general_section.clone(),
        ))
        .child(when(
            move || active_tab.get() == "trigger",
            move || trigger_section.clone(),
        ))
        .child(when(
            move || active_tab.get() == "backup",
            move || {
                backup_sync_section(
                    backend_backup.clone(),
                    refresh_backup.clone(),
                    gs_backup().cloud_provider,
                    ch_backup.clone(),
                )
            },
        ))
        .child(when(
            move || active_tab.get() == "about",
            move || {
                let gs_p = gs_prio.clone();
                let ch_p = ch_prio.clone();
                about_page(
                    updater,
                    move || gs_p().update_priority,
                    Rc::new(move |next| {
                        ch_p("updatePriority", next, true);
                    }),
                    Rc::clone(&on_replay_onboarding),
                )
            },
        ))
}

fn setting_row_switch(
    label: impl IntoReactive<SharedString>,
    checked: impl IntoReactive<bool>,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoElement {
    crate::ui::controls::apple_switch(false, label, checked, false, on_change)
}

fn segmented_pref_row(
    label: SharedString,
    options: Vec<SegmentedOption>,
    value: impl Fn() -> SharedString + 'static,
    on_change: impl Fn(&str) + 'static,
) -> View {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .py_2()
        .flex_wrap()
        .child(
            text(label)
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
        .child(apple_segmented_auto(
            true,
            options,
            value,
            || false,
            on_change,
        ))
}

fn pref_divider() -> View {
    view().h(px(1.0)).bg(move || theme().border)
}
