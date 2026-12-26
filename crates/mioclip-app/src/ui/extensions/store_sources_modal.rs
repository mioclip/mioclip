//! Modal dialog for managing built-in official and custom third-party extension store sources.

use std::rc::Rc;

use mioclip_runtime::settings::StoreSourceConfig;
use nsh_base::{button, theme};
use nsh_core::{element::input, prelude::*};

use crate::{
    backend::{
        AppBackend, StoreSourceStatus,
        store::{OFFICIAL_SOURCE_ID, OFFICIAL_SOURCE_NAME, OFFICIAL_STORE_INDEX_URL},
    },
    i18n::{english, t_owned, tr},
    ui::{
        controls::{apple_switch, choice, icon_button, modal_dialog},
        icons::IconName,
        surface::{style_card_surface, text_muted, text_primary},
    },
};

use super::store::StoreViewState;

#[allow(clippy::too_many_arguments)]
pub(super) fn store_sources_modal(
    state: StoreViewState,
    backend: Rc<dyn AppBackend>,
    get_store_sources: Rc<dyn Fn() -> Vec<StoreSourceConfig>>,
    on_refresh_snapshot: Rc<dyn Fn()>,
) -> impl IntoElement {
    let edit_id = signal(None::<String>);
    let name_draft = signal(String::new());
    let url_draft = signal(String::new());
    let form_status = signal(None::<(bool, String)>);
    let probing = signal(false);
    let owner = Owner::current();

    let reset_form = move || {
        edit_id.set(None);
        name_draft.set(String::new());
        url_draft.set(String::new());
        form_status.set(None);
    };

    modal_dialog(
        move || state.sources_modal_open.get(),
        move || {
            state.sources_modal_open.set(false);
            reset_form();
        },
        move || {
            let b_rows = backend.clone();
            let b_probe = backend.clone();
            let b_save = backend.clone();
            let get_sources_rows = get_store_sources.clone();
            let refresh_rows = on_refresh_snapshot.clone();
            let refresh_save = on_refresh_snapshot.clone();
            let _ = crate::i18n::language();

            let header = view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(
                            text(|| t_owned("管理扩展商店源"))
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_primary),
                        )
                        .child(
                            text(|| t_owned("官方源始终启用；自定义源支持 HTTPS 或本地 127.0.0.1 / localhost 调试地址。"))
                                .text_size(px(11.5))
                                .text_color(text_muted)
                                .number_of_lines(2),
                        ),
                )
                .child(
                    icon_button(
                        IconName::X,
                        || t_owned("关闭"),
                        false,
                        false,
                        false,
                        move || {
                            state.sources_modal_open.set(false);
                            reset_form();
                        },
                    )
                    .test_id("store-sources-close"),
                );

            let body = scroll().w_full().max_h(px(460.0)).child(
                view()
                    .w_full()
                    .p_4()
                    .gap(px(12.0))
                    .child(dynamic(move || {
                        let _ = crate::i18n::language();
                        let sources = get_sources_rows();
                        let statuses = state.sources_status.get();
                        let status_for = |id: &str| -> Option<StoreSourceStatus> {
                            statuses.iter().find(|s| s.id == id).cloned()
                        };
                        let off_st = status_for(OFFICIAL_SOURCE_ID);
                        let b_toggle_base = b_rows.clone();
                        let b_del_base = b_rows.clone();
                        let refresh_base = refresh_rows.clone();
                        untracked(move || {
                            let mut col = view().w_full().gap(px(8.0));

                            // Official built-in source row
                            let off_count_txt = match off_st.as_ref() {
                                Some(st) if st.error.is_none() => format!(
                                    "{} {}",
                                    st.item_count,
                                    tr("个扩展", "extensions")
                                ),
                                Some(st) => st.error.clone().unwrap_or_default(),
                                None => String::new(),
                            };
                            col = col.child(
                                style_card_surface(view())
                                    .w_full()
                                    .px_3()
                                    .py(px(10.0))
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        view()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .gap(px(2.0))
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(
                                                        text(|| t_owned(OFFICIAL_SOURCE_NAME))
                                                            .text_size(px(13.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(text_primary)
                                                            .truncate(),
                                                    )
                                                    .child(
                                                        view()
                                                            .px(px(6.0))
                                                            .py(px(1.0))
                                                            .rounded_full()
                                                            .bg(move || {
                                                                theme().primary.opacity(0.14)
                                                            })
                                                            .child(
                                                                text(|| t_owned("官方"))
                                                                    .text_size(px(10.0))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().primary
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                text(OFFICIAL_STORE_INDEX_URL)
                                                    .text_size(px(11.0))
                                                    .text_color(text_muted)
                                                    .truncate(),
                                            )
                                            .child((!off_count_txt.is_empty()).then(|| {
                                                text(off_count_txt)
                                                    .text_size(px(11.0))
                                                    .text_color(text_muted)
                                            })),
                                    ),
                            );

                            // Custom third-party sources
                            for src in sources {
                                let st = status_for(&src.id);
                                let status_line = match st.as_ref() {
                                    _ if !src.enabled => tr("已停用", "Disabled").to_owned(),
                                    Some(s) if s.error.is_some() => {
                                        format!(
                                            "{}: {}",
                                            tr("加载失败", "Failed"),
                                            s.error.as_deref().unwrap_or("")
                                        )
                                    }
                                    Some(s) => format!(
                                        "{} {}",
                                        s.item_count,
                                        tr("个扩展", "extensions")
                                    ),
                                    None => tr("未同步", "Not synced").to_owned(),
                                };
                                let has_err = src.enabled
                                    && st.as_ref().is_some_and(|s| s.error.is_some());

                                let id_toggle = src.id.clone();
                                let b_toggle = b_toggle_base.clone();
                                let r_toggle = refresh_base.clone();
                                let id_edit = src.id.clone();
                                let name_edit = src.name.clone();
                                let url_edit = src.url.clone();
                                let id_del = src.id.clone();
                                let b_del = b_del_base.clone();
                                let r_del = refresh_base.clone();
                                let row_id = format!("store-source-row-{}", src.id);
                                let edit_btn_id = format!("store-source-edit-{}", src.id);
                                let del_btn_id = format!("store-source-delete-{}", src.id);
                                let src_name_a11y = src.name.clone();

                                col = col.child(
                                    style_card_surface(view())
                                        .test_id(&row_id)
                                        .w_full()
                                        .px_3()
                                        .py(px(10.0))
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(10.0))
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .gap(px(2.0))
                                                .child(
                                                    text(src.name.clone())
                                                        .text_size(px(13.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(text_primary)
                                                        .truncate(),
                                                )
                                                .child(
                                                    text(src.url.clone())
                                                        .text_size(px(11.0))
                                                        .text_color(text_muted)
                                                        .truncate(),
                                                )
                                                .child(
                                                    text(status_line)
                                                        .text_size(px(11.0))
                                                        .text_color(move || {
                                                            if has_err {
                                                                theme().destructive
                                                            } else {
                                                                theme().muted_foreground
                                                            }
                                                        })
                                                        .number_of_lines(2),
                                                ),
                                        )
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(6.0))
                                                .flex_shrink_0()
                                                .child(apple_switch(
                                                    true,
                                                    src_name_a11y,
                                                    src.enabled,
                                                    false,
                                                    move |next| {
                                                        match b_toggle.toggle_store_source(
                                                            id_toggle.clone(),
                                                            next,
                                                        ) {
                                                            Ok(()) => {
                                                                r_toggle();
                                                                state.load(b_toggle.clone(), true);
                                                            }
                                                            Err(err) => {
                                                                form_status.set(Some((false, err)));
                                                            }
                                                        }
                                                    },
                                                ))
                                                .child(
                                                    icon_button(
                                                        IconName::Edit,
                                                        || t_owned("编辑"),
                                                        false,
                                                        false,
                                                        false,
                                                        move || {
                                                            edit_id.set(Some(id_edit.clone()));
                                                            name_draft.set(name_edit.clone());
                                                            url_draft.set(url_edit.clone());
                                                            form_status.set(None);
                                                        },
                                                    )
                                                    .test_id(&edit_btn_id),
                                                )
                                                .child(
                                                    icon_button(
                                                        IconName::Trash,
                                                        || t_owned("删除"),
                                                        false,
                                                        true,
                                                        false,
                                                        move || {
                                                            match b_del.delete_store_source(
                                                                id_del.clone(),
                                                            ) {
                                                                Ok(()) => {
                                                                    if edit_id
                                                                        .get_untracked()
                                                                        .as_deref()
                                                                        == Some(id_del.as_str())
                                                                    {
                                                                        reset_form();
                                                                    }
                                                                    if state
                                                                        .source_filter
                                                                        .get_untracked()
                                                                        .as_ref()
                                                                        == id_del.as_str()
                                                                    {
                                                                        state.source_filter.set(
                                                                            SharedString::from(
                                                                                "all",
                                                                            ),
                                                                        );
                                                                    }
                                                                    r_del();
                                                                    state.load(b_del.clone(), true);
                                                                }
                                                                Err(err) => {
                                                                    form_status
                                                                        .set(Some((false, err)));
                                                                }
                                                            }
                                                        },
                                                    )
                                                    .test_id(&del_btn_id),
                                                ),
                                        ),
                                );
                            }

                            col
                        })
                    }))
                    .child(
                        style_card_surface(view())
                            .w_full()
                            .p_3()
                            .gap(px(8.0))
                            .child(
                                text(move || {
                                    if edit_id.get().is_some() {
                                        t_owned("编辑自定义源")
                                    } else {
                                        t_owned("添加自定义源")
                                    }
                                })
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_primary),
                            )
                            .child(
                                input()
                                    .test_id("store-source-name-input")
                                    .w_full()
                                    .h(px(32.0))
                                    .px(px(10.0))
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .bg(move || theme().background)
                                    .text_size(px(12.5))
                                    .text_color(text_primary)
                                    .placeholder(t_owned("源名称，例如：团队扩展源").to_string())
                                    .value(move || name_draft.get())
                                    .on_change(move |v: &str| name_draft.set(v.to_owned())),
                            )
                            .child(
                                input()
                                    .test_id("store-source-url-input")
                                    .w_full()
                                    .h(px(32.0))
                                    .px(px(10.0))
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .bg(move || theme().background)
                                    .text_size(px(12.0))
                                    .text_color(text_primary)
                                    .placeholder(
                                        t_owned("https://example.com/index.json 或 http://127.0.0.1:8080/index.json")
                                            .to_string(),
                                    )
                                    .value(move || url_draft.get())
                                    .on_change(move |v: &str| url_draft.set(v.to_owned())),
                            )
                            .child(when(
                                move || form_status.get().is_some(),
                                move || {
                                    text(move || {
                                        SharedString::from(
                                            form_status
                                                .get()
                                                .map(|(_, m)| m)
                                                .unwrap_or_default(),
                                        )
                                    })
                                    .test_id("store-source-form-status")
                                    .text_size(px(11.5))
                                    .text_color(move || {
                                        let ok = form_status
                                            .get()
                                            .is_some_and(|(ok, _)| ok);
                                        if ok {
                                            AdaptiveColor::rgb(0x15803D, 0x4ADE80)
                                        } else {
                                            AdaptiveColor::rgb(0xDC2626, 0xF87171)
                                        }
                                    })
                                },
                            ))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        choice(
                                            Some(IconName::Activity),
                                            move || {
                                                if probing.get() {
                                                    t_owned("测试中…")
                                                } else {
                                                    t_owned("测试连接")
                                                }
                                            },
                                            false,
                                            move || probing.get(),
                                            move || {
                                                if probing.get_untracked() {
                                                    return;
                                                }
                                                let url = url_draft.get_untracked();
                                                let b = b_probe.clone();
                                                probing.set(true);
                                                form_status.set(None);
                                                owner.run(|| {
                                                    spawn(async move {
                                                        let res = b.probe_store_source(url).await;
                                                        let _ = probing.try_set(false);
                                                        match res {
                                                            Ok(probe) => {
                                                                let n = probe.item_count;
                                                                if untracked(|| {
                                                                    name_draft.try_get()
                                                                })
                                                                .is_some_and(|s| {
                                                                    s.trim().is_empty()
                                                                })
                                                                    && let Some(suggested) =
                                                                        probe.suggested_name
                                                                {
                                                                    let _ = name_draft
                                                                        .try_set(suggested);
                                                                }
                                                                let msg = if english() {
                                                                    format!(
                                                                        "Connected: {n} extensions found"
                                                                    )
                                                                } else {
                                                                    format!(
                                                                        "连接成功，共 {n} 个扩展"
                                                                    )
                                                                };
                                                                let _ = form_status
                                                                    .try_set(Some((true, msg)));
                                                            }
                                                            Err(err) => {
                                                                let _ = form_status
                                                                    .try_set(Some((false, err)));
                                                            }
                                                        }
                                                    });
                                                });
                                            },
                                        )
                                        .test_id("store-source-test-btn"),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(when(
                                                move || edit_id.get().is_some(),
                                                move || {
                                                    button()
                                                        .h(px(28.0))
                                                        .px(px(10.0))
                                                        .rounded(px(7.0))
                                                        .border_1()
                                                        .border_color(move || theme().border)
                                                        .items_center()
                                                        .justify_center()
                                                        .on_press(reset_form)
                                                        .child(
                                                            text(|| t_owned("取消编辑"))
                                                                .text_size(px(12.0))
                                                                .text_color(text_primary),
                                                        )
                                                },
                                            ))
                                            .child(
                                                choice(
                                                    Some(IconName::Check),
                                                    move || {
                                                        if edit_id.get().is_some() {
                                                            t_owned("保存")
                                                        } else {
                                                            t_owned("添加")
                                                        }
                                                    },
                                                    true,
                                                    false,
                                                    move || {
                                                        let eid = edit_id.get_untracked();
                                                        let name = name_draft.get_untracked();
                                                        let url = url_draft.get_untracked();
                                                        match b_save.save_store_source(
                                                            eid, name, url, None,
                                                        ) {
                                                            Ok(_) => {
                                                                reset_form();
                                                                refresh_save();
                                                                state.load(b_save.clone(), true);
                                                            }
                                                            Err(err) => {
                                                                form_status
                                                                    .set(Some((false, err)));
                                                            }
                                                        }
                                                    },
                                                )
                                                .test_id("store-source-save-btn"),
                                            ),
                                    ),
                            ),
                    ),
            );

            view()
                .test_id("store-sources-modal")
                .w(px(560.0))
                .rounded(px(14.0))
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_xl()
                .overflow_hidden()
                .child(header)
                .child(body)
        },
    )
}
