//! Extension Center page.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use nsh_base::{PopoverEvent, button, popover, theme};
use nsh_core::{element::input, prelude::*};

use crate::{
    backend::{AppBackend, ExtensionItem},
    i18n::{english, t_owned, tr},
    ui::{
        action_bar::custom_text_caption,
        controls::{
            SegmentedOption, apple_segmented, button_tooltip, choice, modal_dialog,
            style_toolbar_button, toolbar_icon_button,
        },
        icon_picker::{IconPickerState, icon_picker_dialog},
        icons::{IconName, icon, resolve_icon_name, svg_icon, valid_inline_svg},
        installer::{InstallerController, format_bilingual_error},
        surface::{style_card_surface, text_muted, text_primary},
    },
};

mod list_option;
mod options;
mod row;
mod settings_modal;
mod store;
mod store_sources_modal;

use row::{RowCtx, render_extension_row};
use settings_modal::extension_settings_modal;
use store::{StoreViewParams, StoreViewState, store_view};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ExtensionsViewTab {
    #[default]
    Installed,
    Store,
}

impl ExtensionsViewTab {
    fn as_str(self) -> &'static str {
        match self {
            Self::Installed => "installed",
            Self::Store => "store",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "store" => Self::Store,
            _ => Self::Installed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TreeDropTarget {
    Before(usize),
    Into(String),
    After(usize),
}

#[derive(Clone)]
pub(super) struct DragTreeState {
    dragging_id: Signal<Option<String>>,
    drop_target: Signal<Option<TreeDropTarget>>,
    drop_into_folder: Memo<Option<String>>,
}

impl DragTreeState {
    fn new() -> Self {
        let drop_target = signal(None::<TreeDropTarget>);
        let drop_into_folder = computed(move || match drop_target.get() {
            Some(TreeDropTarget::Into(fid)) => Some(fid),
            _ => None,
        });
        Self {
            dragging_id: signal(None),
            drop_target,
            drop_into_folder,
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct TreeRow {
    pub(super) item: Rc<ExtensionItem>,
    pub(super) depth: usize,
    pub(super) collapsed: bool,
}

fn flatten_roots<'a>(
    by_id: &HashMap<String, Rc<ExtensionItem>>,
    roots: impl IntoIterator<Item = &'a Rc<ExtensionItem>>,
    collapsed: &HashSet<String>,
) -> Vec<TreeRow> {
    fn push_subtree(
        by_id: &HashMap<String, Rc<ExtensionItem>>,
        item: &Rc<ExtensionItem>,
        depth: usize,
        collapsed: &HashSet<String>,
        visiting: &mut HashSet<String>,
        out: &mut Vec<TreeRow>,
    ) {
        if depth > 4 || !visiting.insert(item.id.clone()) {
            return;
        }
        let is_collapsed = item.folder && collapsed.contains(&item.id);
        out.push(TreeRow {
            item: Rc::clone(item),
            depth,
            collapsed: is_collapsed,
        });
        if item.folder && !is_collapsed {
            for cid in &item.folder_items {
                if let Some(child) = by_id.get(cid.as_str()) {
                    push_subtree(by_id, child, depth + 1, collapsed, visiting, out);
                }
            }
        }
        visiting.remove(&item.id);
    }

    let mut out = Vec::with_capacity(by_id.len());
    let mut visiting = HashSet::new();
    for item in roots {
        push_subtree(by_id, item, 0, collapsed, &mut visiting, &mut out);
    }
    out
}

pub(super) fn render_icon_glyph(
    raw_icon: &str,
    active: bool,
    size: f32,
    fallback_icon: IconName,
) -> AnyElement {
    let tone = move || {
        if active {
            theme().foreground
        } else {
            theme().muted_foreground
        }
    };

    if let Some(svg_raw) = valid_inline_svg(Some(raw_icon)) {
        return svg_icon(svg_raw.to_owned(), size, tone).into_element();
    }
    if let Some((prefix, name)) = crate::backend::iconify::parse_iconify_id(Some(raw_icon)) {
        if let Some(svg_raw) = crate::backend::iconify::get_cached_svg(&prefix, &name) {
            return svg_icon(svg_raw, size, tone).into_element();
        }
        crate::backend::iconify::prefetch_iconify_icon(&prefix, &name);
        let fallback = resolve_icon_name(Some(raw_icon)).unwrap_or(fallback_icon);
        return dynamic(move || {
            let _ = crate::backend::iconify::icon_cache_revision();
            if let Some(svg_raw) = crate::backend::iconify::get_cached_svg(&prefix, &name) {
                svg_icon(svg_raw, size, tone).into_element()
            } else {
                icon(fallback, size, 2.0, tone).into_element()
            }
        })
        .into_element();
    }
    if let Some(cap) = custom_text_caption(Some(raw_icon)) {
        let txt = SharedString::from(cap);
        return text(txt)
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tone)
            .number_of_lines(1)
            .into_element();
    }
    if let Some(icon_name) = resolve_icon_name(Some(raw_icon)) {
        return icon(icon_name, size, 2.0, tone).into_element();
    }
    let lower = raw_icon.trim().to_ascii_lowercase();
    if lower == "upper" || lower == "lower" {
        return text(if lower == "upper" { "AB" } else { "ab" })
            .text_size(px(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tone)
            .into_element();
    }
    if lower == "text" || lower == "none" {
        return text("Aa")
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tone)
            .into_element();
    }
    icon(fallback_icon, size, 2.0, tone).into_element()
}

pub fn extension_glyph(ext: &ExtensionItem, active: bool, size: f32) -> AnyElement {
    let fallback_name = if ext.id == "mioclip.open-link" {
        "link"
    } else if let Some(rest) = ext.id.strip_prefix("mioclip.") {
        rest
    } else {
        ext.id.as_str()
    };
    let raw_icon = ext
        .icon
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback_name);
    let fallback_icon = if ext.separator {
        IconName::MoreHorizontal
    } else if ext.folder {
        IconName::Folder
    } else {
        IconName::Code
    };
    render_icon_glyph(raw_icon, active, size, fallback_icon)
}

pub fn extension_source_badge(ext: &ExtensionItem) -> impl IntoElement {
    let is_builtin = ext.builtin;
    let is_cloud = !is_builtin && ext.online;
    let badge_icon = if is_builtin {
        IconName::Package
    } else if is_cloud {
        IconName::Cloud
    } else {
        IconName::Folder
    };
    let label_key = if is_builtin {
        "内置"
    } else if is_cloud {
        "云端"
    } else {
        "本地"
    };
    let a11y_key = if is_builtin {
        "内置扩展"
    } else if is_cloud {
        "云端扩展"
    } else {
        "本地扩展"
    };

    view()
        .accessible(true)
        .label(move || t_owned(a11y_key))
        .flex_row()
        .items_center()
        .gap_1()
        .px(px(6.0))
        .h(px(18.0))
        .rounded_full()
        .flex_shrink_0()
        .bg(move || {
            if is_cloud {
                theme().primary.opacity(0.10)
            } else if is_builtin {
                AdaptiveColor::new(rgb(0x000000).opacity(0.045), rgb(0xFFFFFF).opacity(0.075))
            } else {
                AdaptiveColor::new(rgb(0x000000).opacity(0.055), rgb(0xFFFFFF).opacity(0.09))
            }
        })
        .child(icon(badge_icon, 10.5, 2.1, move || {
            if is_cloud {
                theme().primary
            } else {
                theme().muted_foreground
            }
        }))
        .child(
            text(move || t_owned(label_key))
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if is_cloud {
                        theme().primary
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

#[derive(Clone)]
pub struct ExtensionListParams<F> {
    pub backend: Rc<dyn AppBackend>,
    pub installer: InstallerController,
    pub on_change: crate::ui::ChangeCallback,
    pub on_refresh_snapshot: Rc<dyn Fn()>,
    pub get_extensions: F,
    pub get_store_sources: Rc<dyn Fn() -> Vec<mioclip_runtime::settings::StoreSourceConfig>>,
    pub open_settings_id: Signal<Option<String>>,
    pub ext_update_count: Rc<dyn Fn() -> usize>,
    pub on_dismiss_ext_updates: Rc<dyn Fn()>,
}

pub fn extensions_page<F>(params: ExtensionListParams<F>) -> impl IntoElement
where
    F: Fn() -> Vec<ExtensionItem> + Clone + 'static,
{
    let active_tab = signal(ExtensionsViewTab::Installed);
    let store_state = StoreViewState::new();
    let backend_store_tab = params.backend.clone();
    let backend_store_open = params.backend.clone();
    let backend_store_view = params.backend.clone();
    let inst_store_view = params.installer.clone();
    let refresh_store_view = params.on_refresh_snapshot.clone();
    let store_sources_view = params.get_store_sources.clone();

    let search = signal(String::new());
    let debounced_search = signal(String::new());
    let search_gen: Stored<u64> = stored(0);
    let search_owner = Owner::current();
    let set_search_immediate_clear = move || {
        search.set(String::new());
        let _ = search_gen.try_with(|g| *g = g.wrapping_add(1));
        debounced_search.set(String::new());
    };
    let settings_modal_id = params.open_settings_id;
    let collapsed_folders = signal(HashSet::<String>::new());
    let disabled_collapsed = signal(false);
    let add_menu_open = signal(false);
    let selected_id = signal(None::<String>);
    let reveal_id = signal(None::<String>);
    let drafts = signal(HashMap::<String, String>::new());
    let option_error = signal(None::<String>);
    let delete_target = signal(None::<(String, String)>);
    let deleting = signal(false);
    let delete_error = signal(None::<String>);
    let drag_state = DragTreeState::new();
    let picker_state = IconPickerState::new();

    let get_exts_memo = params.get_extensions.clone();
    let extensions_rc: Memo<Rc<Vec<Rc<ExtensionItem>>>> =
        computed(move || Rc::new(get_exts_memo().into_iter().map(Rc::new).collect()));
    let ext_by_id: Memo<Rc<HashMap<String, Rc<ExtensionItem>>>> = computed(move || {
        extensions_rc.with(|all| Rc::new(all.iter().map(|e| (e.id.clone(), e.clone())).collect()))
    });

    let on_change_picker = params.on_change.clone();
    let picker_modal = icon_picker_dialog(picker_state, move |ext_id, value| {
        if let Ok(payload) = serde_json::to_string(&(ext_id, value)) {
            on_change_picker("icon", &payload, true);
        }
    });

    let backend_del = params.backend.clone();
    let refresh_del = params.on_refresh_snapshot.clone();
    let inst_del = params.installer.clone();
    let delete_modal = modal_dialog(
        move || delete_target.get().is_some(),
        move || {
            if !deleting.get_untracked() {
                delete_target.set(None);
                delete_error.set(None);
            }
        },
        move || {
            let Some((del_id, del_name)) = delete_target.get() else {
                return view().into_element();
            };
            let del_name_hdr = del_name.clone();
            let b = backend_del.clone();
            let r = refresh_del.clone();
            let inst = inst_del.clone();
            view()
                .w(px(400.0))
                .max_w(relative(0.92))
                .rounded(px(16.0))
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
                        .gap_1()
                        .child(
                            text(move || {
                                SharedString::from(if english() {
                                    format!("Delete \"{}\"?", t_owned(&del_name_hdr))
                                } else {
                                    format!("删除「{}」？", t_owned(&del_name_hdr))
                                })
                            })
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text_primary),
                        )
                        .child(
                            text(del_id.clone())
                                .text_size(px(11.5))
                                .font_family("monospace")
                                .text_color(text_muted)
                                .number_of_lines(1),
                        ),
                )
                .child(
                    text(|| t_owned("将移除该扩展的本地文件及全部个人配置，此操作无法撤销。"))
                        .text_size(px(13.0))
                        .text_color(text_muted),
                )
                .child(when(
                    move || delete_error.get().is_some(),
                    move || {
                        text(move || SharedString::from(delete_error.get().unwrap_or_default()))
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
                            || t_owned("取消"),
                            false,
                            move || deleting.get(),
                            move || {
                                delete_target.set(None);
                                delete_error.set(None);
                            },
                        ))
                        .child(
                            button()
                                .accessibility_label(move || Some(t_owned("确认删除")))
                                .h(px(30.0))
                                .px_3()
                                .rounded(px(8.0))
                                .items_center()
                                .justify_center()
                                .bg(AdaptiveColor::rgb(0xFF3B30, 0xFF453A))
                                .hover(|s| s.opacity(0.90))
                                .active(|s| s.opacity(0.80))
                                .disabled(move || deleting.get())
                                .disabled_style(|s| s.opacity(0.45))
                                .on_press(move || {
                                    deleting.set(true);
                                    delete_error.set(None);
                                    let b = b.clone();
                                    let r = r.clone();
                                    let inst = inst.clone();
                                    let inst_task = inst.clone();
                                    let id = del_id.clone();
                                    let name = del_name.clone();
                                    inst_task.spawn_shell_task(async move {
                                        let id_cmp = id.clone();
                                        let res = b.uninstall_extension(id).await;
                                        let _ = deleting.try_set(false);
                                        match res {
                                            Ok(()) => {
                                                let _ = delete_target.try_set(None);
                                                let _ = delete_error.try_set(None);
                                                if untracked(|| settings_modal_id.try_get())
                                                    .flatten()
                                                    .as_deref()
                                                    == Some(id_cmp.as_str())
                                                {
                                                    let _ = settings_modal_id.try_set(None);
                                                    let _ = drafts.try_set(HashMap::new());
                                                }
                                                inst.set_info(format!(
                                                    "{} {name}",
                                                    tr("已删除", "Deleted")
                                                ));
                                                r();
                                            }
                                            Err(err) => {
                                                let _ = delete_error
                                                    .try_set(Some(format_bilingual_error(&err)));
                                            }
                                        }
                                    });
                                })
                                .child(
                                    text(move || {
                                        if deleting.get() {
                                            t_owned("正在删除…")
                                        } else {
                                            t_owned("确认删除")
                                        }
                                    })
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(|| AdaptiveColor::from(rgb(0xFFFFFF))),
                                ),
                        ),
                )
                .into_element()
        },
    );

    let has_online = computed(move || {
        extensions_rc.with(|all| all.iter().any(|e| !e.builtin && !e.separator && e.online))
    });

    let inst_bar = params.installer.clone();
    let inst_update_all = params.installer.clone();
    let inst_update_busy = params.installer.clone();
    let inst_banner = params.installer.clone();
    let backend_store_banner = params.backend.clone();
    let ext_upd_show = params.ext_update_count.clone();
    let ext_upd_txt = params.ext_update_count.clone();
    let on_dismiss_upd = params.on_dismiss_ext_updates.clone();
    let on_change_sep = params.on_change.clone();
    let on_change_folder = params.on_change.clone();
    let on_change_reload = params.on_change.clone();
    let backend_folder = params.backend.clone();

    let make_toolbar = move || {
        let on_change_sep = on_change_sep.clone();
        let on_change_folder = on_change_folder.clone();
        let on_change_reload = on_change_reload.clone();
        let backend_folder = backend_folder.clone();
        let inst_bar = inst_bar.clone();
        let inst_update_all = inst_update_all.clone();
        let inst_update_busy = inst_update_busy.clone();
        let inst_banner = inst_banner.clone();
        let backend_store_banner = backend_store_banner.clone();
        let ext_upd_show = ext_upd_show.clone();
        let ext_upd_txt = ext_upd_txt.clone();
        let on_dismiss_upd = on_dismiss_upd.clone();
        let backend_store_open = backend_store_open.clone();

        let add_menu = popover()
            .open(move || Some(add_menu_open.get()))
            .on_open_change(move |ev: &PopoverEvent| {
                if let PopoverEvent::OpenChange(next, _) = ev {
                    add_menu_open.set(*next);
                }
            })
            .placement(Placement::Bottom)
            .align(Align::Start)
            .offset(px(5.0))
            .popup_style(|s| {
                s.rounded(px(8.0))
                    .p(px(4.0))
                    .border_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().popover)
                    .shadow_lg()
            })
            .trigger(
                style_toolbar_button(button())
                    .test_id("ext-add-menu")
                    .flex_row()
                    .gap(px(2.0))
                    .px_2()
                    .accessibility_label(move || Some(SharedString::from(tr("新建", "New"))))
                    .tooltip(button_tooltip(move || {
                        SharedString::from(tr("新建", "New"))
                    }))
                    .child(icon(IconName::Plus, 15.0, 2.0, move || theme().foreground))
                    .child(icon(IconName::ChevronDown, 11.0, 1.8, move || {
                        theme().muted_foreground
                    })),
            )
            .child(
                view()
                    .gap(px(4.0))
                    .child(
                        choice(
                            Some(IconName::FolderPlus),
                            move || SharedString::from(tr("新建文件夹", "New folder")),
                            false,
                            false,
                            move || {
                                add_menu_open.set(false);
                                let (before_ids, anchor) =
                                    extensions_rc.with_untracked(|before_list| {
                                        let ids: HashSet<String> = before_list
                                            .iter()
                                            .filter(|e| e.folder)
                                            .map(|e| e.id.clone())
                                            .collect();
                                        let anc = selected_id.get_untracked().filter(|sid| {
                                            before_list.iter().any(|e| {
                                                &e.id == sid
                                                    && (e.separator
                                                        || (e.enabled && e.error.is_none()))
                                            })
                                        });
                                        (ids, anc)
                                    });
                                let payload = anchor
                                    .map(|a| serde_json::json!({ "after": a }).to_string())
                                    .unwrap_or_default();
                                on_change_folder("folderCreate", &payload, true);
                                set_search_immediate_clear();
                                if let Some(new_id) = extensions_rc.with_untracked(|after| {
                                    after
                                        .iter()
                                        .find(|e| e.folder && !before_ids.contains(&e.id))
                                        .map(|e| e.id.clone())
                                }) {
                                    selected_id.set(Some(new_id.clone()));
                                    reveal_id.set(Some(new_id));
                                }
                            },
                        )
                        .test_id("ext-new-folder-btn"),
                    )
                    .child(
                        choice(
                            Some(IconName::SeparatorVertical),
                            move || SharedString::from(tr("新建分隔符", "New divider")),
                            false,
                            false,
                            move || {
                                add_menu_open.set(false);
                                let (before_ids, anchor) =
                                    extensions_rc.with_untracked(|before_list| {
                                        let ids: HashSet<String> = before_list
                                            .iter()
                                            .filter(|e| e.separator)
                                            .map(|e| e.id.clone())
                                            .collect();
                                        let anc = selected_id.get_untracked().filter(|sid| {
                                            before_list.iter().any(|e| {
                                                &e.id == sid
                                                    && (e.separator
                                                        || (e.enabled && e.error.is_none()))
                                            })
                                        });
                                        (ids, anc)
                                    });
                                on_change_sep("separator", anchor.as_deref().unwrap_or(""), true);
                                set_search_immediate_clear();
                                if let Some(new_id) = extensions_rc.with_untracked(|after| {
                                    after
                                        .iter()
                                        .find(|e| e.separator && !before_ids.contains(&e.id))
                                        .map(|e| e.id.clone())
                                }) {
                                    selected_id.set(Some(new_id.clone()));
                                    reveal_id.set(Some(new_id));
                                }
                            },
                        )
                        .test_id("ext-new-separator-btn"),
                    ),
            );

        view()
            .gap(px(12.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(add_menu)
                    .child(toolbar_icon_button(
                        IconName::Folder,
                        move || SharedString::from(tr("打开扩展目录", "Open folder")),
                        false,
                        move || {
                            backend_folder.open_folder();
                        },
                    ))
                    .child(toolbar_icon_button(
                        IconName::CloudDownload,
                        move || t_owned("更新所有云端扩展"),
                        move || !has_online.get() || inst_update_busy.is_busy(),
                        move || inst_update_all.prepare_update_all(),
                    ))
                    .child(toolbar_icon_button(
                        IconName::RotateCcw,
                        move || t_owned("重新加载本地扩展"),
                        false,
                        move || on_change_reload("refresh", "", true),
                    ))
                    .child(view().flex_1())
                    .child(inst_bar.add_popover(false))
                    .child(
                        button()
                            .test_id("ext-open-store-btn")
                            .h(px(32.0))
                            .px_3()
                            .rounded(px(8.0))
                            .bg(move || theme().primary)
                            .hover(|s| s.opacity(0.90))
                            .active(|s| s.opacity(0.80))
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .accessibility_label(move || {
                                Some(SharedString::from(tr("获取扩展", "Get extensions")))
                            })
                            .on_press(move || {
                                active_tab.set(ExtensionsViewTab::Store);
                                store_state.ensure_loaded(&backend_store_open);
                            })
                            .child(icon(IconName::Layers, 14.0, 2.0, move || {
                                theme().primary_foreground
                            }))
                            .child(
                                text(|| SharedString::from(tr("获取扩展", "Get extensions")))
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().primary_foreground),
                            ),
                    ),
            )
            .child(when(move || ext_upd_show() > 0, {
                let ext_upd_txt = ext_upd_txt.clone();
                let inst_btn = inst_banner.clone();
                let b_store = backend_store_banner.clone();
                let dismiss = on_dismiss_upd.clone();
                move || {
                    let ext_upd_label = ext_upd_txt.clone();
                    let inst_btn_press = inst_btn.clone();
                    let b_store_press = b_store.clone();
                    let dismiss_press = dismiss.clone();
                    view()
                        .test_id("ext-update-banner")
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(move || theme().primary.opacity(0.28))
                        .bg(move || theme().primary.opacity(0.08))
                        .child(
                            view()
                                .flex_row()
                                .flex_1()
                                .min_w(px(0.0))
                                .items_center()
                                .gap_2()
                                .child(icon(IconName::CloudDownload, 14.0, 1.9, move || {
                                    theme().primary
                                }))
                                .child(
                                    text(move || {
                                        let n = ext_upd_label();
                                        if crate::i18n::english() {
                                            let noun = if n == 1 { "update" } else { "updates" };
                                            SharedString::from(format!(
                                                "{n} extension {noun} available"
                                            ))
                                        } else {
                                            SharedString::from(format!("发现 {n} 个扩展有新版本"))
                                        }
                                    })
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_primary),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .child(
                                    choice(
                                        None,
                                        move || {
                                            if has_online.get() {
                                                t_owned("更新全部")
                                            } else {
                                                t_owned("前往商店")
                                            }
                                        },
                                        true,
                                        false,
                                        move || {
                                            if has_online.get_untracked() {
                                                inst_btn_press.prepare_update_all();
                                            } else {
                                                active_tab.set(ExtensionsViewTab::Store);
                                                store_state.ensure_loaded(&b_store_press);
                                            }
                                        },
                                    )
                                    .test_id("ext-update-banner-btn"),
                                )
                                .child(
                                    crate::ui::controls::icon_button(
                                        IconName::X,
                                        || t_owned("忽略提示"),
                                        false,
                                        false,
                                        false,
                                        move || dismiss_press(),
                                    )
                                    .test_id("ext-update-banner-dismiss"),
                                ),
                        )
                }
            }))
            .child(
                view().flex_row().child(
                    input()
                        .test_id("ext-search")
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(36.0))
                        .rounded_md()
                        .border_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().card)
                        .px_3()
                        .text_size(px(13.0))
                        .text_color(move || theme().foreground)
                        .placeholder_color(Hsla::from(rgb(0x8E8E93)))
                        .placeholder(|| t_owned("搜索名称或扩展 ID").to_string())
                        .value(move || search.get())
                        .on_change(move |v: &str| {
                            let next = v.to_owned();
                            search.set(next.clone());
                            let seq = search_gen
                                .try_with(|g| {
                                    *g = g.wrapping_add(1);
                                    *g
                                })
                                .unwrap_or(0);
                            if next.trim().is_empty() {
                                debounced_search.set(String::new());
                            } else {
                                search_owner.run(|| {
                                    spawn(async move {
                                        timer(Duration::from_millis(50)).await;
                                        let still_current =
                                            search_gen.try_with(|g| *g == seq).unwrap_or(false);
                                        if still_current {
                                            let _ = debounced_search.try_set(next);
                                        }
                                    });
                                });
                            }
                        }),
                ),
            )
    };

    let backend_modal = params.backend.clone();
    let inst_modal = params.installer.clone();
    let on_change_rows = params.on_change.clone();
    let on_change_modal = params.on_change.clone();
    let inst_drag_enter = params.installer.clone();
    let inst_drag_leave = params.installer.clone();
    let inst_drop = params.installer.clone();

    let inst_hover = params.installer.clone();

    let settings_modal = extension_settings_modal(
        ext_by_id,
        backend_modal,
        inst_modal,
        params.on_refresh_snapshot.clone(),
        picker_state,
        settings_modal_id,
        drafts,
        option_error,
        delete_target,
        on_change_modal,
    );

    let searching: Memo<bool> = computed(move || debounced_search.with(|s| !s.trim().is_empty()));
    let search_rows: Memo<Rc<Vec<TreeRow>>> = computed(move || {
        if !searching.get() {
            return Rc::new(Vec::new());
        }
        let q = debounced_search.with(|s| s.trim().to_ascii_lowercase());
        let _ = crate::i18n::language();
        extensions_rc.with(|all| {
            let rows = all
                .iter()
                .filter(|item| {
                    !item.separator
                        && (t_owned(&item.name).to_ascii_lowercase().contains(&q)
                            || item.name.to_ascii_lowercase().contains(&q)
                            || item.id.to_ascii_lowercase().contains(&q)
                            || item
                                .description
                                .as_deref()
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .contains(&q))
                })
                .map(|item| TreeRow {
                    item: Rc::clone(item),
                    depth: 0,
                    collapsed: false,
                })
                .collect();
            Rc::new(rows)
        })
    });
    let enabled_rows: Memo<Rc<Vec<TreeRow>>> = computed(move || {
        if searching.get() {
            return Rc::new(Vec::new());
        }
        let collapsed = collapsed_folders.get();
        extensions_rc.with(|all| {
            ext_by_id.with(|by_id| {
                let active_roots = all.iter().filter(|item| {
                    item.parent_folder.is_none()
                        && (item.separator || (item.enabled && item.error.is_none()))
                });
                Rc::new(flatten_roots(by_id, active_roots, &collapsed))
            })
        })
    });
    let disabled_rows: Memo<Rc<Vec<TreeRow>>> = computed(move || {
        if searching.get() || disabled_collapsed.get() {
            return Rc::new(Vec::new());
        }
        let collapsed = collapsed_folders.get();
        extensions_rc.with(|all| {
            ext_by_id.with(|by_id| {
                let inactive_roots = all.iter().filter(|item| {
                    item.parent_folder.is_none()
                        && !item.separator
                        && (!item.enabled || item.error.is_some())
                });
                Rc::new(flatten_roots(by_id, inactive_roots, &collapsed))
            })
        })
    });
    let active_count: Memo<usize> = computed(move || {
        extensions_rc.with(|all| {
            all.iter()
                .filter(|e| !e.separator && !e.folder && e.enabled && e.error.is_none())
                .count()
        })
    });
    let inactive_count: Memo<usize> = computed(move || {
        extensions_rc.with(|all| {
            all.iter()
                .filter(|item| {
                    item.parent_folder.is_none()
                        && !item.separator
                        && (!item.enabled || item.error.is_some())
                })
                .count()
        })
    });
    let drag_state_line = drag_state.clone();
    let drop_line_pos: Memo<Option<(i32, i32)>> = computed(move || {
        let target = drag_state_line.drop_target.get()?;
        let (idx, after) = match target {
            TreeDropTarget::Before(i) => (i, false),
            TreeDropTarget::After(i) => (i, true),
            TreeDropTarget::Into(_) => return None,
        };
        enabled_rows.with(|rows| {
            let row = rows.get(idx)?;
            let mut y = 0.0_f32;
            for r in &rows[..idx] {
                y += if r.item.separator {
                    row::SEPARATOR_HEIGHT_PX
                } else {
                    row::ROW_HEIGHT_PX
                } + row::ROW_GAP_PX;
            }
            if after {
                y += if row.item.separator {
                    row::SEPARATOR_HEIGHT_PX
                } else {
                    row::ROW_HEIGHT_PX
                };
            }
            let left = 10.0 + row.depth as f32 * row::INDENT_STEP_PX;
            Some((y.round() as i32 - 1, left.round() as i32))
        })
    });

    let top_tabs = view()
        .flex_row()
        .items_center()
        .justify_start()
        .child(dynamic(move || {
            let _ = crate::i18n::language();
            let backend_sw = backend_store_tab.clone();
            untracked(move || {
                apple_segmented(
                    false,
                    Some(220.0),
                    vec![
                        SegmentedOption::new("installed", t_owned("已安装")),
                        SegmentedOption::new("store", t_owned("发现扩展")),
                    ],
                    move || SharedString::from(active_tab.get().as_str()),
                    || false,
                    move |next| {
                        let tab = ExtensionsViewTab::parse(next);
                        active_tab.set(tab);
                        if tab == ExtensionsViewTab::Store {
                            store_state.ensure_loaded(&backend_sw);
                        }
                    },
                )
            })
        }));

    view()
        .test_id("extension-drop")
        .min_h(px(410.0))
        .rounded(px(12.0))
        .style_with(move |s| {
            if inst_hover.hover.get() {
                s.border_1()
                    .border_color(move || theme().primary.opacity(0.45))
                    .bg(move || theme().primary.opacity(0.05))
            } else {
                s
            }
        })
        .gap(px(12.0))
        .on_file_drag_enter(move |ev: &FileDragEvent| {
            let valid = ev.uris.len() + ev.links.len() == 1
                && (ev.uris.iter().any(|u| {
                    let c = u.split('?').next().unwrap_or(u).to_ascii_lowercase();
                    c.ends_with(".mioclipextz")
                        || c.ends_with(".popclipextz")
                        || c.ends_with(".zip")
                }) || ev.links.iter().any(|l| {
                    let lower = l.to_ascii_lowercase();
                    lower.starts_with("http://") || lower.starts_with("https://")
                }));
            if valid {
                inst_drag_enter.hover.set(true);
            }
        })
        .on_file_drag_leave(move |_: &()| inst_drag_leave.hover.set(false))
        .on_file_drop(move |ev: &FileDropEvent| inst_drop.handle_dropped_uris(&ev.uris, &ev.links))
        .child(top_tabs)
        .child(when(
            move || active_tab.get() == ExtensionsViewTab::Installed,
            make_toolbar,
        ))
        .child(params.installer.status_strip())
        .child(
            when(move || active_tab.get() == ExtensionsViewTab::Store, {
                let backend_store_view = backend_store_view.clone();
                let inst_store_view = inst_store_view.clone();
                let refresh_store_view = refresh_store_view.clone();
                let store_sources_view = store_sources_view.clone();
                move || {
                    store_view(StoreViewParams {
                        state: store_state,
                        backend: backend_store_view.clone(),
                        installer: inst_store_view.clone(),
                        on_refresh_snapshot: refresh_store_view.clone(),
                        get_store_sources: store_sources_view.clone(),
                        ext_by_id,
                        settings_modal_id,
                    })
                }
            })
            .otherwise(move || {
                when(move || searching.get(), {
                    let drag_state = drag_state.clone();
                    let on_change_rows = on_change_rows.clone();
                    move || {
                        let drag_state = drag_state.clone();
                        let on_change_rows = on_change_rows.clone();
                        style_card_surface(view())
                            .test_id("extensions-enabled")
                            .px(px(6.0))
                            .py(px(6.0))
                            .gap(px(1.0))
                            .child(
                                when(
                                    move || search_rows.with(|r| r.is_empty()),
                                    || {
                                        text(|| t_owned("没有匹配的扩展"))
                                            .py_6()
                                            .px_2()
                                            .text_size(px(13.0))
                                            .text_color(text_muted)
                                    },
                                )
                                .otherwise(move || {
                                    let drag_state = drag_state.clone();
                                    let on_change_rows = on_change_rows.clone();
                                    each(
                                        move || search_rows.with(|r| r.as_ref().clone()),
                                        |r: &TreeRow| r.item.id.clone(),
                                        move |row_sig, idx_sig| {
                                            render_extension_row(RowCtx {
                                                row: row_sig,
                                                row_idx: idx_sig,
                                                rows_memo: search_rows,
                                                all_exts_memo: extensions_rc,
                                                by_id_memo: ext_by_id,
                                                searchable_flat: true,
                                                draggable: false,
                                                picker_state,
                                                drag_state: drag_state.clone(),
                                                collapsed_folders,
                                                selected_id,
                                                reveal_id,
                                                settings_modal_id,
                                                drafts,
                                                option_error,
                                                delete_target,
                                                on_change: on_change_rows.clone(),
                                            })
                                        },
                                    )
                                }),
                            )
                    }
                })
                .otherwise({
                    let drag_state = drag_state.clone();
                    let on_change_rows = on_change_rows.clone();
                    move || {
                        let drag_en = drag_state.clone();
                        let ch_en = on_change_rows.clone();
                        let drag_dis = drag_state.clone();
                        let ch_dis = on_change_rows.clone();
                        let active_card = style_card_surface(view())
                            .test_id("extensions-enabled")
                            .px(px(6.0))
                            .py(px(6.0))
                            .child(
                                when(
                                    move || enabled_rows.with(|r| r.is_empty()),
                                    || {
                                        text(|| {
                                            t_owned(
                                                "暂无已启用的扩展，开启下方开关即可在工具条中使用",
                                            )
                                        })
                                        .py_5()
                                        .px_2()
                                        .text_size(px(12.5))
                                        .text_color(text_muted)
                                    },
                                )
                                .otherwise(move || {
                                    let drag_en = drag_en.clone();
                                    let ch_en = ch_en.clone();
                                    view()
                                        .relative()
                                        .gap(px(1.0))
                                        .child(each(
                                            move || enabled_rows.with(|r| r.as_ref().clone()),
                                            |r: &TreeRow| r.item.id.clone(),
                                            move |row_sig, idx_sig| {
                                                render_extension_row(RowCtx {
                                                    row: row_sig,
                                                    row_idx: idx_sig,
                                                    rows_memo: enabled_rows,
                                                    all_exts_memo: extensions_rc,
                                                    by_id_memo: ext_by_id,
                                                    searchable_flat: false,
                                                    draggable: true,
                                                    picker_state,
                                                    drag_state: drag_en.clone(),
                                                    collapsed_folders,
                                                    selected_id,
                                                    reveal_id,
                                                    settings_modal_id,
                                                    drafts,
                                                    option_error,
                                                    delete_target,
                                                    on_change: ch_en.clone(),
                                                })
                                            },
                                        ))
                                        .child(when(
                                            move || drop_line_pos.get().is_some(),
                                            move || {
                                                view()
                                                    .absolute()
                                                    .right(px(8.0))
                                                    .h(px(2.0))
                                                    .rounded_full()
                                                    .bg(move || theme().primary)
                                                    .style_with(move |s| {
                                                        if let Some((y, left)) = drop_line_pos.get()
                                                        {
                                                            s.top(px(y as f32))
                                                                .left(px(left as f32))
                                                        } else {
                                                            s
                                                        }
                                                    })
                                            },
                                        ))
                                }),
                            );

                        let disabled_section = when(
                            move || inactive_count.get() > 0,
                            move || {
                                let drag_dis = drag_dis.clone();
                                let ch_dis = ch_dis.clone();
                                let toggle_btn = button()
                                    .test_id("extensions-disabled-toggle")
                                    .accessibility_label(move || {
                                        Some(SharedString::from(format!(
                                            "{} · {}",
                                            t_owned("未启用"),
                                            inactive_count.get()
                                        )))
                                    })
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .px_1()
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .bg(rgb(0x000000).opacity(0.0))
                                    .hover(|s| s.bg(move || theme().muted.opacity(0.5)))
                                    .on_press(move || {
                                        disabled_collapsed.update(|v| *v = !*v);
                                    })
                                    .child(
                                        when(
                                            move || disabled_collapsed.get(),
                                            || icon(IconName::ChevronRight, 12.0, 2.0, text_muted),
                                        )
                                        .otherwise(|| {
                                            icon(IconName::ChevronDown, 12.0, 2.0, text_muted)
                                        }),
                                    )
                                    .child(
                                        text(move || {
                                            SharedString::from(format!(
                                                "{} · {}",
                                                t_owned("未启用"),
                                                inactive_count.get()
                                            ))
                                        })
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || theme().muted_foreground),
                                    );

                                view()
                                    .gap(px(6.0))
                                    .child(view().flex_row().items_center().child(toggle_btn))
                                    .child(when(
                                        move || !disabled_collapsed.get(),
                                        move || {
                                            let drag_dis = drag_dis.clone();
                                            let ch_dis = ch_dis.clone();
                                            style_card_surface(view())
                                                .test_id("extensions-disabled")
                                                .px(px(6.0))
                                                .py(px(6.0))
                                                .gap(px(1.0))
                                                .child(each(
                                                    move || {
                                                        disabled_rows.with(|r| r.as_ref().clone())
                                                    },
                                                    |r: &TreeRow| r.item.id.clone(),
                                                    move |row_sig, idx_sig| {
                                                        render_extension_row(RowCtx {
                                                            row: row_sig,
                                                            row_idx: idx_sig,
                                                            rows_memo: disabled_rows,
                                                            all_exts_memo: extensions_rc,
                                                            by_id_memo: ext_by_id,
                                                            searchable_flat: false,
                                                            draggable: false,
                                                            picker_state,
                                                            drag_state: drag_dis.clone(),
                                                            collapsed_folders,
                                                            selected_id,
                                                            reveal_id,
                                                            settings_modal_id,
                                                            drafts,
                                                            option_error,
                                                            delete_target,
                                                            on_change: ch_dis.clone(),
                                                        })
                                                    },
                                                ))
                                        },
                                    ))
                            },
                        );

                        view()
                            .gap(px(14.0))
                            .child(
                                view()
                                    .gap(px(6.0))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .px_1()
                                            .child(
                                                text(move || {
                                                    SharedString::from(format!(
                                                        "{} · {}",
                                                        t_owned("已启用"),
                                                        active_count.get()
                                                    ))
                                                })
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().muted_foreground),
                                            )
                                            .child(
                                                text(|| {
                                                    SharedString::from(tr(
                                                        "拖动调整顺序或拖入文件夹",
                                                        "Drag to reorder or nest into folders",
                                                    ))
                                                })
                                                .text_size(px(11.0))
                                                .text_color(move || {
                                                    theme().muted_foreground.opacity(0.8)
                                                }),
                                            ),
                                    )
                                    .child(active_card),
                            )
                            .child(disabled_section)
                    }
                })
            }),
        )
        .child(settings_modal)
        .child(picker_modal)
        .child(delete_modal)
}
