//! Centered PopClip-style modal dialog for extension options and folder management.

use std::{collections::HashMap, rc::Rc};

use nsh_base::{button, theme};
use nsh_core::{element::input, prelude::*};

use crate::{
    backend::{AppBackend, ExtensionAppFilterView, ExtensionItem, ExtensionSourceView},
    i18n::{english, t_owned, tr},
    ui::{
        controls::{
            SegmentedOption, apple_segmented, apple_switch, button_tooltip, choice, icon_button,
            modal_dialog,
        },
        icon_picker::{IconPickerState, IconPickerTarget},
        icons::{IconName, icon},
        installer::InstallerController,
        surface::{text_muted, text_primary},
    },
};

use super::{extension_glyph, extension_source_badge};

#[allow(clippy::too_many_arguments)]
pub(super) fn extension_settings_modal(
    ext_by_id: Memo<Rc<HashMap<String, Rc<ExtensionItem>>>>,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    on_refresh: Rc<dyn Fn()>,
    picker_state: IconPickerState,
    settings_modal_id: Signal<Option<String>>,
    drafts: Signal<HashMap<String, String>>,
    option_error: Signal<Option<String>>,
    delete_target: Signal<Option<(String, String)>>,
    on_change: crate::ui::ChangeCallback,
) -> impl IntoElement {
    let source_view = signal(None::<ExtensionSourceView>);
    let active_source_file = signal(None::<String>);
    let close_modal = move || {
        settings_modal_id.set(None);
        source_view.set(None);
        active_source_file.set(None);
        drafts.set(HashMap::new());
        option_error.set(None);
    };

    let modal_ext: Memo<Option<Rc<ExtensionItem>>> = computed(move || {
        let target_id = settings_modal_id.get()?;
        ext_by_id.with(|m| {
            m.get(&target_id).map(|orig| {
                let mut stripped = (**orig).clone();
                stripped.app_filter = None;
                Rc::new(stripped)
            })
        })
    });

    modal_dialog(
        move || settings_modal_id.get().is_some(),
        close_modal,
        move || {
            let backend = backend.clone();
            let installer = installer.clone();
            let on_refresh = on_refresh.clone();
            let on_change = on_change.clone();
            dynamic(move || {
                if let Some(src) = source_view.get() {
                    return render_source_viewer_card(
                        src,
                        backend.clone(),
                        installer.clone(),
                        source_view,
                        active_source_file,
                        on_change.clone(),
                    )
                    .into_element();
                }
                let Some(ext_rc) = modal_ext.get() else {
                    return view().into_element();
                };
                let ext = (*ext_rc).clone();
                let initial_app_filter =
                    ext_by_id.with_untracked(|m| m.get(&ext.id).and_then(|e| e.app_filter.clone()));
                let _ = crate::i18n::language();
                if ext.folder {
                    render_folder_modal_card(
                        ext,
                        picker_state,
                        settings_modal_id,
                        drafts,
                        option_error,
                        on_change.clone(),
                    )
                    .into_element()
                } else {
                    render_extension_modal_card(
                        ext,
                        initial_app_filter,
                        backend.clone(),
                        installer.clone(),
                        on_refresh.clone(),
                        source_view,
                        picker_state,
                        settings_modal_id,
                        drafts,
                        option_error,
                        delete_target,
                        on_change.clone(),
                    )
                    .into_element()
                }
            })
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn render_extension_modal_card(
    ext: ExtensionItem,
    initial_app_filter: Option<ExtensionAppFilterView>,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    on_refresh: Rc<dyn Fn()>,
    source_view: Signal<Option<ExtensionSourceView>>,
    picker_state: IconPickerState,
    settings_modal_id: Signal<Option<String>>,
    drafts: Signal<HashMap<String, String>>,
    option_error: Signal<Option<String>>,
    delete_target: Signal<Option<(String, String)>>,
    on_change: crate::ui::ChangeCallback,
) -> View {
    let picker_tgt = IconPickerTarget {
        id: ext.id.clone(),
        title: ext.name.clone(),
        icon: ext.icon.clone().or_else(|| ext.custom_icon.clone()),
        custom_icon: ext.custom_icon.clone(),
        default_icon: ext.default_icon.clone(),
    };
    let ver_caption = ext
        .version
        .as_deref()
        .filter(|v| !v.is_empty())
        .map(|v| format!("v{} · ", v.trim_start_matches(['v', 'V'])))
        .unwrap_or_default();

    let id_upd = ext.id.clone();
    let name_upd = ext.name.clone();
    let inst_upd = installer.clone();

    let id_del = ext.id.clone();
    let name_del = ext.name.clone();
    let id_src = ext.id.clone();
    let backend_src = backend.clone();
    let inst_src = installer.clone();
    let id_dup = ext.id.clone();
    let backend_dup = backend.clone();
    let inst_dup = installer.clone();
    let refresh_dup = on_refresh;

    let id_toggle = ext.id.clone();
    let on_toggle = on_change.clone();

    let header = view()
        .flex_row()
        .items_center()
        .px_4()
        .py_3()
        .gap(px(10.0))
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            button()
                .test_id("modal-icon-btn")
                .accessibility_label(move || Some(t_owned("更换图标")))
                .tooltip(button_tooltip(t_owned("更换图标")))
                .w(px(32.0))
                .h(px(32.0))
                .flex_shrink_0()
                .rounded(px(8.0))
                .border_1()
                .border_color(move || theme().border)
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.04),
                    rgb(0xFFFFFF).opacity(0.08),
                ))
                .hover(|s| s.border_color(move || theme().primary.opacity(0.5)))
                .items_center()
                .justify_center()
                .on_press(move || picker_state.open(picker_tgt.clone()))
                .child(extension_glyph(&ext, true, 18.0)),
        )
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
                        .min_w(px(0.0))
                        .child(
                            text(t_owned(&ext.name))
                                .text_size(px(14.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_primary)
                                .number_of_lines(1),
                        )
                        .child(extension_source_badge(&ext)),
                )
                .child(
                    text(format!("{ver_caption}{}", ext.id))
                        .text_size(px(11.0))
                        .text_color(text_muted)
                        .number_of_lines(1),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(ext.online.then(|| {
                    icon_button(
                        IconName::Download,
                        SharedString::from(tr("检查更新", "Check for updates")),
                        false,
                        false,
                        false,
                        move || inst_upd.update_one(id_upd.clone(), name_upd.clone()),
                    )
                }))
                .child((!ext.builtin).then(|| {
                    icon_button(
                        IconName::Code,
                        t_owned("查看源码"),
                        false,
                        false,
                        false,
                        move || match backend_src.extension_source(&id_src) {
                            Ok(src) => source_view.set(Some(src)),
                            Err(err) => inst_src.set_error(err),
                        },
                    )
                    .test_id("modal-view-source")
                }))
                .child((!ext.builtin).then(|| {
                    icon_button(
                        IconName::Copy,
                        t_owned("创建副本"),
                        false,
                        false,
                        false,
                        move || match backend_dup.duplicate_extension(&id_dup) {
                            Ok(new_id) => {
                                refresh_dup();
                                settings_modal_id.set(Some(new_id));
                                inst_dup.set_info(t_owned("已创建扩展副本").to_string());
                            }
                            Err(err) => inst_dup.set_error(err),
                        },
                    )
                    .test_id("modal-duplicate-ext")
                }))
                .child((!ext.builtin).then(|| {
                    icon_button(
                        IconName::Trash,
                        t_owned("删除扩展"),
                        false,
                        true,
                        false,
                        move || delete_target.set(Some((id_del.clone(), name_del.clone()))),
                    )
                    .test_id(&format!("delete-{}", ext.id))
                }))
                .child(apple_switch(
                    true,
                    t_owned(&ext.name),
                    ext.enabled,
                    false,
                    move |next| on_toggle("extension", &id_toggle, next),
                )),
        );

    let ext_id_filter = ext.id.clone();
    let backend_filter = backend.clone();
    let on_change_filter = on_change.clone();

    let body = scroll().max_h(px(440.0)).child(
        view()
            .p_4()
            .gap_3()
            .child(super::options::render_options_panel(
                ext,
                backend,
                installer,
                picker_state,
                settings_modal_id,
                drafts,
                option_error,
                on_change,
            ))
            .child(render_app_filter_section(
                ext_id_filter,
                initial_app_filter,
                backend_filter,
                on_change_filter,
            )),
    );

    let footer = view()
        .flex_row()
        .items_center()
        .justify_end()
        .px_4()
        .py_3()
        .gap_2()
        .border_t_1()
        .border_color(move || theme().border)
        .child(
            choice(
                None,
                || t_owned("关闭"),
                false,
                false,
                move || {
                    settings_modal_id.set(None);
                    drafts.set(HashMap::new());
                    option_error.set(None);
                },
            )
            .test_id("settings-modal-close"),
        );

    view()
        .test_id("ext-settings-modal")
        .w(px(440.0))
        .max_w(relative(0.92))
        .rounded(px(12.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.12),
            rgb(0xFFFFFF).opacity(0.16),
        ))
        .bg(move || theme().popover)
        .shadow_2xl()
        .overflow_hidden()
        .child(header)
        .child(body)
        .child(footer)
}

fn normalize_proc_name(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

fn render_app_filter_section(
    ext_id: String,
    initial: Option<ExtensionAppFilterView>,
    backend: Rc<dyn AppBackend>,
    on_change: crate::ui::ChangeCallback,
) -> View {
    let init_has_saved = initial
        .as_ref()
        .is_some_and(|f| matches!(f.mode.as_str(), "only" | "exclude") && !f.apps.is_empty());
    let init_mode = initial
        .as_ref()
        .map(|f| f.mode.clone())
        .filter(|m| matches!(m.as_str(), "only" | "exclude"))
        .unwrap_or_else(|| "all".to_owned());
    let init_apps = initial.map(|f| f.apps).unwrap_or_default();

    let mode = signal(init_mode);
    let apps = signal(init_apps);
    let had_saved = signal(init_has_saved);
    let draft = signal(String::new());
    let pick_open = signal(false);
    let running_list = signal(Vec::<String>::new());

    let emit = {
        let ext_id = ext_id.clone();
        let on_change = on_change.clone();
        Rc::new(move |next_mode: String, next_apps: Vec<String>| {
            if let Ok(payload) = serde_json::to_string(&(ext_id.clone(), next_mode, next_apps)) {
                on_change("extAppFilter", &payload, true);
            }
        })
    };

    let add_app = {
        let emit = emit.clone();
        Rc::new(move |raw: &str| {
            let norm = normalize_proc_name(raw);
            if norm.is_empty() {
                return;
            }
            let cur_mode = mode.get_untracked();
            let mut next_apps = apps.get_untracked();
            if next_apps.iter().any(|a| a.eq_ignore_ascii_case(&norm)) {
                draft.set(String::new());
                return;
            }
            next_apps.push(norm);
            apps.set(next_apps.clone());
            had_saved.set(true);
            draft.set(String::new());
            emit(cur_mode, next_apps);
        })
    };

    let emit_mode = emit.clone();
    let add_app_enter = add_app.clone();
    let add_app_btn = add_app.clone();
    let add_app_pick = add_app;
    let backend_pick = backend;

    view()
        .pt_3()
        .border_t_1()
        .border_color(move || theme().border)
        .gap(px(8.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(|| t_owned("生效应用"))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_primary),
                )
                .child(dynamic(move || {
                    let _ = crate::i18n::language();
                    let emit_m = emit_mode.clone();
                    untracked(move || {
                        apple_segmented(
                            true,
                            Some(240.0),
                            vec![
                                SegmentedOption::new("all", t_owned("全部")),
                                SegmentedOption::new("only", t_owned("仅限以下")),
                                SegmentedOption::new("exclude", t_owned("排除以下")),
                            ],
                            move || SharedString::from(mode.get()),
                            || false,
                            move |next| {
                                let next_s = next.to_owned();
                                mode.set(next_s.clone());
                                if next_s == "all" {
                                    pick_open.set(false);
                                    apps.set(Vec::new());
                                    if had_saved.get_untracked() {
                                        had_saved.set(false);
                                        emit_m("all".to_owned(), Vec::new());
                                    }
                                } else {
                                    let cur_apps = apps.get_untracked();
                                    if !cur_apps.is_empty() {
                                        had_saved.set(true);
                                        emit_m(next_s, cur_apps);
                                    }
                                }
                            },
                        )
                    })
                })),
        )
        .child(when(
            move || mode.get() != "all",
            move || {
                let add_app_enter = add_app_enter.clone();
                let add_app_btn = add_app_btn.clone();
                let add_app_pick = add_app_pick.clone();
                let backend_toggle = backend_pick.clone();
                let emit_rm = emit.clone();

                let pick_btn = button()
                    .test_id("ext-app-filter-pick")
                    .h(px(30.0))
                    .px(px(10.0))
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(move || {
                        if pick_open.get() {
                            theme().primary
                        } else {
                            theme().border
                        }
                    })
                    .bg(move || {
                        if pick_open.get() {
                            theme().primary.opacity(0.10)
                        } else {
                            theme().card
                        }
                    })
                    .hover(|s| {
                        s.bg(move || {
                            if pick_open.get() {
                                theme().primary.opacity(0.16)
                            } else {
                                theme().muted
                            }
                        })
                    })
                    .active(|s| s.opacity(0.85))
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .accessibility_label(move || Some(t_owned("选择运行中")))
                    .on_press(move || {
                        let next = !pick_open.get_untracked();
                        if next {
                            running_list.set(backend_toggle.running_apps(false));
                        }
                        pick_open.set(next);
                    })
                    .child(icon(IconName::AppWindow, 13.0, 2.0, move || {
                        if pick_open.get() {
                            theme().primary
                        } else {
                            theme().foreground
                        }
                    }))
                    .child(
                        text(|| t_owned("选择运行中"))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                if pick_open.get() {
                                    theme().primary
                                } else {
                                    theme().foreground
                                }
                            }),
                    );

                let running_tray = when(
                    move || pick_open.get(),
                    move || {
                        let add_p = add_app_pick.clone();
                        view()
                            .p(px(8.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(move || theme().border)
                            .bg(AdaptiveColor::new(
                                rgb(0x000000).opacity(0.025),
                                rgb(0xFFFFFF).opacity(0.04),
                            ))
                            .gap(px(6.0))
                            .child(dynamic(move || {
                                let list = running_list.get();
                                let cur_apps = apps.get();
                                let add_p = add_p.clone();
                                let available: Vec<String> = list
                                    .into_iter()
                                    .filter(|p| {
                                        let norm = normalize_proc_name(p);
                                        !cur_apps.iter().any(|a| a.eq_ignore_ascii_case(&norm))
                                    })
                                    .collect();
                                if available.is_empty() {
                                    return text(|| t_owned("暂无运行中的可见应用"))
                                        .text_size(px(11.5))
                                        .text_color(text_muted)
                                        .into_element();
                                }
                                let mut row = view().flex_row().flex_wrap().gap(px(6.0));
                                for proc_name in available {
                                    let add_one = add_p.clone();
                                    let p_press = proc_name.clone();
                                    let p_lbl = proc_name.clone();
                                    let p_tid = format!("ext-app-pick-{proc_name}");
                                    row = row.child(
                                        button()
                                            .test_id(&p_tid)
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(3.0))
                                            .h(px(24.0))
                                            .px_2()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(move || theme().border)
                                            .bg(move || theme().card)
                                            .hover(|s| s.bg(move || theme().muted))
                                            .on_press(move || add_one(&p_press))
                                            .child(icon(IconName::Plus, 10.5, 2.2, text_muted))
                                            .child(
                                                text(p_lbl)
                                                    .text_size(px(11.0))
                                                    .font_family("monospace")
                                                    .text_color(text_primary),
                                            ),
                                    );
                                }
                                row.into_element()
                            }))
                    },
                );

                view()
                    .gap(px(8.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                input()
                                    .test_id("ext-app-filter-input")
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .h(px(30.0))
                                    .px_2p5()
                                    .rounded(px(7.0))
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .bg(move || theme().card)
                                    .text_size(px(12.0))
                                    .font_family("monospace")
                                    .text_color(move || theme().foreground)
                                    .placeholder_color(Hsla::from(rgb(0x8E8E93)))
                                    .placeholder(|| t_owned("例如 code.exe").to_string())
                                    .value(move || draft.get())
                                    .on_change(move |v: &str| draft.set(v.to_owned()))
                                    .on_submit(move |_: &str| {
                                        add_app_enter(&draft.get_untracked());
                                    }),
                            )
                            .child(
                                choice(
                                    None,
                                    || t_owned("添加"),
                                    false,
                                    false,
                                    move || add_app_btn(&draft.get_untracked()),
                                )
                                .test_id("ext-app-filter-add"),
                            )
                            .child(pick_btn),
                    )
                    .child(running_tray)
                    .child(when(
                        move || apps.with(Vec::is_empty),
                        || {
                            text(|| t_owned("添加至少一个应用后生效"))
                                .text_size(px(11.5))
                                .text_color(text_muted)
                        },
                    ))
                    .child(when(
                        move || !apps.with(Vec::is_empty),
                        move || {
                            let emit_chip = emit_rm.clone();
                            view().flex_row().flex_wrap().gap(px(6.0)).child(each(
                                move || apps.get(),
                                |a: &String| a.clone(),
                                move |app_sig, _idx| {
                                    let emit_one = emit_chip.clone();
                                    let chip_id =
                                        format!("ext-app-chip-{}", app_sig.get_untracked());
                                    button()
                                        .test_id(&chip_id)
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(4.0))
                                        .h(px(24.0))
                                        .px_2()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .bg(move || theme().card)
                                        .hover(|s| s.bg(move || theme().muted))
                                        .on_press(move || {
                                            let rm = app_sig.get_untracked();
                                            let mut next_apps = apps.get_untracked();
                                            next_apps.retain(|a| a != &rm);
                                            let still_has = !next_apps.is_empty();
                                            apps.set(next_apps.clone());
                                            had_saved.set(still_has);
                                            emit_one(mode.get_untracked(), next_apps);
                                        })
                                        .child(
                                            text(move || SharedString::from(app_sig.get()))
                                                .text_size(px(11.0))
                                                .font_family("monospace")
                                                .text_color(text_primary),
                                        )
                                        .child(icon(IconName::X, 11.0, 2.0, text_muted))
                                },
                            ))
                        },
                    ))
            },
        ))
}

fn render_source_viewer_card(
    src: ExtensionSourceView,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    source_view: Signal<Option<ExtensionSourceView>>,
    active_source_file: Signal<Option<String>>,
    on_change: crate::ui::ChangeCallback,
) -> View {
    let files = src.files.clone();
    let initial_idx = active_source_file
        .get_untracked()
        .and_then(|name| files.iter().position(|f| f.name == name))
        .unwrap_or(0);
    let active_idx = signal(initial_idx);
    let file_contents: Vec<SharedString> = files
        .iter()
        .map(|f| SharedString::from(f.content.clone()))
        .collect();
    let snippet_opt = src.snippet.clone();
    let ext_id_reload = src.id.clone();
    let ext_id_dir = src.id.clone();
    let backend_reload = backend.clone();
    let inst_reload = installer.clone();
    let backend_dir = backend.clone();
    let inst_dir = installer.clone();
    let backend_cp = backend.clone();
    let inst_cp = installer.clone();
    let files_cp = files.clone();
    let backend_snip = backend;
    let inst_snip = installer;

    let mut tabs_row = view().flex_row().flex_wrap().gap_1();
    for (idx, f) in files.iter().enumerate() {
        let fname = f.name.clone();
        let fname_sel = fname.clone();
        tabs_row = tabs_row.child(
            choice(None, SharedString::from(fname), false, false, move || {
                active_idx.set(idx);
                active_source_file.set(Some(fname_sel.clone()));
            })
            .test_id(&format!("source-tab-{idx}"))
            .style_when(
                move || active_idx.get() == idx,
                |s| s.border_color(move || theme().primary),
            ),
        );
    }

    view()
        .test_id("ext-source-viewer")
        .w(px(640.0))
        .max_w(relative(0.94))
        .rounded(px(12.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.12),
            rgb(0xFFFFFF).opacity(0.16),
        ))
        .bg(move || theme().popover)
        .shadow_2xl()
        .overflow_hidden()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(move || theme().border)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            choice(
                                Some(IconName::ChevronLeft),
                                || t_owned("返回"),
                                false,
                                false,
                                move || {
                                    active_source_file.set(None);
                                    source_view.set(None);
                                },
                            )
                            .test_id("source-back-btn"),
                        )
                        .child(icon(IconName::Code, 15.0, 2.0, text_primary))
                        .child(
                            text(SharedString::from(format!(
                                "{} · {}",
                                t_owned("查看源码"),
                                t_owned(&src.name)
                            )))
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary)
                            .number_of_lines(1),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(
                            icon_button(
                                IconName::RotateCcw,
                                || t_owned("重新加载"),
                                false,
                                false,
                                false,
                                move || {
                                    on_change("refresh", "", true);
                                    match backend_reload.extension_source(&ext_id_reload) {
                                        Ok(fresh) => {
                                            source_view.set(Some(fresh));
                                            inst_reload.set_info(t_owned("已重新加载").to_string());
                                        }
                                        Err(err) => inst_reload.set_error(err),
                                    }
                                },
                            )
                            .test_id("source-reload-btn"),
                        )
                        .child(
                            choice(
                                Some(IconName::Folder),
                                || t_owned("打开目录"),
                                false,
                                false,
                                move || {
                                    if let Err(err) = backend_dir.open_extension_folder(&ext_id_dir)
                                    {
                                        inst_dir.set_error(err);
                                    }
                                },
                            )
                            .test_id("source-open-dir-btn"),
                        ),
                ),
        )
        .child(
            view().p_4().gap_3().child(tabs_row).child(
                scroll()
                    .max_h(px(420.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(AdaptiveColor::new(rgb(0xF6F6F8), rgb(0x161618)))
                    .p_3()
                    .child(
                        text(move || {
                            let i = active_idx.get();
                            file_contents.get(i).cloned().unwrap_or_default()
                        })
                        .test_id("source-code-text")
                        .font_family("monospace")
                        .text_size(px(12.0))
                        .text_color(text_primary),
                    ),
            ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(move || theme().border)
                .child(
                    text(|| t_owned("外部编辑后点击右上角刷新即可生效"))
                        .text_size(px(11.0))
                        .text_color(text_muted)
                        .number_of_lines(1),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .flex_shrink_0()
                        .child(snippet_opt.map(|snip| {
                            choice(
                                Some(IconName::Copy),
                                || t_owned("复制为 Snippet"),
                                false,
                                false,
                                move || {
                                    if backend_snip.copy_text(&snip) {
                                        inst_snip.set_info(t_owned("已复制").to_string());
                                    }
                                },
                            )
                        }))
                        .child(choice(
                            Some(IconName::Copy),
                            || t_owned("复制源码"),
                            true,
                            false,
                            move || {
                                let i = active_idx.get_untracked();
                                if let Some(f) = files_cp.get(i)
                                    && backend_cp.copy_text(&f.content)
                                {
                                    inst_cp.set_info(t_owned("已复制").to_string());
                                }
                            },
                        )),
                ),
        )
}

fn render_folder_modal_card(
    folder: ExtensionItem,
    picker_state: IconPickerState,
    settings_modal_id: Signal<Option<String>>,
    drafts: Signal<HashMap<String, String>>,
    option_error: Signal<Option<String>>,
    on_change: crate::ui::ChangeCallback,
) -> View {
    let folder_id = folder.id.clone();
    let folder_name = folder.name.clone();
    let item_count = folder.folder_items.len();

    let picker_tgt = IconPickerTarget {
        id: folder.id.clone(),
        title: folder.name.clone(),
        icon: folder.icon.clone().or_else(|| Some("folder".into())),
        custom_icon: folder.custom_icon.clone(),
        default_icon: Some("folder".into()),
    };

    let id_del = folder_id.clone();
    let on_del = on_change.clone();
    let count_lbl = if english() {
        format!(
            "{item_count} item{}",
            if item_count == 1 { "" } else { "s" }
        )
    } else {
        format!("{item_count} 项")
    };

    let header = view()
        .flex_row()
        .items_center()
        .px_4()
        .py_3()
        .gap(px(10.0))
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            button()
                .test_id("modal-icon-btn")
                .accessibility_label(move || Some(t_owned("更换图标")))
                .tooltip(button_tooltip(t_owned("更换图标")))
                .w(px(32.0))
                .h(px(32.0))
                .flex_shrink_0()
                .rounded(px(8.0))
                .border_1()
                .border_color(move || theme().primary.opacity(0.25))
                .bg(move || theme().primary.opacity(0.10))
                .hover(|s| s.border_color(move || theme().primary.opacity(0.5)))
                .items_center()
                .justify_center()
                .on_press(move || picker_state.open(picker_tgt.clone()))
                .child(extension_glyph(&folder, true, 18.0)),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(2.0))
                .child(
                    text(folder_name.clone())
                        .text_size(px(14.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_primary)
                        .number_of_lines(1),
                )
                .child(
                    text(format!("{} · {count_lbl}", tr("文件夹", "Folder")))
                        .text_size(px(11.0))
                        .text_color(text_muted),
                ),
        )
        .child(
            icon_button(
                IconName::Trash,
                SharedString::from(tr("删除文件夹", "Delete folder")),
                false,
                true,
                false,
                move || {
                    settings_modal_id.set(None);
                    on_del("folderDelete", &id_del, false);
                },
            )
            .test_id(&format!("delete-{folder_id}")),
        );

    let draft_name = signal(folder_name);
    let fid_ren = folder_id.clone();
    let on_ren = on_change;

    let body_inner = view().p_4().child(
        view()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                input()
                    .test_id(&format!("folder-name-{folder_id}"))
                    .flex_1()
                    .min_w(px(0.0))
                    .h(px(30.0))
                    .rounded_md()
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().card)
                    .px(px(10.0))
                    .text_size(px(12.5))
                    .text_color(move || theme().foreground)
                    .placeholder(tr("文件夹名称", "Folder name"))
                    .value(move || draft_name.get())
                    .on_change(move |v: &str| draft_name.set(v.to_owned())),
            )
            .child(choice(
                None,
                || SharedString::from(tr("保存名称", "Save name")),
                false,
                false,
                move || {
                    let val = draft_name.get_untracked();
                    if let Ok(payload) = serde_json::to_string(&(fid_ren.clone(), val)) {
                        on_ren("folderRename", &payload, true);
                    }
                },
            )),
    );

    let footer = view()
        .flex_row()
        .items_center()
        .justify_end()
        .px_4()
        .py_3()
        .gap_2()
        .border_t_1()
        .border_color(move || theme().border)
        .child(
            choice(
                None,
                || t_owned("关闭"),
                false,
                false,
                move || {
                    settings_modal_id.set(None);
                    drafts.set(HashMap::new());
                    option_error.set(None);
                },
            )
            .test_id("settings-modal-close"),
        );

    view()
        .test_id("ext-settings-modal")
        .w(px(380.0))
        .max_w(relative(0.92))
        .rounded(px(12.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.12),
            rgb(0xFFFFFF).opacity(0.16),
        ))
        .bg(move || theme().popover)
        .shadow_2xl()
        .overflow_hidden()
        .child(header)
        .child(body_inner)
        .child(footer)
}
