//! Extension installation & batch update controller.

use std::rc::Rc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use nsh_base::{PopoverEvent, button, popover, theme};
use nsh_core::{
    element::input,
    file_dialog::FileFilter,
    picker::{FilePickRequest, PickedStatus},
    prelude::*,
};

use crate::{
    backend::{AppBackend, BatchUpdatePreview, InstallPreview},
    i18n::{english, tr},
    ui::{
        controls::{choice, modal_dialog, style_toolbar_button},
        icons::{IconName, icon},
        surface::{text_muted, text_primary},
    },
};

pub fn format_bilingual_error_for(raw: &str, is_english: bool) -> String {
    let trimmed = raw.trim().strip_prefix("Error: ").unwrap_or(raw.trim());
    if let Some((zh, en)) = trimmed.split_once(" / ") {
        if is_english {
            en.trim().to_owned()
        } else {
            zh.trim().to_owned()
        }
    } else {
        trimmed.to_owned()
    }
}

pub fn format_bilingual_error(raw: &str) -> String {
    format_bilingual_error_for(raw, english())
}

pub fn extract_required_app_version(raw: &str) -> Option<String> {
    let parse_after = |s: &str, needle: &str| -> Option<String> {
        let pos = s.find(needle)?;
        let rest = &s[pos + needle.len()..];
        let ver: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let trimmed = ver.trim_end_matches('.');
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    };
    parse_after(raw, "需要 MioClip v").or_else(|| {
        let lower = raw.to_ascii_lowercase();
        parse_after(&lower, "requires mioclip v")
    })
}

#[derive(Clone)]
pub struct InstallerController {
    owner: Owner,
    backend: Rc<dyn AppBackend>,
    on_refresh: Rc<dyn Fn()>,
    on_open_updates: Rc<dyn Fn()>,
    pub menu: Signal<bool>,
    pub link: Signal<bool>,
    pub busy: Signal<bool>,
    pub hover: Signal<bool>,
    pub url: Signal<String>,
    pub message: Signal<Option<(bool, String)>>,
    pub busy_label: Signal<String>,
    pub preview: Signal<Option<InstallPreview>>,
    pub batch: Signal<Option<BatchUpdatePreview>>,
    pub batch_selected: Signal<Vec<String>>,
    pub upgrade_required: Signal<Option<(String, String)>>,
}

impl InstallerController {
    pub fn new(
        backend: Rc<dyn AppBackend>,
        on_refresh: impl Fn() + 'static,
        on_open_updates: impl Fn() + 'static,
    ) -> Self {
        Self {
            owner: Owner::current(),
            backend,
            on_refresh: Rc::new(on_refresh),
            on_open_updates: Rc::new(on_open_updates),
            menu: signal(false),
            link: signal(false),
            busy: signal(false),
            hover: signal(false),
            url: signal(String::new()),
            message: signal(None),
            busy_label: signal(String::new()),
            preview: signal(None),
            batch: signal(None),
            batch_selected: signal(Vec::new()),
            upgrade_required: signal(None),
        }
    }

    fn spawn_task(&self, fut: impl std::future::Future<Output = ()> + 'static) {
        self.owner.run(|| {
            spawn(fut);
        });
    }

    pub fn spawn_shell_task(&self, fut: impl std::future::Future<Output = ()> + 'static) {
        self.spawn_task(fut);
    }

    fn in_progress(&self) -> bool {
        self.busy.get_untracked()
            || self.preview.get_untracked().is_some()
            || self.batch.get_untracked().is_some()
            || self.upgrade_required.get_untracked().is_some()
    }

    pub fn is_busy(&self) -> bool {
        self.busy.get()
    }

    pub fn set_error(&self, msg: impl AsRef<str>) {
        let _ = self
            .message
            .try_set(Some((true, format_bilingual_error(msg.as_ref()))));
    }

    pub fn set_info(&self, msg: impl Into<String>) {
        let _ = self.message.try_set(Some((false, msg.into())));
    }

    pub fn open_link(&self, initial_url: Option<String>) {
        if self.in_progress() {
            return;
        }
        self.menu.set(false);
        self.message.set(None);
        self.url.set(initial_url.unwrap_or_default());
        self.link.set(true);
    }

    pub fn choose_file(&self) {
        if self.in_progress() {
            return;
        }
        self.menu.set(false);
        self.message.set(None);
        let me = self.clone();
        self.spawn_task(async move {
            let req = FilePickRequest::new(false, 1).filter(FileFilter::new(
                "MioClip Extension",
                ["mioclipextz", "popclipextz", "zip"],
            ));
            let picked = pick_files(req).await;
            let Some(file) = picked.into_iter().next() else {
                return;
            };
            if file.status != PickedStatus::Read {
                me.set_error(tr(
                    "扩展包过大（最大 8 MB）",
                    "Extension package exceeds 8 MB limit",
                ));
                return;
            }
            let b64 = STANDARD.encode(&*file.data);
            me.prepare_with("bytes", b64, tr("正在检查扩展包…", "Inspecting package…"))
                .await;
        });
    }

    pub fn submit_link(&self) {
        if self.in_progress() {
            return;
        }
        let raw = self.url.get_untracked().trim().to_owned();
        let lower = raw.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") {
            self.set_error(tr(
                "请输入以 http:// 或 https:// 开头的链接",
                "Enter an http:// or https:// URL",
            ));
            return;
        }
        let me = self.clone();
        self.spawn_task(async move {
            let ok = me
                .prepare_with(
                    "url",
                    raw,
                    tr("正在下载并检查扩展…", "Downloading and inspecting…"),
                )
                .await;
            if ok {
                let _ = me.link.try_set(false);
                let _ = me.url.try_set(String::new());
            }
        });
    }

    pub fn prepare_url(&self, url: String) {
        if self.in_progress() {
            return;
        }
        let me = self.clone();
        self.spawn_task(async move {
            me.prepare_with(
                "url",
                url,
                tr("正在下载并检查扩展…", "Downloading and inspecting…"),
            )
            .await;
        });
    }

    pub fn prepare_drop_uri(&self, uri: String) {
        if self.in_progress() {
            return;
        }
        let me = self.clone();
        self.spawn_task(async move {
            me.prepare_with("drop", uri, tr("正在检查扩展包…", "Inspecting package…"))
                .await;
        });
    }

    pub fn prepare_snippet(&self, snippet: String) {
        if self.in_progress() {
            return;
        }
        let me = self.clone();
        self.spawn_task(async move {
            me.prepare_with(
                "snippet",
                snippet,
                tr("正在解析扩展片段…", "Inspecting snippet…"),
            )
            .await;
        });
    }

    pub fn update_one(&self, ext_id: String, ext_name: String) {
        if self.in_progress() {
            return;
        }
        let me = self.clone();
        let label = format!(
            "{} {ext_name}…",
            tr("正在检查更新：", "Checking update for")
        );
        self.spawn_task(async move {
            me.prepare_with("update", ext_id, label).await;
        });
    }

    async fn prepare_with(&self, kind: &str, value: String, label: impl Into<String>) -> bool {
        let _ = self.menu.try_set(false);
        let _ = self.busy.try_set(true);
        let _ = self.busy_label.try_set(label.into());
        let _ = self.message.try_set(None);
        let res = self.backend.prepare_install(kind.to_owned(), value).await;
        let _ = self.busy.try_set(false);
        let _ = self.busy_label.try_set(String::new());
        match res {
            Ok(prev) => {
                let _ = self.link.try_set(false);
                let _ = self.preview.try_set(Some(prev));
                true
            }
            Err(err) => {
                if let Some(req) = extract_required_app_version(&err) {
                    let _ = self.link.try_set(false);
                    let _ = self.message.try_set(None);
                    let _ = self
                        .upgrade_required
                        .try_set(Some((req, format_bilingual_error(&err))));
                } else {
                    self.set_error(err);
                }
                false
            }
        }
    }

    pub fn confirm_install(&self, accept: bool) {
        let Some(prev) = self.preview.get_untracked() else {
            return;
        };
        let _ = self.preview.try_set(None);
        let me = self.clone();
        self.spawn_task(async move {
            if accept {
                let _ = me.busy.try_set(true);
                let _ = me
                    .busy_label
                    .try_set(tr("正在安装扩展…", "Installing extension…").to_owned());
            }
            let res = me.backend.finish_install(prev.ticket, accept).await;
            if accept {
                let _ = me.busy.try_set(false);
                let _ = me.busy_label.try_set(String::new());
                match res {
                    Ok(()) => {
                        me.set_info(format!("{} {}", tr("已安装", "Installed"), prev.name));
                        (me.on_refresh)();
                    }
                    Err(e) => me.set_error(e),
                }
            }
        });
    }

    pub fn prepare_update_all(&self) {
        if self.in_progress() {
            return;
        }
        let me = self.clone();
        let _ = self.menu.try_set(false);
        let _ = self.busy.try_set(true);
        let _ = self.busy_label.try_set(
            tr(
                "正在检查所有云端扩展更新…",
                "Checking all cloud extensions for updates…",
            )
            .to_owned(),
        );
        let _ = self.message.try_set(None);
        self.spawn_task(async move {
            let res = me.backend.prepare_update_all().await;
            let _ = me.busy.try_set(false);
            let _ = me.busy_label.try_set(String::new());
            match res {
                Ok(batch) => {
                    if batch.checked == 0 {
                        me.set_info(tr(
                            "暂无可在线更新的云端扩展。",
                            "No cloud extensions to update.",
                        ));
                    } else if batch.updates.is_empty() {
                        if let Some(first_fail) = batch.failed.first() {
                            me.set_error(if english() {
                                format!(
                                    "Failed to check {} extension(s): {}",
                                    batch.failed.len(),
                                    format_bilingual_error(&first_fail.error)
                                )
                            } else {
                                format!(
                                    "{} 个云端扩展检查失败：{}",
                                    batch.failed.len(),
                                    format_bilingual_error(&first_fail.error)
                                )
                            });
                        } else {
                            me.set_info(if english() {
                                format!("All {} cloud extension(s) are up to date.", batch.checked)
                            } else {
                                format!("全部 {} 个云端扩展已是最新版本。", batch.checked)
                            });
                        }
                    } else {
                        let all_ids: Vec<String> =
                            batch.updates.iter().map(|u| u.id.clone()).collect();
                        let _ = me.batch_selected.try_set(all_ids);
                        let _ = me.batch.try_set(Some(batch));
                    }
                }
                Err(err) => me.set_error(err),
            }
        });
    }

    pub fn confirm_update_all(&self, accept: bool) {
        let Some(batch) = self.batch.get_untracked() else {
            return;
        };
        let selected = self.batch_selected.get_untracked();
        if accept && selected.is_empty() {
            return;
        }
        let _ = self.batch.try_set(None);
        let _ = self.batch_selected.try_set(Vec::new());
        let me = self.clone();
        self.spawn_task(async move {
            if accept {
                let _ = me.busy.try_set(true);
                let _ = me
                    .busy_label
                    .try_set(tr("正在更新云端扩展…", "Updating cloud extensions…").to_owned());
            }
            let res = me
                .backend
                .finish_update_all(batch.ticket, accept, selected)
                .await;
            if accept {
                let _ = me.busy.try_set(false);
                let _ = me.busy_label.try_set(String::new());
                match res {
                    Ok(done) => {
                        if done.failed.is_empty() {
                            me.set_info(format!(
                                "{} {} {}",
                                tr("已更新", "Updated"),
                                done.updated,
                                tr("个扩展", "extension(s)")
                            ));
                        } else {
                            me.set_error(format!(
                                "{} {}, {} {}",
                                tr("已更新", "Updated"),
                                done.updated,
                                tr("失败", "failed"),
                                done.failed.len()
                            ));
                        }
                        (me.on_refresh)();
                    }
                    Err(err) => me.set_error(err),
                }
            }
        });
    }

    pub fn handle_dropped_uris(&self, uris: &[String], links: &[String]) {
        self.hover.set(false);
        if self.in_progress() {
            return;
        }
        if uris.len() + links.len() != 1 {
            self.set_error(tr(
                "请一次拖入一个扩展包。",
                "Drop one extension at a time.",
            ));
            return;
        }
        if let Some(uri) = uris.first() {
            let clean = uri.split('?').next().unwrap_or(uri).to_ascii_lowercase();
            if clean.ends_with(".mioclipextz")
                || clean.ends_with(".popclipextz")
                || clean.ends_with(".zip")
            {
                self.prepare_drop_uri(uri.clone());
            } else {
                self.set_error(tr(
                    "请选择不超过 8 MB 的扩展压缩包。",
                    "Choose an extension archive up to 8 MB.",
                ));
            }
            return;
        }
        if let Some(link) = links.first() {
            let lower = link.to_ascii_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                self.prepare_url(link.clone());
            } else {
                self.set_error(tr(
                    "请输入以 http:// 或 https:// 开头的链接",
                    "Enter an http:// or https:// URL",
                ));
            }
        }
    }

    pub fn add_popover(&self, disabled: impl IntoReactive<bool>) -> impl IntoElement {
        let disabled_rx = disabled.into_reactive();
        let me_file = self.clone();
        let me_link = self.clone();

        let trigger_btn = style_toolbar_button(button())
            .test_id("installer-add")
            .flex_row()
            .gap(px(4.0))
            .px(px(10.0))
            .accessibility_label(move || {
                Some(SharedString::from(tr("安装扩展", "Install extension")))
            })
            .disabled(move || disabled_rx.get())
            .child(
                text(move || SharedString::from(tr("安装扩展", "Install extension")))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || theme().foreground),
            )
            .child(icon(IconName::ChevronDown, 11.0, 1.8, move || {
                theme().muted_foreground
            }));

        let me_open = self.clone();
        popover()
            .open(move || Some(me_open.menu.get()))
            .on_open_change(move |ev: &PopoverEvent| {
                if let PopoverEvent::OpenChange(next, _) = ev {
                    me_open.menu.set(*next);
                }
            })
            .placement(Placement::Bottom)
            .align(Align::End)
            .offset(px(5.0))
            .popup_style(|s| {
                s.rounded(px(8.0))
                    .p(px(4.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().popover)
                    .shadow_lg()
            })
            .trigger(trigger_btn)
            .child(
                view()
                    .gap(px(4.0))
                    .child(choice(
                        Some(IconName::Folder),
                        move || SharedString::from(tr("从本地文件安装", "Install from file")),
                        false,
                        false,
                        move || me_file.choose_file(),
                    ))
                    .child(choice(
                        Some(IconName::AppWindow),
                        move || SharedString::from(tr("从链接安装", "Install from link")),
                        false,
                        false,
                        move || me_link.open_link(None),
                    )),
            )
    }

    pub fn status_strip(&self) -> impl IntoElement {
        let me = self.clone();
        let me_txt = self.clone();
        view().child(when(
            move || me.busy.get() || me.hover.get() || me.message.get().is_some(),
            move || {
                let m_txt = me_txt.clone();
                text(move || {
                    let s = if m_txt.busy.get() {
                        let lbl = m_txt.busy_label.get();
                        if lbl.is_empty() {
                            tr("正在处理扩展包…", "Processing package…").to_owned()
                        } else {
                            lbl
                        }
                    } else if m_txt.hover.get() {
                        tr("松开以检查扩展包", "Drop to inspect").to_owned()
                    } else {
                        m_txt.message.get().map(|(_, m)| m).unwrap_or_default()
                    };
                    SharedString::from(s)
                })
                .text_size(px(13.0))
                .text_color(move || {
                    if !m_txt.busy.get()
                        && !m_txt.hover.get()
                        && m_txt.message.get().is_some_and(|(is_err, _)| is_err)
                    {
                        theme().destructive
                    } else {
                        text_primary()
                    }
                })
            },
        ))
    }

    pub fn dialogs(&self) -> impl IntoElement {
        view()
            .child(self.link_dialog())
            .child(self.preview_dialog())
            .child(self.batch_dialog())
            .child(self.upgrade_dialog())
    }

    fn upgrade_dialog(&self) -> impl IntoElement {
        let me_open = self.clone();
        let me_close = self.clone();
        let me_body = self.clone();
        modal_dialog(
            move || me_open.upgrade_required.get().is_some(),
            move || {
                let _ = me_close.upgrade_required.try_set(None);
            },
            move || {
                let Some((req_ver, _detail)) = me_body.upgrade_required.get() else {
                    return view().into_element();
                };
                let cur_ver = mioclip_core::manifest::CURRENT_APP_VERSION;
                let me_cancel = me_body.clone();
                let me_go = me_body.clone();
                let desc = if english() {
                    format!(
                        "This extension requires MioClip v{req_ver} or later, but you are currently running v{cur_ver}. Update MioClip first to install or update it."
                    )
                } else {
                    format!(
                        "该扩展需要 MioClip v{req_ver} 或更高版本，当前主程序版本为 v{cur_ver}，暂时无法安装或更新。请先更新 MioClip。"
                    )
                };
                view()
                    .test_id("installer-upgrade-modal")
                    .w(px(420.0))
                    .max_w(relative(0.92))
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.10),
                        rgb(0xFFFFFF).opacity(0.14),
                    ))
                    .bg(move || theme().popover)
                    .shadow_2xl()
                    .p_5()
                    .gap(px(14.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                view()
                                    .w(px(32.0))
                                    .h(px(32.0))
                                    .flex_shrink_0()
                                    .rounded(px(8.0))
                                    .bg(move || theme().primary.opacity(0.12))
                                    .items_center()
                                    .justify_center()
                                    .child(icon(IconName::CloudDownload, 17.0, 2.0, move || {
                                        theme().primary
                                    })),
                            )
                            .child(
                                view()
                                    .gap(px(2.0))
                                    .child(
                                        text(|| {
                                            SharedString::from(tr(
                                                "需要更新 MioClip",
                                                "MioClip Update Required",
                                            ))
                                        })
                                        .text_size(px(15.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(text_primary),
                                    )
                                    .child(
                                        text(SharedString::from(format!(
                                            "v{cur_ver} → v{req_ver}+"
                                        )))
                                        .text_size(px(11.5))
                                        .font_family("monospace")
                                        .text_color(text_muted),
                                    ),
                            ),
                    )
                    .child(
                        text(SharedString::from(desc))
                            .text_size(px(13.0))
                            .text_color(text_muted),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                choice(
                                    None,
                                    move || SharedString::from(tr("关闭", "Close")),
                                    false,
                                    false,
                                    move || {
                                        let _ = me_cancel.upgrade_required.try_set(None);
                                    },
                                )
                                .test_id("installer-upgrade-close"),
                            )
                            .child(
                                choice(
                                    Some(IconName::ArrowUp),
                                    move || {
                                        SharedString::from(tr("前往检查更新", "Check for updates"))
                                    },
                                    true,
                                    false,
                                    move || {
                                        let _ = me_go.upgrade_required.try_set(None);
                                        (me_go.on_open_updates)();
                                    },
                                )
                                .test_id("installer-upgrade-go"),
                            ),
                    )
                    .into_element()
            },
        )
    }

    fn link_dialog(&self) -> impl IntoElement {
        let me_open = self.clone();
        let me_close = self.clone();
        let me_body = self.clone();
        modal_dialog(
            move || me_open.link.get(),
            move || {
                if !me_close.busy.get_untracked() {
                    me_close.link.set(false);
                }
            },
            move || {
                let me = me_body.clone();
                let me_cancel = me_body.clone();
                let me_sub = me_body.clone();
                let me_busy = me_body.clone();
                let me_err = me_body.clone();
                view()
                    .w(px(430.0))
                    .max_w(relative(0.92))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().popover)
                    .shadow_xl()
                    .p_5()
                    .gap_3()
                    .child(
                        text(|| SharedString::from(tr("从链接安装", "Install from link")))
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary),
                    )
                    .child(
                        input()
                            .test_id("installer-url-input")
                            .h_9()
                            .px_3()
                            .rounded_md()
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().background)
                            .text_size(px(13.0))
                            .text_color(text_primary)
                            .placeholder_color(Hsla::from(rgb(0x8E8E93)))
                            .placeholder("https://…/example.mioclipextz")
                            .label(move || SharedString::from(tr("安装链接", "Install link")))
                            .value(move || me.url.get())
                            .on_change(move |v: &str| me.url.set(v.to_owned()))
                            .on_submit(move |_: &str| me_sub.submit_link()),
                    )
                    .child(when(
                        move || me_busy.busy.get(),
                        || {
                            text(|| SharedString::from(tr("正在处理…", "Working…")))
                                .text_size(px(12.0))
                                .text_color(text_muted)
                        },
                    ))
                    .child(when(
                        move || me_err.message.get().is_some_and(|(e, _)| e),
                        move || {
                            let m_t = me_err.clone();
                            text(move || {
                                SharedString::from(
                                    m_t.message
                                        .get()
                                        .filter(|(e, _)| *e)
                                        .map(|(_, m)| m)
                                        .unwrap_or_default(),
                                )
                            })
                            .text_size(px(12.0))
                            .text_color(move || theme().destructive)
                        },
                    ))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(choice(
                                None,
                                move || SharedString::from(tr("取消", "Cancel")),
                                false,
                                false,
                                move || me_cancel.link.set(false),
                            ))
                            .child(choice(
                                None,
                                move || SharedString::from(tr("检查扩展", "Inspect package")),
                                true,
                                false,
                                {
                                    let m = me_body.clone();
                                    move || m.submit_link()
                                },
                            )),
                    )
            },
        )
    }

    fn preview_dialog(&self) -> impl IntoElement {
        let me_open = self.clone();
        let me_close = self.clone();
        let me_body = self.clone();
        modal_dialog(
            move || me_open.preview.get().is_some(),
            move || me_close.confirm_install(false),
            move || {
                let Some(prev) = me_body.preview.get() else {
                    return view().into_element();
                };
                let me_no = me_body.clone();
                let me_yes = me_body.clone();
                let me_busy = me_body.clone();
                let me_err = me_body.clone();
                let fmt_ver = |v: Option<&str>| -> String {
                    v.filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| tr("版本未知", "Unknown version").to_owned())
                };
                let ver_text = if prev.existing {
                    format!(
                        "{} → {}",
                        fmt_ver(prev.previous.as_deref()),
                        fmt_ver(prev.version.as_deref())
                    )
                } else {
                    fmt_ver(prev.version.as_deref())
                };
                let existing = prev.existing;

                view()
                    .w(px(430.0))
                    .max_w(relative(0.92))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().popover)
                    .shadow_xl()
                    .p_5()
                    .gap_3()
                    .child(
                        text(prev.name)
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary),
                    )
                    .child(
                        view()
                            .gap_2()
                            .child(
                                text(prev.id)
                                    .text_size(px(13.0))
                                    .text_color(text_primary),
                            )
                            .child(
                                text(ver_text)
                                    .text_size(px(13.0))
                                    .text_color(text_primary),
                            )
                            .child(
                                text(
                                    prev.source
                                        .unwrap_or_else(|| tr("本地文件", "Local file").to_owned()),
                                )
                                .text_size(px(12.0))
                                .text_color(text_muted),
                            )
                            .child(
                                text(|| {
                                    SharedString::from(tr(
                                        "扩展可以运行脚本和访问网络。请只安装信任的扩展。",
                                        "Extensions can run scripts and access the network. Only install trusted packages.",
                                    ))
                                })
                                .text_size(px(13.0))
                                .text_color(text_primary),
                            ),
                    )
                    .child(when(
                        move || me_busy.busy.get(),
                        || {
                            text(|| SharedString::from(tr("正在处理…", "Working…")))
                                .text_size(px(12.0))
                                .text_color(text_muted)
                        },
                    ))
                    .child(when(
                        move || me_err.message.get().is_some_and(|(e, _)| e),
                        move || {
                            let m_t = me_err.clone();
                            text(move || {
                                SharedString::from(
                                    m_t.message
                                        .get()
                                        .filter(|(e, _)| *e)
                                        .map(|(_, m)| m)
                                        .unwrap_or_default(),
                                )
                            })
                            .text_size(px(12.0))
                            .text_color(move || theme().destructive)
                        },
                    ))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(choice(
                                None,
                                move || SharedString::from(tr("取消", "Cancel")),
                                false,
                                false,
                                move || me_no.confirm_install(false),
                            ))
                            .child(choice(
                                None,
                                move || {
                                    SharedString::from(if existing {
                                        tr("确认替换", "Replace")
                                    } else {
                                        tr("确认安装", "Install")
                                    })
                                },
                                true,
                                false,
                                move || me_yes.confirm_install(true),
                            )),
                    )
                    .into_element()
            },
        )
    }

    fn batch_dialog(&self) -> impl IntoElement {
        let me_open = self.clone();
        let me_close = self.clone();
        let me_body = self.clone();
        modal_dialog(
            move || me_open.batch.get().is_some(),
            move || me_close.confirm_update_all(false),
            move || {
                let Some(batch) = me_body.batch.get_untracked() else {
                    return view().into_element();
                };
                let all_ids: Vec<String> = batch.updates.iter().map(|u| u.id.clone()).collect();
                let total = all_ids.len();
                let sel_sig = me_body.batch_selected;
                let all_ids_count = all_ids.clone();
                let sel_count: Rc<dyn Fn() -> usize> = Rc::new(move || {
                    sel_sig.with(|cur| all_ids_count.iter().filter(|id| cur.contains(id)).count())
                });
                let me_no = me_body.clone();
                let me_yes = me_body.clone();
                let sel_all_sig = me_body.batch_selected;
                let sel_inv_sig = me_body.batch_selected;
                let all_ids_sel = all_ids.clone();
                let all_ids_inv = all_ids;
                let format_batch_ver = |v: Option<&str>| -> String {
                    v.filter(|s| !s.is_empty())
                        .map(|s| format!("v{}", s.trim_start_matches(['v', 'V'])))
                        .unwrap_or_else(|| tr("未知", "?").to_owned())
                };
                let mut list = view().gap_2().pr_1();
                for item in &batch.updates {
                    let item_id_press = item.id.clone();
                    let sel_row_sig = me_body.batch_selected;
                    let is_checked_of = {
                        let id = item.id.clone();
                        let s = me_body.batch_selected;
                        Rc::new(move || s.with(|cur| cur.contains(&id)))
                    };
                    let chk_sel = Rc::clone(&is_checked_of);
                    let chk_row_bd = Rc::clone(&is_checked_of);
                    let chk_row_bg = Rc::clone(&is_checked_of);
                    let chk_box_bd = Rc::clone(&is_checked_of);
                    let chk_box_bg = Rc::clone(&is_checked_of);
                    let chk_icon = is_checked_of;
                    let ver = format!(
                        "{} → {}",
                        format_batch_ver(item.previous.as_deref()),
                        format_batch_ver(item.version.as_deref())
                    );
                    list = list.child(
                        button()
                            .test_id(&format!("batch-item-{}", item.id))
                            .accessibility_label(item.name.clone())
                            .selected(move || chk_sel())
                            .w_full()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .rounded(px(10.0))
                            .border_1()
                            .border_color(move || {
                                if chk_row_bd() {
                                    theme().primary.opacity(0.32)
                                } else {
                                    theme().border
                                }
                            })
                            .bg(move || {
                                if chk_row_bg() {
                                    theme().primary.opacity(0.06)
                                } else {
                                    theme().card
                                }
                            })
                            .hover(|s| {
                                s.bg(AdaptiveColor::new(
                                    rgb(0x000000).opacity(0.05),
                                    rgb(0xFFFFFF).opacity(0.08),
                                ))
                            })
                            .active(|s| s.opacity(0.85))
                            .px(px(12.0))
                            .py(px(8.0))
                            .on_press(move || {
                                let mut cur = sel_row_sig.get_untracked();
                                if let Some(pos) = cur.iter().position(|x| x == &item_id_press) {
                                    cur.remove(pos);
                                } else {
                                    cur.push(item_id_press.clone());
                                }
                                let _ = sel_row_sig.try_set(cur);
                            })
                            .child(
                                view()
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .rounded(px(5.0))
                                    .border_1()
                                    .border_color(move || {
                                        if chk_box_bd() {
                                            theme().primary
                                        } else {
                                            theme().muted_foreground.opacity(0.45)
                                        }
                                    })
                                    .bg(move || {
                                        if chk_box_bg() {
                                            theme().primary
                                        } else {
                                            theme().primary.opacity(0.0)
                                        }
                                    })
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .child(when(
                                        move || chk_icon(),
                                        || {
                                            icon(IconName::Check, 11.0, 2.8, move || {
                                                theme().primary_foreground
                                            })
                                        },
                                    )),
                            )
                            .child(
                                view()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .items_start()
                                    .gap(px(2.0))
                                    .child(
                                        text(item.name.clone())
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(text_primary)
                                            .number_of_lines(1),
                                    )
                                    .child(
                                        text(item.id.clone())
                                            .text_size(px(11.0))
                                            .text_color(text_muted)
                                            .number_of_lines(1),
                                    ),
                            )
                            .child(
                                view()
                                    .px_2()
                                    .py(px(2.0))
                                    .rounded_full()
                                    .bg(move || theme().primary.opacity(0.10))
                                    .flex_shrink_0()
                                    .child(
                                        text(ver)
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || theme().primary),
                                    ),
                            ),
                    );
                }

                let cnt_txt = Rc::clone(&sel_count);
                let cnt_all_dis = Rc::clone(&sel_count);
                let selection_bar = view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(move || {
                            let k = cnt_txt();
                            SharedString::from(if english() {
                                format!("{k} of {total} selected")
                            } else {
                                format!("已选 {k} / {total}")
                            })
                        })
                        .test_id("batch-selected-count")
                        .text_size(px(12.0))
                        .text_color(text_muted),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                choice(
                                    None,
                                    move || SharedString::from(tr("全选", "Select all")),
                                    false,
                                    move || cnt_all_dis() == total,
                                    move || {
                                        let _ = sel_all_sig.try_set(all_ids_sel.clone());
                                    },
                                )
                                .test_id("batch-select-all"),
                            )
                            .child(
                                choice(
                                    None,
                                    move || SharedString::from(tr("反选", "Invert")),
                                    false,
                                    false,
                                    move || {
                                        let cur = sel_inv_sig.get_untracked();
                                        let next: Vec<String> = all_ids_inv
                                            .iter()
                                            .filter(|id| !cur.iter().any(|c| c == *id))
                                            .cloned()
                                            .collect();
                                        let _ = sel_inv_sig.try_set(next);
                                    },
                                )
                                .test_id("batch-invert-selection"),
                            ),
                    );

                let failed_box = (!batch.failed.is_empty()).then(|| {
                    let mut fcol = view()
                        .px_3()
                        .py_2()
                        .rounded(px(9.0))
                        .bg(move || theme().destructive.opacity(0.10))
                        .border_1()
                        .border_color(move || theme().destructive.opacity(0.25))
                        .gap_1();
                    for fail in &batch.failed {
                        let who = if fail.name.is_empty() {
                            &fail.id
                        } else {
                            &fail.name
                        };
                        fcol = fcol.child(
                            text(format!("{who}: {}", format_bilingual_error(&fail.error)))
                                .text_size(px(11.5))
                                .text_color(move || theme().destructive)
                                .number_of_lines(1),
                        );
                    }
                    fcol
                });

                let updates_empty = batch.updates.is_empty();
                let count = batch.updates.len();
                let heading = if english() {
                    format!("{count} cloud extension update(s) available")
                } else {
                    format!("发现 {count} 个云端扩展更新")
                };
                let subtitle = if english() {
                    format!(
                        "Checked {} cloud extension(s), {} up to date",
                        batch.checked, batch.up_to_date
                    )
                } else {
                    format!(
                        "共检查 {} 个云端扩展，{} 个已是最新",
                        batch.checked, batch.up_to_date
                    )
                };

                view()
                    .w(px(460.0))
                    .max_w(relative(0.92))
                    .rounded(px(16.0))
                    .border_1()
                    .border_color(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.10),
                        rgb(0xFFFFFF).opacity(0.14),
                    ))
                    .bg(move || theme().popover)
                    .shadow_2xl()
                    .overflow_hidden()
                    .child(
                        view()
                            .px_5()
                            .pt_4()
                            .pb_3()
                            .gap(px(2.0))
                            .child(
                                text(heading)
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_primary),
                            )
                            .child(text(subtitle).text_size(px(12.0)).text_color(text_muted)),
                    )
                    .child(view().h(px(1.0)).bg(AdaptiveColor::new(
                        rgb(0x000000).opacity(0.06),
                        rgb(0xFFFFFF).opacity(0.08),
                    )))
                    .child(
                        view()
                            .px_5()
                            .py(px(14.0))
                            .gap(px(10.0))
                            .child(selection_bar)
                            .child(scroll().max_h(px(240.0)).child(list))
                            .child(failed_box),
                    )
                    .child(
                        view()
                            .px_5()
                            .py(px(14.0))
                            .border_t_1()
                            .border_color(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.06),
                                rgb(0xFFFFFF).opacity(0.08),
                            ))
                            .flex_row()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.015),
                                rgb(0xFFFFFF).opacity(0.02),
                            ))
                            .child(choice(
                                None,
                                move || SharedString::from(tr("取消", "Cancel")),
                                false,
                                false,
                                move || me_no.confirm_update_all(false),
                            ))
                            .child((!updates_empty).then(|| {
                                let cnt_lbl = Rc::clone(&sel_count);
                                let cnt_dis = Rc::clone(&sel_count);
                                choice(
                                    None,
                                    move || {
                                        let k = cnt_lbl();
                                        SharedString::from(if english() {
                                            if k > 0 {
                                                format!("Update ({k})")
                                            } else {
                                                "Update".to_owned()
                                            }
                                        } else if k > 0 {
                                            format!("更新 ({k})")
                                        } else {
                                            "更新".to_owned()
                                        })
                                    },
                                    true,
                                    move || cnt_dis() == 0,
                                    move || me_yes.confirm_update_all(true),
                                )
                                .test_id("batch-confirm-update")
                            })),
                    )
                    .into_element()
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_bilingual_error_strips_prefix_and_selects_locale() {
        assert_eq!(
            format_bilingual_error_for("  Error: 安装失败 / Install failed  ", false),
            "安装失败"
        );
        assert_eq!(
            format_bilingual_error_for("  Error: 安装失败 / Install failed  ", true),
            "Install failed"
        );
        assert_eq!(
            format_bilingual_error_for("Error: plain error", false),
            "plain error"
        );
        assert_eq!(
            format_bilingual_error_for("Error: plain error", true),
            "plain error"
        );
    }

    #[test]
    fn extract_required_app_version_parses_zh_and_en() {
        assert_eq!(
            extract_required_app_version(
                "需要 MioClip v0.9.0 或更高版本，请先更新主程序 / Requires MioClip v0.9.0 or later"
            )
            .as_deref(),
            Some("0.9.0")
        );
        assert_eq!(
            extract_required_app_version("Requires MioClip v1.2.3 or later.").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(
            extract_required_app_version("Download failed (HTTP 404)"),
            None
        );
    }
}
