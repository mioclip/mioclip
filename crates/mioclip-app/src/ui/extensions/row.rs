//! Compact PopClip-style tree row layout with 3-zone drag-and-drop reordering and nesting.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use nsh_base::{button, theme};
use nsh_core::{
    element::{ClaimRequest, TouchClaim},
    prelude::*,
};

use crate::{
    backend::ExtensionItem,
    i18n::{t_owned, tr},
    ui::{
        controls::{apple_switch, button_tooltip, icon_button, wrapping_tooltip},
        icon_picker::{IconPickerState, IconPickerTarget},
        icons::{IconName, icon},
        installer::format_bilingual_error,
        surface::text_muted,
    },
};

use super::{DragTreeState, TreeDropTarget, TreeRow, extension_glyph};

pub(super) const ROW_HEIGHT_PX: f32 = 32.0;
pub(super) const SEPARATOR_HEIGHT_PX: f32 = 26.0;
pub(super) const ROW_GAP_PX: f32 = 1.0;
pub(super) const INDENT_STEP_PX: f32 = 20.0;
const MAX_FOLDER_DEPTH: usize = 4;

fn row_height(row: &TreeRow) -> f32 {
    if row.item.separator {
        SEPARATOR_HEIGHT_PX
    } else {
        ROW_HEIGHT_PX
    }
}

pub(super) struct RowCtx {
    pub(super) row: ReadSignal<TreeRow>,
    pub(super) row_idx: ReadSignal<usize>,
    pub(super) rows_memo: Memo<Rc<Vec<TreeRow>>>,
    pub(super) all_exts_memo: Memo<Rc<Vec<Rc<ExtensionItem>>>>,
    pub(super) by_id_memo: Memo<Rc<HashMap<String, Rc<ExtensionItem>>>>,
    pub(super) searchable_flat: bool,
    pub(super) draggable: bool,
    pub(super) picker_state: IconPickerState,
    pub(super) drag_state: DragTreeState,
    pub(super) collapsed_folders: Signal<HashSet<String>>,
    pub(super) selected_id: Signal<Option<String>>,
    pub(super) reveal_id: Signal<Option<String>>,
    pub(super) settings_modal_id: Signal<Option<String>>,
    pub(super) drafts: Signal<HashMap<String, String>>,
    pub(super) option_error: Signal<Option<String>>,
    pub(super) delete_target: Signal<Option<(String, String)>>,
    pub(super) on_change: crate::ui::ChangeCallback,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RowVisualState {
    dragging: bool,
    into: bool,
    selected: bool,
    depth: usize,
}

fn is_descendant_of(
    by_id: &HashMap<String, Rc<ExtensionItem>>,
    ancestor_id: &str,
    candidate_id: &str,
) -> bool {
    if ancestor_id == candidate_id {
        return true;
    }
    let mut cur = candidate_id;
    let mut seen = HashSet::new();
    while seen.insert(cur) {
        let Some(item) = by_id.get(cur) else {
            return false;
        };
        let Some(parent) = item.parent_folder.as_deref() else {
            return false;
        };
        if parent == ancestor_id {
            return true;
        }
        cur = parent;
    }
    false
}

fn folder_subtree_height(by_id: &HashMap<String, Rc<ExtensionItem>>, id: &str) -> usize {
    fn inner(
        by_id: &HashMap<String, Rc<ExtensionItem>>,
        id: &str,
        seen: &mut HashSet<String>,
    ) -> usize {
        let Some(item) = by_id.get(id).filter(|e| e.folder) else {
            return 0;
        };
        if !seen.insert(id.to_owned()) {
            return 0;
        }
        let mut h = 0usize;
        for cid in &item.folder_items {
            if by_id.get(cid.as_str()).is_some_and(|e| e.folder) {
                h = h.max(1 + inner(by_id, cid, seen));
            }
        }
        seen.remove(id);
        h
    }
    let mut seen = HashSet::new();
    inner(by_id, id, &mut seen)
}

fn compute_drop_target(
    dragging_id: &str,
    dragging_is_folder: bool,
    start_row_idx: usize,
    delta_y: f32,
    rows: &[TreeRow],
    by_id: &HashMap<String, Rc<ExtensionItem>>,
) -> Option<TreeDropTarget> {
    if rows.is_empty() || start_row_idx >= rows.len() {
        return None;
    }
    let mut start_top = 0.0_f32;
    for r in &rows[..start_row_idx] {
        start_top += row_height(r) + ROW_GAP_PX;
    }
    let start_center = start_top + row_height(&rows[start_row_idx]) * 0.5;
    let cur_y = (start_center + delta_y).max(0.0);

    let mut y = 0.0_f32;
    let mut target_idx = rows.len() - 1;
    let mut target_top = 0.0_f32;
    for (idx, r) in rows.iter().enumerate() {
        let h = row_height(r);
        let next_y = y + h + ROW_GAP_PX;
        if cur_y < next_y || idx + 1 == rows.len() {
            target_idx = idx;
            target_top = y;
            break;
        }
        y = next_y;
    }
    let target = &rows[target_idx];
    let target_h = row_height(target);
    let frac = ((cur_y - target_top) / target_h).clamp(0.0, 1.0);

    if target.item.id == dragging_id {
        return None;
    }
    if dragging_is_folder && is_descendant_of(by_id, dragging_id, &target.item.id) {
        return None;
    }

    if target.item.folder && frac > 0.25 && frac < 0.75 {
        let can_nest = !dragging_is_folder
            || target.depth + 1 + folder_subtree_height(by_id, dragging_id) < MAX_FOLDER_DEPTH;
        if can_nest {
            return Some(TreeDropTarget::Into(target.item.id.clone()));
        }
    }

    let parent_depth = target.depth;
    if dragging_is_folder
        && parent_depth + folder_subtree_height(by_id, dragging_id) >= MAX_FOLDER_DEPTH
    {
        return None;
    }

    if frac < 0.5 {
        Some(TreeDropTarget::Before(target_idx))
    } else {
        Some(TreeDropTarget::After(target_idx))
    }
}

fn sibling_move_payload(
    dragging_id: &str,
    target: &TreeDropTarget,
    rows: &[TreeRow],
    all: &[Rc<ExtensionItem>],
    by_id: &HashMap<String, Rc<ExtensionItem>>,
) -> Option<(Option<String>, usize)> {
    match target {
        TreeDropTarget::Into(fid) => Some((Some(fid.clone()), 0)),
        TreeDropTarget::Before(idx) | TreeDropTarget::After(idx) => {
            let row = rows.get(*idx)?;
            let parent_id = row.item.parent_folder.clone();
            let siblings: Vec<&str> = match parent_id.as_deref() {
                Some(pid) => by_id
                    .get(pid)
                    .map(|p| p.folder_items.iter().map(String::as_str).collect())
                    .unwrap_or_default(),
                None => all
                    .iter()
                    .filter(|e| e.parent_folder.is_none())
                    .map(|e| e.id.as_str())
                    .collect(),
            };
            let pos = siblings.iter().position(|s| *s == row.item.id)?;
            let insert_raw = if matches!(target, TreeDropTarget::After(_)) {
                pos + 1
            } else {
                pos
            };
            let self_pos = siblings.iter().position(|s| *s == dragging_id);
            let adjusted = match self_pos {
                Some(sp) if sp < insert_raw => insert_raw.saturating_sub(1),
                _ => insert_raw,
            };
            Some((parent_id, adjusted))
        }
    }
}

pub(super) fn render_extension_row(ctx: RowCtx) -> View {
    let (ext_id, is_folder, is_sep) = ctx
        .row
        .with_untracked(|r| (r.item.id.clone(), r.item.folder, r.item.separator));
    let row_sig = ctx.row;
    let row_idx_sig = ctx.row_idx;

    let drag_state_bg = ctx.drag_state.clone();
    let id_for_sel = ext_id.clone();
    let id_for_modal_hl = ext_id.clone();
    let id_for_drop = ext_id.clone();
    let id_for_drag = ext_id.clone();
    let sel_sig = ctx.selected_id;
    let modal_sig = ctx.settings_modal_id;
    let searchable_flat = ctx.searchable_flat;
    let draggable = ctx.draggable;

    let visual_state: Memo<RowVisualState> = computed(move || {
        let dragging = drag_state_bg
            .dragging_id
            .with(|d| d.as_deref() == Some(id_for_drag.as_str()));
        let into = draggable
            && is_folder
            && drag_state_bg
                .drop_into_folder
                .with(|d| d.as_deref() == Some(id_for_drop.as_str()));
        let selected = sel_sig.with(|s| s.as_deref() == Some(id_for_sel.as_str()))
            || modal_sig.with(|m| m.as_deref() == Some(id_for_modal_hl.as_str()));
        let depth = if searchable_flat {
            0
        } else {
            row_sig.with(|r| r.depth)
        };
        RowVisualState {
            dragging,
            into,
            selected,
            depth,
        }
    });

    let on_change = ctx.on_change.clone();

    let drag_g = ctx.drag_state.clone();
    let drag_m = ctx.drag_state.clone();
    let drag_r = ctx.drag_state.clone();
    let drag_t = ctx.drag_state.clone();
    let id_g = ext_id.clone();
    let id_m = ext_id.clone();
    let id_r = ext_id.clone();
    let rows_memo = ctx.rows_memo;
    let all_exts_memo = ctx.all_exts_memo;
    let by_id_memo = ctx.by_id_memo;
    let collapsed_r = ctx.collapsed_folders;
    let on_move = on_change.clone();

    let should_reveal = ctx.reveal_id.get_untracked().as_deref() == Some(ext_id.as_str());
    let row_ref = should_reveal.then(element_ref);
    if should_reveal {
        ctx.reveal_id.set(None);
        if let Some(rr) = row_ref {
            spawn(async move {
                timer(Duration::from_millis(20)).await;
                rr.reveal(
                    RevealOptions::default()
                        .vertical(ScrollAlignment::Nearest)
                        .animated(true),
                );
            });
        }
    }

    let mut inner = view()
        .test_id(&format!("row-{ext_id}"))
        .flex_row()
        .items_center()
        .w_full()
        .min_w(px(0.0))
        .h(px(if is_sep {
            SEPARATOR_HEIGHT_PX
        } else {
            ROW_HEIGHT_PX
        }))
        .pr(px(8.0))
        .gap(px(4.0))
        .rounded(px(6.0))
        .hover(|h| {
            h.bg(AdaptiveColor::new(
                rgb(0x000000).opacity(0.04),
                rgb(0xFFFFFF).opacity(0.06),
            ))
        })
        .style_with(move |s| {
            let st = visual_state.get();
            let s = s.pl(px(8.0 + st.depth as f32 * INDENT_STEP_PX));
            let s = if st.dragging { s.opacity(0.45) } else { s };
            if st.into {
                s.border_1()
                    .border_color(move || theme().primary)
                    .bg(move || theme().primary.opacity(0.14))
            } else if st.selected {
                s.bg(move || theme().primary.opacity(0.16))
            } else {
                s
            }
        });

    if let Some(ref rr) = row_ref {
        inner = inner.element_ref(rr);
    }

    if ctx.draggable {
        let drag_dy_offset: Stored<f32> = stored(0.0);
        inner = inner
            .claim_touches(
                TouchClaim::on_move()
                    .capture()
                    .ask(move |req: &ClaimRequest| {
                        if req.event.gesture.delta.y.0.abs() > 5.0
                            || req.event.gesture.delta.x.0.abs() > 5.0
                        {
                            let _ = drag_dy_offset.try_with(|v| *v = req.event.gesture.delta.y.0);
                            req.claim();
                        }
                    }),
            )
            .on_responder_grant(move |ev: &ResponderEvent| {
                if ev.gesture.delta.y.0.abs() > 0.1 {
                    let _ = drag_dy_offset.try_with(|v| *v = 0.0);
                }
                let _ = drag_g.dragging_id.try_set(Some(id_g.clone()));
                let _ = drag_g.drop_target.try_set(None);
            })
            .on_responder_move(move |ev: &ResponderEvent| {
                let Some(start_idx) = untracked(|| row_idx_sig.try_get()) else {
                    return;
                };
                if untracked(|| drag_m.dragging_id.try_get()).is_none() {
                    return;
                }
                let scale = crate::ui::surface::ui_scale().max(0.5);
                let dy =
                    (ev.gesture.delta.y.0 + drag_dy_offset.try_with(|v| *v).unwrap_or(0.0)) / scale;
                let next = rows_memo.with_untracked(|rows| {
                    by_id_memo.with_untracked(|by_id| {
                        compute_drop_target(&id_m, is_folder, start_idx, dy, rows, by_id)
                    })
                });
                if untracked(|| drag_m.drop_target.try_get()).is_some_and(|cur| cur != next) {
                    let _ = drag_m.drop_target.try_set(next);
                }
            })
            .on_responder_release(move |_: &ResponderEvent| {
                let _ = drag_dy_offset.try_with(|v| *v = 0.0);
                let Some(target) = untracked(|| drag_r.drop_target.try_get()) else {
                    return;
                };
                let _ = drag_r.dragging_id.try_set(None);
                let _ = drag_r.drop_target.try_set(None);
                if let Some(tgt) = target
                    && let Some((parent_id, index)) = rows_memo.with_untracked(|rows| {
                        all_exts_memo.with_untracked(|all| {
                            by_id_memo.with_untracked(|by_id| {
                                sibling_move_payload(&id_r, &tgt, rows, all, by_id)
                            })
                        })
                    })
                {
                    if let TreeDropTarget::Into(ref fid) = tgt
                        && let Some(mut set) = untracked(|| collapsed_r.try_get())
                    {
                        set.remove(fid);
                        let _ = collapsed_r.try_set(set);
                    }
                    let payload = serde_json::json!({
                        "id": id_r,
                        "parentId": parent_id,
                        "index": index,
                    });
                    on_move("treeMove", &payload.to_string(), true);
                }
            })
            .on_responder_terminate(move |_: &ResponderEvent| {
                let _ = drag_dy_offset.try_with(|v| *v = 0.0);
                let _ = drag_t.dragging_id.try_set(None);
                let _ = drag_t.drop_target.try_set(None);
            });
    }

    if is_sep {
        let id_sep = ext_id.clone();
        let id_sep_sel = ext_id.clone();
        let sel_sep_sig = ctx.selected_id;
        let on_sep_rm = on_change.clone();
        inner = inner
            .child(view().w(px(18.0)).flex_shrink_0())
            .child(
                button()
                    .flex_1()
                    .min_w(px(0.0))
                    .h(px(22.0))
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .bg(rgb(0x000000).opacity(0.0))
                    .on_press(move || sel_sep_sig.set(Some(id_sep_sel.clone())))
                    .child(view().flex_1().h(px(1.0)).bg(move || theme().border))
                    .child(
                        text(|| t_owned("分隔线"))
                            .text_size(px(10.5))
                            .text_color(text_muted),
                    )
                    .child(view().flex_1().h(px(1.0)).bg(move || theme().border)),
            )
            .child(
                icon_button(
                    IconName::Trash,
                    move || t_owned("移除"),
                    false,
                    true,
                    false,
                    move || on_sep_rm("separator", &id_sep, false),
                )
                .w(px(22.0))
                .h(px(22.0)),
            );
    } else {
        // Disclosure chevron gutter (only non-empty folders show chevron; empty folders and leaves reserve blank space).
        let chevron_slot: AnyElement = if is_folder && !searchable_flat {
            let fid_c = ext_id.clone();
            let toggle_test_id = format!("toggle-folder-{ext_id}");
            let collapsed_sig = ctx.collapsed_folders;
            when(
                move || row_sig.with(|r| !r.item.folder_items.is_empty()),
                move || {
                    let fid_c = fid_c.clone();
                    button()
                        .test_id(&toggle_test_id)
                        .accessibility_label(move || {
                            Some(SharedString::from(if row_sig.with(|r| r.collapsed) {
                                tr("展开文件夹", "Expand folder")
                            } else {
                                tr("折叠文件夹", "Collapse folder")
                            }))
                        })
                        .w(px(18.0))
                        .h(px(22.0))
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.0))
                        .hover(|s| s.bg(move || theme().muted))
                        .on_press(move || {
                            collapsed_sig.update(|set| {
                                if !set.remove(&fid_c) {
                                    set.insert(fid_c.clone());
                                }
                            });
                        })
                        .child(
                            when(
                                move || row_sig.with(|r| r.collapsed),
                                || icon(IconName::ChevronRight, 12.0, 2.0, text_muted),
                            )
                            .otherwise(|| icon(IconName::ChevronDown, 12.0, 2.0, text_muted)),
                        )
                },
            )
            .otherwise(|| view().w(px(18.0)).flex_shrink_0())
            .into_element()
        } else {
            view().w(px(18.0)).flex_shrink_0().into_element()
        };

        let icon_state = computed(move || {
            row_sig.with(|r| {
                let active_look = r.item.enabled && r.item.error.is_none();
                (
                    active_look,
                    r.item.icon.clone(),
                    r.item.custom_icon.clone(),
                    r.item.default_icon.clone(),
                )
            })
        });
        let picker_st = ctx.picker_state;
        let icon_btn_test_id = format!("icon-btn-{ext_id}");
        let icon_el: AnyElement = when(
            move || row_sig.with(|r| r.item.error.is_some()),
            move || {
                view()
                    .w(px(22.0))
                    .h(px(22.0))
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .opacity(0.55)
                    .child(dynamic(move || {
                        let _ = icon_state.get();
                        row_sig.with_untracked(|r| extension_glyph(&r.item, false, 15.0))
                    }))
            },
        )
        .otherwise(move || {
            button()
                .test_id(&icon_btn_test_id)
                .accessibility_label(move || {
                    Some(SharedString::from(format!(
                        "{} {}",
                        t_owned("自定义图标"),
                        row_sig.with(|r| t_owned(&r.item.name))
                    )))
                })
                .tooltip(button_tooltip(move || t_owned("自定义图标")))
                .w(px(22.0))
                .h(px(22.0))
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .rounded(px(5.0))
                .hover(|s| s.bg(move || theme().muted))
                .style_with(move |s| {
                    let active_look = row_sig.with(|r| r.item.enabled && r.item.error.is_none());
                    s.opacity(if active_look { 1.0 } else { 0.48 })
                })
                .on_press(move || {
                    let target = row_sig.with_untracked(|r| IconPickerTarget {
                        id: r.item.id.clone(),
                        title: r.item.name.clone(),
                        icon: r.item.icon.clone().or_else(|| {
                            if is_folder {
                                Some("folder".into())
                            } else {
                                r.item.custom_icon.clone()
                            }
                        }),
                        custom_icon: r.item.custom_icon.clone(),
                        default_icon: if is_folder {
                            Some("folder".into())
                        } else {
                            r.item.default_icon.clone()
                        },
                    });
                    picker_st.open(target);
                })
                .child(dynamic(move || {
                    let active_look = icon_state.with(|s| s.0);
                    row_sig.with_untracked(|r| extension_glyph(&r.item, active_look, 15.0))
                }))
        })
        .into_element();

        let id_row_click = ext_id.clone();
        let sel_row_sig = ctx.selected_id;
        let collapsed_row_sig = ctx.collapsed_folders;
        let title_btn = button()
            .flex_1()
            .min_w(px(0.0))
            .h(px(26.0))
            .flex_row()
            .items_center()
            .justify_start()
            .gap(px(6.0))
            .bg(rgb(0x000000).opacity(0.0))
            .on_press(move || {
                sel_row_sig.set(Some(id_row_click.clone()));
                let has_children = row_sig.with_untracked(|r| !r.item.folder_items.is_empty());
                if is_folder && !searchable_flat && has_children {
                    collapsed_row_sig.update(|set| {
                        if !set.remove(&id_row_click) {
                            set.insert(id_row_click.clone());
                        }
                    });
                }
            })
            .child(
                text(move || {
                    row_sig.with(|r| {
                        if is_folder {
                            SharedString::from(r.item.name.clone())
                        } else {
                            t_owned(&r.item.name)
                        }
                    })
                })
                .text_size(px(13.0))
                .font_weight(if is_folder {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(move || {
                    let (enabled, has_err) =
                        row_sig.with(|r| (r.item.enabled, r.item.error.is_some()));
                    if has_err {
                        theme().destructive
                    } else if enabled {
                        theme().foreground
                    } else {
                        theme().foreground.opacity(0.48)
                    }
                })
                .number_of_lines(1),
            )
            .child(when(
                move || {
                    row_sig.with(|r| {
                        r.item
                            .app_filter
                            .as_ref()
                            .is_some_and(|f| f.mode != "all" && !f.apps.is_empty())
                    })
                },
                move || {
                    view()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .px(px(6.0))
                        .h(px(18.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.05),
                            rgb(0xFFFFFF).opacity(0.08),
                        ))
                        .child(
                            text(move || {
                                row_sig.with(|r| {
                                    let Some(f) = r.item.app_filter.as_ref() else {
                                        return SharedString::default();
                                    };
                                    let n = f.apps.len();
                                    SharedString::from(if f.mode == "exclude" {
                                        if crate::i18n::english() {
                                            format!(
                                                "Excludes {n} app{}",
                                                if n == 1 { "" } else { "s" }
                                            )
                                        } else {
                                            format!("排除 {n} 个应用")
                                        }
                                    } else if crate::i18n::english() {
                                        format!("Only {n} app{}", if n == 1 { "" } else { "s" })
                                    } else {
                                        format!("仅 {n} 个应用")
                                    })
                                })
                            })
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().muted_foreground),
                        )
                },
            ))
            .child(when(
                move || row_sig.with(|r| r.item.error.is_some()),
                move || {
                    let err_msg = move || {
                        SharedString::from(row_sig.with(|r| {
                            r.item
                                .error
                                .as_deref()
                                .map(format_bilingual_error)
                                .unwrap_or_default()
                        }))
                    };
                    view()
                        .min_w(px(0.0))
                        .tooltip(wrapping_tooltip(err_msg))
                        .child(
                            text(err_msg)
                                .text_size(px(10.5))
                                .text_color(move || theme().destructive)
                                .number_of_lines(1),
                        )
                },
            ));

        let id_open_modal = ext_id.clone();
        let expand_test_id = format!("expand-{ext_id}");
        let sel_gear_sig = ctx.selected_id;
        let modal_gear_sig = ctx.settings_modal_id;
        let drafts_gear = ctx.drafts;
        let err_gear = ctx.option_error;
        let gear_btn = when(
            move || row_sig.with(|r| r.item.error.is_none()),
            move || {
                let id_open_modal = id_open_modal.clone();
                let expand_test_id = expand_test_id.clone();
                let has_custom_ui = !is_folder && row_sig.with(|r| r.item.has_settings_ui);
                let has_fields = is_folder || row_sig.with(|r| !r.item.fields.is_empty());
                let gear_icon = if has_custom_ui {
                    IconName::Settings
                } else if has_fields {
                    IconName::Sliders
                } else {
                    IconName::Info
                };
                icon_button(
                    gear_icon,
                    move || {
                        if is_folder {
                            SharedString::from(tr("管理文件夹", "Manage folder"))
                        } else if row_sig.with(|r| r.item.has_settings_ui) {
                            SharedString::from(tr("自定义设置", "Custom settings"))
                        } else if row_sig.with(|r| r.item.fields.is_empty()) {
                            t_owned("说明")
                        } else {
                            t_owned("说明与设置")
                        }
                    },
                    false,
                    false,
                    false,
                    move || {
                        err_gear.set(None);
                        drafts_gear.set(HashMap::new());
                        sel_gear_sig.set(Some(id_open_modal.clone()));
                        modal_gear_sig.set(Some(id_open_modal.clone()));
                    },
                )
                .test_id(&expand_test_id)
                .w(px(24.0))
                .h(px(22.0))
            },
        );

        let id_toggle = ext_id.clone();
        let on_toggle = on_change;
        let switch_el = when(
            move || row_sig.with(|r| r.item.error.is_none()),
            move || {
                let id_toggle = id_toggle.clone();
                let on_toggle = on_toggle.clone();
                apple_switch(
                    true,
                    move || {
                        row_sig.with(|r| {
                            if is_folder {
                                SharedString::from(r.item.name.clone())
                            } else {
                                t_owned(&r.item.name)
                            }
                        })
                    },
                    move || row_sig.with(|r| r.item.enabled),
                    false,
                    move |next| on_toggle("extension", &id_toggle, next),
                )
            },
        );

        let id_del_err = ext_id.clone();
        let del_test_id = format!("delete-{ext_id}");
        let del_sig = ctx.delete_target;
        let err_delete_btn = when(
            move || row_sig.with(|r| r.item.error.is_some() && !r.item.builtin),
            move || {
                let id_del_err = id_del_err.clone();
                icon_button(
                    IconName::Trash,
                    move || t_owned("删除扩展"),
                    false,
                    true,
                    false,
                    move || {
                        let name = row_sig.with_untracked(|r| r.item.name.clone());
                        del_sig.set(Some((id_del_err.clone(), name)));
                    },
                )
                .test_id(&del_test_id)
                .w(px(24.0))
                .h(px(22.0))
            },
        );

        inner = inner
            .child(chevron_slot)
            .child(icon_el)
            .child(title_btn)
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .child(gear_btn)
                    .child(err_delete_btn)
                    .child(switch_el),
            );
    }

    inner
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_item(
        id: &str,
        folder: bool,
        parent: Option<&str>,
        children: &[&str],
    ) -> Rc<ExtensionItem> {
        Rc::new(ExtensionItem {
            version: None,
            online: false,
            id: id.into(),
            name: id.into(),
            separator: false,
            folder,
            folder_items: children.iter().map(|s| (*s).into()).collect(),
            parent_folder: parent.map(str::to_owned),
            enabled: true,
            builtin: false,
            error: None,
            icon: None,
            custom_icon: None,
            default_icon: None,
            description: None,
            fields: Vec::new(),
            has_settings_ui: false,
            app_filter: None,
        })
    }

    fn build_index(items: &[Rc<ExtensionItem>]) -> HashMap<String, Rc<ExtensionItem>> {
        items.iter().map(|e| (e.id.clone(), Rc::clone(e))).collect()
    }

    #[test]
    fn drag_helpers_handle_nesting_and_sibling_moves() {
        let items = vec![
            mk_item("f1", true, None, &["f2"]),
            mk_item("f2", true, Some("f1"), &["leaf"]),
            mk_item("leaf", false, Some("f2"), &[]),
            mk_item("root_a", false, None, &[]),
            mk_item("root_b", false, None, &[]),
        ];
        let by_id = build_index(&items);
        let rows = vec![
            TreeRow {
                item: Rc::clone(&items[0]),
                depth: 0,
                collapsed: false,
            },
            TreeRow {
                item: Rc::clone(&items[1]),
                depth: 1,
                collapsed: false,
            },
            TreeRow {
                item: Rc::clone(&items[2]),
                depth: 2,
                collapsed: false,
            },
            TreeRow {
                item: Rc::clone(&items[3]),
                depth: 0,
                collapsed: false,
            },
            TreeRow {
                item: Rc::clone(&items[4]),
                depth: 0,
                collapsed: false,
            },
        ];

        assert!(is_descendant_of(&by_id, "f1", "leaf"));
        assert!(is_descendant_of(&by_id, "f1", "f1"));
        assert!(!is_descendant_of(&by_id, "f2", "root_a"));
        assert_eq!(folder_subtree_height(&by_id, "f1"), 1);
        assert_eq!(folder_subtree_height(&by_id, "f2"), 0);

        let step = ROW_HEIGHT_PX + ROW_GAP_PX;
        // Dropping root_a center-to-center onto folder f1 (3 rows up = -3 * 33px) nests into f1.
        assert_eq!(
            compute_drop_target("root_a", false, 3, -3.0 * step, &rows, &by_id),
            Some(TreeDropTarget::Into("f1".into()))
        );
        // Dropping folder f1 onto its own descendant leaf is rejected.
        assert_eq!(
            compute_drop_target("f1", true, 0, 2.0 * step, &rows, &by_id),
            None
        );
        // Reordering root_b before root_a adjusts index properly.
        assert_eq!(
            sibling_move_payload("root_b", &TreeDropTarget::Before(3), &rows, &items, &by_id),
            Some((None, 1))
        );
        assert_eq!(
            sibling_move_payload(
                "root_a",
                &TreeDropTarget::Into("f1".into()),
                &rows,
                &items,
                &by_id
            ),
            Some((Some("f1".into()), 0))
        );
    }

    #[test]
    fn drag_hits_adjacent_folder_center_and_handles_separators() {
        let mut sep = (*mk_item("sep.1", false, None, &[])).clone();
        sep.separator = true;
        let items = vec![
            mk_item("above", false, None, &[]),
            mk_item("folder.mid", true, None, &[]),
            Rc::new(sep),
            mk_item("below", false, None, &[]),
        ];
        let by_id = build_index(&items);
        let rows: Vec<TreeRow> = items
            .iter()
            .map(|it| TreeRow {
                item: Rc::clone(it),
                depth: 0,
                collapsed: false,
            })
            .collect();

        let step = ROW_HEIGHT_PX + ROW_GAP_PX;
        // Dragging `above` (row 0) straight down 1 row (+33px) hits `folder.mid` dead-center.
        assert_eq!(
            compute_drop_target("above", false, 0, step, &rows, &by_id),
            Some(TreeDropTarget::Into("folder.mid".into()))
        );
        // Dragging `below` (row 3) across a 26px separator (+1px gap) to `folder.mid` center.
        let dy_across_sep = -(ROW_HEIGHT_PX * 0.5
            + ROW_GAP_PX
            + SEPARATOR_HEIGHT_PX
            + ROW_GAP_PX
            + ROW_HEIGHT_PX * 0.5);
        assert_eq!(
            compute_drop_target("below", false, 3, dy_across_sep, &rows, &by_id),
            Some(TreeDropTarget::Into("folder.mid".into()))
        );
    }

    #[test]
    fn drag_helpers_scale_cleanly_to_300_items() {
        let mut items = Vec::with_capacity(301);
        let children: Vec<String> = (0..100).map(|i| format!("c.{i}")).collect();
        let child_refs: Vec<&str> = children.iter().map(String::as_str).collect();
        items.push(mk_item("folder.big", true, None, &child_refs));
        for cid in &children {
            items.push(mk_item(cid, false, Some("folder.big"), &[]));
        }
        for i in 0..200 {
            items.push(mk_item(&format!("r.{i}"), false, None, &[]));
        }
        let by_id = build_index(&items);
        let rows: Vec<TreeRow> = items
            .iter()
            .enumerate()
            .map(|(i, it)| TreeRow {
                item: Rc::clone(it),
                depth: if (1..=100).contains(&i) { 1 } else { 0 },
                collapsed: false,
            })
            .collect();

        let tgt = compute_drop_target(
            "r.199",
            false,
            300,
            -300.0 * (ROW_HEIGHT_PX + ROW_GAP_PX),
            &rows,
            &by_id,
        );
        assert_eq!(tgt, Some(TreeDropTarget::Into("folder.big".into())));
        let mv = sibling_move_payload("c.90", &TreeDropTarget::Before(5), &rows, &items, &by_id);
        assert_eq!(mv, Some((Some("folder.big".into()), 4)));
    }
}
