//! Preferences page.

use std::rc::Rc;

use nsh_base::{SelectItem, button, theme};
use nsh_core::{
    element::desktop::{launch_at_login, set_launch_at_login},
    prelude::*,
};

use crate::{
    backend::{AppBackend, AppSnapshot},
    i18n::{t_owned, tr},
    ui::{
        about::about_page,
        backup::backup_sync_section,
        controls::{
            SegmentedOption, apple_number_input, apple_segmented, apple_select, choice, setting_row,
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
    pub allow_login_item: bool,
    pub active_tab: Signal<SharedString>,
    pub updater: UpdaterController,
    pub has_update: Rc<dyn Fn() -> bool>,
    pub diag_log: DiagnosticLogController,
}

pub fn preferences_page<F>(params: PreferencesParams<F>) -> impl IntoElement
where
    F: Fn() -> AppSnapshot + Clone + 'static,
{
    let active_tab = params.active_tab;
    let updater = params.updater;
    let has_update_tab = params.has_update;
    let owner = Owner::current();
    let recorder_open = signal(false);
    let recorder_draft = signal(String::new());
    let recorder_hint = signal(None::<String>);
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
    let gs_hold_det = params.get_snapshot.clone();
    let gs_fb = params.get_snapshot.clone();
    let gs_delay = params.get_snapshot.clone();
    let gs_off = params.get_snapshot.clone();
    let gs_cfb = params.get_snapshot.clone();
    let gs_hk = params.get_snapshot.clone();
    let gs_prio = params.get_snapshot.clone();
    let gs_backup = params.get_snapshot.clone();
    let gs_ext_upd = params.get_snapshot.clone();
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
    let ch_sil = params.on_change;
    let shortcut = params.shortcut;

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
            move || t_owned("外观与语言"),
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
                        segmented_pref_row(
                            t_owned("显示语言"),
                            vec![
                                SegmentedOption::new("0", t_owned("跟随系统")),
                                SegmentedOption::new("1", "简体中文"),
                                SegmentedOption::new("2", "English"),
                            ],
                            move || SharedString::from(gs_l().language.to_string()),
                            move |next| ch_l("language", next, true),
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
                            t_owned("主题模式"),
                            vec![
                                SegmentedOption::new("0", t_owned("跟随系统")),
                                SegmentedOption::new("1", t_owned("深色")),
                                SegmentedOption::new("2", t_owned("浅色")),
                            ],
                            move || SharedString::from(gs_a().appearance.to_string()),
                            move |next| ch_a("appearance", next, true),
                        )
                    })
                }))
                .child(pref_divider())
                .child(dynamic(move || {
                    let _ = crate::i18n::language();
                    let gs_m = gs_mat.clone();
                    let ch_m = ch_mat.clone();
                    untracked(move || {
                        segmented_pref_row(
                            t_owned("窗口材质"),
                            vec![
                                SegmentedOption::new("window", t_owned("云母")),
                                SegmentedOption::new("hud", t_owned("毛玻璃")),
                                SegmentedOption::new("none", t_owned("纯色")),
                            ],
                            move || SharedString::from(gs_m().material.clone()),
                            move |next| ch_m("material", next, true),
                        )
                    })
                }))
                .child(pref_divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py_3()
                        .child(
                            text(|| t_owned("界面缩放"))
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
                                    move || t_owned("界面缩放"),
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
                            text(|| t_owned("高亮颜色"))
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
            let hk_det = shortcut.clone();
            let hk_sw_chk = shortcut.clone();
            let hk_sw_act = shortcut.clone();
            let hk_open = shortcut.clone();
            let hk_open_sw = shortcut.clone();
            let hk_dlg = shortcut.clone();
            let hk_err_vis = shortcut.clone();
            let hk_err_txt = shortcut;
            let login_owner = owner;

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
                move || t_owned("系统与快捷键"),
                None::<SharedString>,
                Some(IconName::Settings),
                None,
                None,
                Some(8.0),
                view()
                    .gap_2()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .px(px(14.0))
                            .py(px(10.0))
                            .child(
                                view()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        text(|| t_owned("全局快捷键"))
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        text(move || {
                                            if hk_det.is_registered() {
                                                t_owned("暂停自动划词时也能唤起工具条。")
                                            } else {
                                                t_owned("快捷键尚未启用")
                                            }
                                        })
                                        .text_size(px(11.5))
                                        .text_color(move || theme().muted_foreground),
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
                                                Some(SharedString::from(tr(
                                                    "设置全局快捷键",
                                                    "Set Global Shortcut",
                                                )))
                                            })
                                            .on_press(open_recorder)
                                            .child(dynamic(move || {
                                                let hk = gs_hk_btn().hotkey;
                                                let _ = crate::i18n::language();
                                                untracked(|| {
                                                    if hk.trim().is_empty() {
                                                        text(|| {
                                                            SharedString::from(tr(
                                                                "点击设置快捷键",
                                                                "Click to record",
                                                            ))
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
                                        move || t_owned("全局快捷键"),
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
                    .child(when(
                        move || login_available.get(),
                        move || {
                            setting_row(
                                move || t_owned("登录时启动"),
                                move || {
                                    #[cfg(target_os = "macos")]
                                    {
                                        t_owned("登录 macOS 时自动启动 MioClip。")
                                    }
                                    #[cfg(target_os = "linux")]
                                    {
                                        t_owned("登录系统时自动启动 MioClip。")
                                    }
                                    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                                    {
                                        t_owned("登录 Windows 时自动启动 MioClip。")
                                    }
                                },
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
                                                    let _ = login_err.try_set(Some(
                                                        tr(
                                                            "使用系统设置失败",
                                                            "Unable to change the system preference",
                                                        )
                                                        .to_owned(),
                                                    ));
                                                }
                                            }
                                        });
                                    });
                                },
                            )
                        },
                    ))
                    .child(pref_divider())
                    .child(setting_row(
                        move || t_owned("静默启动"),
                        move || t_owned("启动时不打开主窗口，仅在后台托盘运行并显示轻提示。"),
                        move || gs_sil().silent_start,
                        move |next| ch_sil("silentStart", "", next),
                    ))
                    .child(pref_divider())
                    .child(setting_row(
                        move || t_owned("启动时检查扩展更新"),
                        move || t_owned("启动时检测一次已安装扩展的新版本，并在侧边栏与扩展页提示。"),
                        move || gs_ext_upd().check_ext_updates_on_startup,
                        move |next| ch_ext_upd("checkExtUpdatesOnStartup", "", next),
                    ))
                    .child(when(
                        move || hk_err_vis.error.get().is_some() || login_err.get().is_some(),
                        move || {
                            let h = hk_err_txt.clone();
                            text(move || {
                                SharedString::from(
                                    h.error
                                        .get()
                                        .or_else(|| login_err.get())
                                        .unwrap_or_default(),
                                )
                            })
                            .text_size(px(12.0))
                            .text_color(move || theme().destructive)
                        },
                    ))
                    .child(shortcut_recorder_dialog(
                        recorder_open,
                        recorder_draft,
                        recorder_hint,
                        hk_dlg,
                    )),
            )
        })
        // 3. Diagnostic Log card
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
                                text(|| t_owned("诊断日志"))
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text(|| t_owned("默认仅记录警告与错误（单文件上限 5 MiB，每次启动自动重置），可在日志窗口开启详细日志。"))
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
                                    || t_owned("查看日志"),
                                    false,
                                    false,
                                    move || diag_log.open_all(),
                                )
                                .test_id("prefs-view-diag-log"),
                            )
                            .child(
                                choice(
                                    Some(IconName::ExternalLink),
                                    || t_owned("打开文件"),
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
                    move || t_owned("选中文字后显示工具条"),
                    move || {
                        SharedString::from(tr(
                            "在选区旁显示适用的扩展动作。",
                            "Show matching actions next to selected text.",
                        ))
                    },
                    move || gs_auto().auto,
                    move |next| ch_auto("auto", "", next),
                ))
                .child(view().mx_4().h(px(1.0)).bg(move || theme().border))
                .child(setting_row(
                    move || t_owned("长按输入区"),
                    move || {
                        SharedString::from(format!(
                            "{} {} {}",
                            t_owned("按住鼠标"),
                            gs_hold_det().delay,
                            t_owned("毫秒后显示粘贴动作。")
                        ))
                    },
                    move || gs_hold().hold,
                    move |next| ch_hold("hold", "", next),
                )),
        )
        // 2. Clipboard fallback panel
        .child(style_card_surface(view()).child(setting_row(
            move || t_owned("剪贴板取词回退"),
            move || t_owned("当 UI 自动化读取失败时，临时借用剪贴板取词。"),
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
                            text(|| t_owned("长按时长"))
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
                                    move || t_owned("长按时长"),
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
                            text(|| t_owned("垂直偏移"))
                                .flex_1()
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(apple_number_input(
                            t_owned("垂直偏移"),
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
                            move || t_owned("重置"),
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
                            text(|| t_owned("水平偏移"))
                                .flex_1()
                                .text_size(px(13.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(apple_number_input(
                            t_owned("水平偏移"),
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
                            move || t_owned("重置"),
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
                            text(|| t_owned("工具条大小"))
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
                                            SelectItem::new("0", t_owned("紧凑")),
                                            SelectItem::new("1", t_owned("标准")),
                                            SelectItem::new("2", t_owned("舒适")),
                                            SelectItem::new("3", t_owned("超大")),
                                        ],
                                        move || SharedString::from(gs_s().bar_size.to_string()),
                                        move || t_owned("工具条大小"),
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
                            text(|| t_owned("最大显示数量"))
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
                                            SelectItem::new("0", t_owned("不限制")),
                                            SelectItem::new("6", t_owned("6 个")),
                                            SelectItem::new("8", t_owned("8 个")),
                                            SelectItem::new("10", t_owned("10 个")),
                                            SelectItem::new("12", t_owned("12 个")),
                                            SelectItem::new("15", t_owned("15 个")),
                                            SelectItem::new("20", t_owned("20 个")),
                                        ],
                                        move || {
                                            SharedString::from(gs_m().bar_max_items.to_string())
                                        },
                                        move || t_owned("最大显示数量"),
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
                            text(|| t_owned("点击反馈"))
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
                                            SelectItem::new("1", t_owned("确认胶囊")),
                                            SelectItem::new("0", t_owned("关闭")),
                                        ],
                                        move || {
                                            SharedString::from(gs_c().click_feedback.to_string())
                                        },
                                        move || t_owned("点击反馈"),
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
                            text(|| t_owned("按钮提示速度"))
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
                                        SelectItem::new("1", t_owned("快速")),
                                        SelectItem::new("2", t_owned("普通")),
                                        SelectItem::new("3", t_owned("慢速")),
                                        SelectItem::new("0", t_owned("关闭")),
                                    ],
                                    move || SharedString::from(gs_t().tooltip_speed.to_string()),
                                    move || t_owned("按钮提示速度"),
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
                        apple_segmented(
                            false,
                            Some(if crate::i18n::english() { 490.0 } else { 460.0 }),
                            vec![
                                SegmentedOption::new("general", t_owned("常规")),
                                SegmentedOption::new("trigger", t_owned("触发与位置")),
                                SegmentedOption::new("backup", t_owned("备份与同步")),
                                SegmentedOption::new("about", t_owned("关于")).with_dot(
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
        .child(apple_segmented(
            true,
            Some(250.0),
            options,
            value,
            || false,
            on_change,
        ))
}

fn pref_divider() -> View {
    view().h(px(1.0)).bg(move || theme().border)
}
