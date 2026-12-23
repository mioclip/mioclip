//! App auto-updater card.

use std::rc::Rc;

use nsh_base::{SelectItem, progress, theme};
use nsh_core::prelude::*;

use crate::{
    i18n::{english, tr},
    ui::{
        controls::{apple_select, choice, update_indicator_dot},
        icons::IconName,
        surface::{apple_card_spaced, format_local_timestamp, text_muted, text_primary},
    },
    updater::{UpdatePhase, UpdatePriority, UpdaterController},
};

pub fn update_card(
    ctrl: UpdaterController,
    priority: impl Fn() -> String + 'static,
    on_priority: Rc<dyn Fn(&str)>,
) -> impl IntoElement {
    let priority_rc: Rc<dyn Fn() -> String> = Rc::new(priority);
    let p_val = priority_rc;

    let body = view()
        .gap(px(12.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(|| SharedString::from(tr("更新来源", "Update source")))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_primary),
                )
                .child(dynamic(move || {
                    let _ = crate::i18n::language();
                    let p_v = p_val.clone();
                    let on_pri = Rc::clone(&on_priority);
                    untracked(move || {
                        let source_items = vec![
                            SelectItem::new(
                                "mirror",
                                SharedString::from(tr("加速镜像优先", "Mirrors first")),
                            ),
                            SelectItem::new(
                                "official",
                                SharedString::from(tr("GitHub 直连优先", "GitHub first")),
                            ),
                        ];
                        apple_select(
                            source_items,
                            move || {
                                SharedString::from(UpdatePriority::from_str_value(&p_v()).as_str())
                            },
                            SharedString::from(tr("更新来源", "Update source")),
                            false,
                            Some(185.0),
                            move |next| on_pri(next),
                        )
                    })
                })),
        )
        .child(view().h(px(1.0)).bg(move || theme().border))
        .child(dynamic(move || {
            let phase = ctrl.phase.get();
            let avail = ctrl.available.get();
            let src = ctrl.source.get();
            let err = ctrl.error.get();
            let last_chk = ctrl.last_check.get();
            let _ = crate::i18n::language();
            untracked(|| {
                let status_txt = SharedString::from(match phase {
                    UpdatePhase::Development => tr(
                        "开发模式下不检查更新",
                        "Updates are disabled in development builds",
                    ),
                    UpdatePhase::Idle => tr("等待检查", "Waiting to check"),
                    UpdatePhase::Checking => tr("正在检查更新…", "Checking for updates…"),
                    UpdatePhase::Current => tr("已是最新版本", "Up to date"),
                    UpdatePhase::Available => tr("发现新版本", "Update available"),
                    UpdatePhase::Downloading => tr("正在下载更新", "Downloading update"),
                    UpdatePhase::Ready => {
                        tr("更新已验证，重启后生效", "Verified and ready to install")
                    }
                    UpdatePhase::Installing => tr("正在安装并重启…", "Installing and restarting…"),
                    UpdatePhase::Failed => tr("检查更新失败", "Could not check for updates"),
                });

                let source_stamp = (!src.is_empty()).then(|| {
                    if let Some(ts) = last_chk {
                        format!(
                            "{src} · {} {}",
                            tr("上次检查", "Last checked"),
                            format_local_timestamp(ts)
                        )
                    } else {
                        src.to_string()
                    }
                });

                let show_check = matches!(
                    phase,
                    UpdatePhase::Idle
                        | UpdatePhase::Current
                        | UpdatePhase::Available
                        | UpdatePhase::Failed
                );

                let action_buttons = view()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(show_check.then(|| {
                        choice(
                            None,
                            move || SharedString::from(tr("检查更新", "Check for updates")),
                            false,
                            false,
                            move || ctrl.check_in_background(true),
                        )
                    }))
                    .child(
                        (phase == UpdatePhase::Available
                            && avail.as_ref().is_some_and(|a| a.can_install))
                        .then(|| {
                            choice(
                                None,
                                move || SharedString::from(tr("下载更新", "Download update")),
                                true,
                                false,
                                move || ctrl.download_in_background(),
                            )
                        }),
                    )
                    .child((phase == UpdatePhase::Downloading).then(|| {
                        choice(
                            None,
                            move || SharedString::from(tr("取消下载", "Cancel download")),
                            false,
                            false,
                            move || ctrl.cancel(),
                        )
                    }))
                    .child((phase == UpdatePhase::Ready).then(|| {
                        choice(
                            None,
                            move || {
                                SharedString::from(if english() {
                                    "Install and restart"
                                } else {
                                    "安装并重启"
                                })
                            },
                            true,
                            false,
                            move || ctrl.install_in_background(),
                        )
                    }));

                view()
                    .gap(px(12.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(3.0))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                avail.is_some().then(|| update_indicator_dot(6.0)),
                                            )
                                            .child(
                                                text(status_txt)
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(text_primary),
                                            )
                                            .child(avail.as_ref().map(|a| {
                                                text(format!("v{}", a.version))
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || theme().primary)
                                            })),
                                    )
                                    .child(source_stamp.map(|st| {
                                        text(st).text_size(px(12.0)).text_color(text_muted)
                                    })),
                            )
                            .child(action_buttons),
                    )
                    .child(avail.as_ref().filter(|a| !a.can_install).map(|_| {
                        text(|| {
                            SharedString::from(tr(
                                "当前目录不可写。请将应用放在当前用户可写的独立目录后重试。",
                                "Move the app to its own writable folder and try again.",
                            ))
                        })
                        .text_size(px(13.0))
                        .text_color(move || theme().destructive)
                    }))
                    .child((phase == UpdatePhase::Downloading).then(|| {
                        let mb = |n: u64| format!("{:.1} MB", n as f64 / 1_048_576.0);
                        view()
                            .gap_2()
                            .child(
                                progress()
                                    .value(move || {
                                        let prog = ctrl.progress.get();
                                        let total_bytes = prog.total.unwrap_or(0);
                                        if total_bytes > 0 {
                                            ((prog.received as f64 / total_bytes as f64) * 100.0)
                                                .clamp(0.0, 100.0)
                                                as f32
                                        } else {
                                            0.0
                                        }
                                    })
                                    .accessibility_label(Some(SharedString::from(tr(
                                        "更新下载进度",
                                        "Update progress",
                                    ))))
                                    .track_style(|s| {
                                        s.h_2().rounded_full().bg(move || theme().muted)
                                    })
                                    .indicator_style(|s| {
                                        s.h_full().rounded_full().bg(move || theme().primary)
                                    }),
                            )
                            .child(
                                text(move || {
                                    let prog = ctrl.progress.get();
                                    let total_bytes = prog.total.unwrap_or(0);
                                    let percent = (prog.received * 100)
                                        .checked_div(total_bytes)
                                        .map_or(0, |p| p.min(100));
                                    SharedString::from(if total_bytes > 0 {
                                        format!(
                                            "{} / {} · {}%",
                                            mb(prog.received),
                                            mb(total_bytes),
                                            percent
                                        )
                                    } else if prog.received > 0 {
                                        mb(prog.received)
                                    } else {
                                        tr("正在连接…", "Connecting…").to_string()
                                    })
                                })
                                .text_size(px(12.0))
                                .text_color(text_muted),
                            )
                    }))
                    .child((!err.is_empty()).then(|| {
                        text(err.clone())
                            .text_size(px(12.0))
                            .text_color(move || theme().destructive)
                    }))
                    .child(
                        avail
                            .as_ref()
                            .and_then(|a| a.notes.as_ref())
                            .filter(|notes| !notes.trim().is_empty())
                            .map(|notes| {
                                view()
                                    .rounded(px(10.0))
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .bg(AdaptiveColor::new(
                                        rgb(0x000000).opacity(0.025),
                                        rgb(0xFFFFFF).opacity(0.04),
                                    ))
                                    .p_3()
                                    .gap(px(6.0))
                                    .child(
                                        text(|| {
                                            SharedString::from(tr("更新日志", "Release notes"))
                                        })
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(text_muted),
                                    )
                                    .child(
                                        text(notes.clone())
                                            .text_size(px(12.5))
                                            .line_height(px(19.0))
                                            .text_color(text_primary),
                                    )
                            }),
                    )
            })
        }));

    apple_card_spaced(
        move || SharedString::from(tr("软件更新", "Software update")),
        None::<SharedString>,
        Some(IconName::RotateCcw),
        None,
        None,
        Some(12.0),
        body,
    )
}
