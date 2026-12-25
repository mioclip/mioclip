//! Dedicated real-window test scene for `nsh test --target windows` verification
//! of the declarative UI Engine.
//!
//! Activated strictly when `nsh/storage` contains `__mioclip_test_scene = "ui_engine"`
//! (never set during normal production launches), leaving `MioClip.exe` untouched.

use std::rc::Rc;

use mioclip_exec::ui::{
    BatchMode, CardNode, ExecutionId, NodePropsPatch, NodeStyle, NodeVisibility, PatchField,
    ResultCardDoc, StyleRef, UiEnvelope, UiOp, UiUpdate, ViewId, WindowId,
};
use nsh_base::{button, theme};
use nsh_core::{
    desktop::{WindowKind, WindowPosition},
    element::desktop::window as app_window,
    prelude::*,
};
use serde_json::json;

use crate::ui::card_view::{CardCallbacks, CardSessionHandle, render_card_session};

const TEST_WINDOW_ID: WindowId = WindowId(77);
const TEST_VIEW_ID: ViewId = ViewId(1);
const TEST_EXEC_ID: ExecutionId = ExecutionId(1);

const RED_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='28' height='28'><rect width='28' height='28' rx='6' fill='#FF3B30'/></svg>";
const BLUE_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='28' height='28'><circle cx='14' cy='14' r='12' fill='#007AFF'/></svg>";

fn test_ctrl_btn(
    tid: &'static str,
    label: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .test_id(tid)
        .h(px(26.0))
        .px(px(9.0))
        .flex_row()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().secondary)
        .hover(|s| s.opacity(0.85))
        .active(|s| s.opacity(0.7))
        .on_press(on_press)
        .child(
            text(label)
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().secondary_foreground),
        )
}

/// Builds the standalone normal window hosting a full interactive `CardSessionHandle`
/// fixture for real Windows native-host verification.
pub fn ui_engine_test_window() -> impl IntoElement {
    let doc: ResultCardDoc = serde_json::from_value(json!({
        "title": "UI Engine Real Test",
        "shortcuts": {
            "mod+enter": { "action": "quick_send" }
        },
        "header": {
            "type": "input",
            "id": "search",
            "placeholder": "Search items...",
            "autoFocus": true
        },
        "blocks": [
            {
                "type": "scroll",
                "id": "list",
                "maxHeight": 150,
                "filterBy": "search",
                "keyboardNav": true,
                "children": [
                    { "type": "listItem", "id": "item_0", "title": "Alpha", "selected": true, "action": "pick", "payload": 0 },
                    { "type": "listItem", "id": "item_1", "title": "Beta Disabled", "disabled": true, "action": "pick", "payload": 1 },
                    { "type": "listItem", "id": "item_2", "title": "Gamma", "action": "pick", "payload": 2 }
                ]
            },
            {
                "type": "progress",
                "id": "prog",
                "value": 0.35,
                "label": "Loading 35%"
            },
            {
                "type": "row",
                "gap": "sm",
                "children": [
                    {
                        "type": "text",
                        "id": "styled_box",
                        "text": "Styled Box",
                        "style": { "width": 140, "bg": "surface", "radius": 6, "padding": 6 }
                    },
                    {
                        "type": "image",
                        "id": "dyn_img",
                        "src": RED_SVG,
                        "width": 28,
                        "height": 28
                    }
                ]
            },
            {
                "type": "col",
                "id": "vis_wrap",
                "gap": "xs",
                "children": [
                    {
                        "type": "text",
                        "id": "vis_target",
                        "text": "Toggle Target",
                        "style": { "height": 24 }
                    },
                    {
                        "type": "text",
                        "id": "vis_after",
                        "text": "Anchor Below"
                    }
                ]
            },
            {
                "type": "input",
                "id": "keep_input",
                "placeholder": "Keep value..."
            },
            {
                "type": "col",
                "id": "dyn_list",
                "gap": "xs",
                "children": [
                    { "type": "text", "id": "dyn_0", "text": "Row 0" }
                ]
            },
            {
                "type": "button",
                "id": "confirm_btn",
                "label": "Ask Confirm",
                "variant": "secondary",
                "on": {
                    "press": {
                        "confirm": { "title": "Confirm Action", "message": "Proceed now?" },
                        "action": "confirmed_act"
                    }
                }
            }
        ]
    }))
    .expect("valid ui_engine real test card doc");

    let sess = CardSessionHandle::new(TEST_WINDOW_ID, doc);
    let last_event = signal("none".to_owned());
    let event_count = signal(0_usize);
    let close_count = signal(0_usize);
    let seq = stored(0_u64);

    let send_update = {
        let sess_u = sess.clone();
        Rc::new(move |update: UiUpdate| {
            let next_seq = seq
                .try_with(|s| {
                    *s += 1;
                    *s
                })
                .unwrap_or(1);
            sess_u.apply_envelope(UiEnvelope {
                window_id: TEST_WINDOW_ID,
                view_id: TEST_VIEW_ID,
                generation: 1,
                execution_id: TEST_EXEC_ID,
                sequence: next_seq,
                update,
                single_entry_ignore_missing: false,
            });
        })
    };

    let cbs = CardCallbacks {
        on_event: Rc::new(move |ev| {
            let act = ev.action.unwrap_or_else(|| "none".to_owned());
            let pay = ev
                .payload
                .and_then(|v| v.as_i64())
                .map(|n| n.to_string())
                .unwrap_or_else(|| "-".to_owned());
            last_event.set(format!("{act}:{pay}"));
            event_count.update(|n| *n += 1);
        }),
        on_close: Rc::new(move || {
            close_count.update(|n| *n += 1);
        }),
        ..Default::default()
    };

    let content = move || {
        let u_style = Rc::clone(&send_update);
        let u_clear = Rc::clone(&send_update);
        let u_img = Rc::clone(&send_update);
        let u_keep = Rc::clone(&send_update);
        let u_collapse = Rc::clone(&send_update);
        let u_show = Rc::clone(&send_update);
        let u_append = Rc::clone(&send_update);
        let u_prog = Rc::clone(&send_update);
        let u_push = Rc::clone(&send_update);

        view()
            .flex_1()
            .w_full()
            .h_full()
            .bg(move || theme().background)
            .p(px(12.0))
            .gap(px(8.0))
            .child(
                view()
                    .w_full()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(
                        text(move || {
                            format!(
                                "ev:{} count:{} close:{}",
                                last_event.get(),
                                event_count.get(),
                                close_count.get()
                            )
                        })
                        .test_id("real-test-status")
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                    ),
            )
            .child(
                view()
                    .w_full()
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .child(render_card_session(
                        sess.clone(),
                        String::new(),
                        false,
                        Some(480.0),
                        cbs.clone(),
                    )),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(test_ctrl_btn("test-patch-style", "PatchStyle", move || {
                        let st: NodeStyle = serde_json::from_value(json!({
                            "width": 260,
                            "bg": "accent",
                            "radius": 8,
                            "padding": 6
                        }))
                        .unwrap();
                        u_style(UiUpdate::single_op(UiOp::PatchNode {
                            id: "styled_box".into(),
                            patch: Box::new(NodePropsPatch {
                                style: PatchField::Set(StyleRef::Inline(Box::new(st))),
                                ..Default::default()
                            }),
                        }));
                    }))
                    .child(test_ctrl_btn("test-clear-style", "ClearStyle", move || {
                        u_clear(UiUpdate::single_op(UiOp::PatchNode {
                            id: "styled_box".into(),
                            patch: Box::new(NodePropsPatch {
                                style: PatchField::Clear,
                                ..Default::default()
                            }),
                        }));
                    }))
                    .child(test_ctrl_btn("test-swap-img", "SwapImg", move || {
                        u_img(UiUpdate::single_op(UiOp::PatchNode {
                            id: "dyn_img".into(),
                            patch: Box::new(NodePropsPatch {
                                src: Some(BLUE_SVG.to_owned()),
                                ..Default::default()
                            }),
                        }));
                    }))
                    .child(test_ctrl_btn(
                        "test-vis-keepspace",
                        "KeepSpace",
                        move || {
                            u_keep(UiUpdate::single_op(UiOp::PatchNode {
                                id: "vis_target".into(),
                                patch: Box::new(NodePropsPatch {
                                    hidden: Some(NodeVisibility::KeepSpace),
                                    ..Default::default()
                                }),
                            }));
                        },
                    ))
                    .child(test_ctrl_btn("test-vis-collapse", "Collapse", move || {
                        u_collapse(UiUpdate::single_op(UiOp::PatchNode {
                            id: "vis_target".into(),
                            patch: Box::new(NodePropsPatch {
                                hidden: Some(NodeVisibility::Collapse),
                                ..Default::default()
                            }),
                        }));
                    }))
                    .child(test_ctrl_btn("test-vis-show", "Show", move || {
                        u_show(UiUpdate::single_op(UiOp::PatchNode {
                            id: "vis_target".into(),
                            patch: Box::new(NodePropsPatch {
                                hidden: Some(NodeVisibility::Visible),
                                ..Default::default()
                            }),
                        }));
                    }))
                    .child(test_ctrl_btn("test-append-child", "AppendRow", move || {
                        let node: CardNode = serde_json::from_value(json!({
                            "type": "text",
                            "id": "dyn_1",
                            "text": "Row 1"
                        }))
                        .unwrap();
                        u_append(UiUpdate::single_op(UiOp::AppendChildren {
                            id: "dyn_list".into(),
                            children: vec![node],
                        }));
                    }))
                    .child(test_ctrl_btn(
                        "test-progress-toast",
                        "Prog+Toast",
                        move || {
                            u_prog(UiUpdate::batch(
                                vec![
                                    UiOp::PatchNode {
                                        id: "prog".into(),
                                        patch: Box::new(NodePropsPatch {
                                            value: PatchField::Set(json!(1.0)),
                                            label: PatchField::Set("Done 100%".into()),
                                            ..Default::default()
                                        }),
                                    },
                                    UiOp::Toast {
                                        message: "Saved!".into(),
                                        tone: Some("success".into()),
                                        duration_ms: Some(4000),
                                    },
                                ],
                                BatchMode::Atomic,
                            ));
                        },
                    ))
                    .child(test_ctrl_btn("test-push-sub", "PushSub", move || {
                        let sub: ResultCardDoc = serde_json::from_value(json!({
                            "title": "Detail Subview",
                            "blocks": [{ "type": "text", "text": "Sub Detail View" }]
                        }))
                        .unwrap();
                        u_push(UiUpdate::single_op(UiOp::PushView { doc: Box::new(sub) }));
                    })),
            )
    };

    app_window()
        .id("main")
        .kind(WindowKind::Normal)
        .title("MioClip UI Engine Real Test")
        .default_size(size(px(540.0), px(720.0)))
        .default_position(WindowPosition::Center)
        .open(true)
        .content(content)
}

const BADGE_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='34' height='34' viewBox='0 0 34 34'><rect width='34' height='34' rx='9' fill='#007AFF'/><path d='M10 17.5L15 22.5L24.5 11.5' stroke='#FFFFFF' stroke-width='3' stroke-linecap='round' stroke-linejoin='round' fill='none'/></svg>";

const HERO_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='72' height='56' viewBox='0 0 72 56'><rect width='72' height='56' rx='10' fill='#EEF4FF'/><rect x='8' y='10' width='56' height='10' rx='4' fill='#007AFF' opacity='0.9'/><rect x='8' y='26' width='30' height='20' rx='5' fill='#34C759' opacity='0.85'/><circle cx='53' cy='36' r='10' fill='#FF9500' opacity='0.9'/><path d='M49 36L52 39L57.5 33' stroke='#FFFFFF' stroke-width='2.2' stroke-linecap='round' stroke-linejoin='round' fill='none'/></svg>";

/// Builds a comprehensive standalone showcase window exercising all 18 declarative
/// UI primitives, top navigation bar with `ViewStack` back button, multi-tab
/// `Tabs`, searchable `ListItem`, `Group`, `Canvas + rect`, `Progress`, `Markdown`,
/// `Select`, `Toggle`, single/multiline `Input`, 4 `Button` variants, native
/// `Confirm` modal `dialog()`, and non-blocking `Toast`.
pub fn ui_engine_showcase_window() -> impl IntoElement {
    use crate::ui::icons::{IconName, icon};

    let tab_list = json!({
        "id": "list",
        "label": "列表与进度",
        "children": [
            {
                "type": "input",
                "id": "filter_q",
                "placeholder": "输入关键词实时过滤列表（0 次 JS 重入）…"
            },
            {
                "type": "scroll",
                "id": "item_scroll",
                "maxHeight": 200,
                "filterBy": "filter_q",
                "keyboardNav": true,
                "gap": "xs",
                "children": [
                    { "type": "listItem", "id": "li_1", "title": "Gemini 2.5 Pro", "subtitle": "多模态长上下文 · 推荐", "icon": "sparkles", "trailing": "默认", "selected": true, "action": "open_detail", "payload": 1 },
                    { "type": "listItem", "id": "li_2", "title": "Claude Sonnet", "subtitle": "代码生成与架构评审", "icon": "code", "trailing": "⌘2", "action": "open_detail", "payload": 2 },
                    { "type": "listItem", "id": "li_3", "title": "DeepSeek-R1", "subtitle": "本地离线推理模型", "icon": "globe", "trailing": "⌘3", "action": "open_detail", "payload": 3 },
                    { "type": "listItem", "id": "li_4", "title": "Legacy GPT-3.5", "subtitle": "已弃用（不可选演示）", "icon": "info", "disabled": true, "action": "open_detail", "payload": 4 }
                ]
            },
            {
                "type": "group",
                "id": "grp_prog",
                "title": "任务进度与自由定位 (Canvas + Rect)",
                "collapsible": true,
                "status": "ok",
                "children": [
                    { "type": "progress", "id": "prog_det", "value": 0.68, "label": "知识库向量索引构建中 68%", "tone": "primary" },
                    { "type": "progress", "id": "prog_indet", "label": "后台增量同步等待中..." },
                    {
                        "type": "row",
                        "align": "center",
                        "gap": "md",
                        "children": [
                            {
                                "type": "canvas",
                                "width": 58,
                                "height": 44,
                                "style": { "bg": "surface", "radius": 8 },
                                "children": [
                                    { "type": "image", "src": BADGE_SVG, "width": 34, "height": 34, "rect": { "x": 8, "y": 5 } },
                                    {
                                        "type": "text",
                                        "text": "3",
                                        "style": {
                                            "bg": "#FF3B30",
                                            "color": "#FFFFFF",
                                            "fontSize": 10,
                                            "fontWeight": "bold",
                                            "radius": 9,
                                            "padding": [1, 5]
                                        },
                                        "rect": { "right": 4, "y": 2 }
                                    }
                                ]
                            },
                            {
                                "type": "col",
                                "gap": "xs",
                                "style": { "flex": 1 },
                                "children": [
                                    { "type": "text", "text": "Canvas + Rect 绝对定位", "weight": "semibold", "size": "sm" },
                                    { "type": "text", "text": "支持角标、浮标、图片标注与自由排版", "tone": "muted", "size": "xs" }
                                ]
                            }
                        ]
                    }
                ]
            }
        ]
    });

    let tab_controls = json!({
        "id": "controls",
        "label": "表单与弹框",
        "children": [
            {
                "type": "group",
                "id": "grp_form",
                "title": "基础交互控件",
                "collapsible": true,
                "children": [
                    {
                        "type": "row",
                        "align": "center",
                        "gap": "sm",
                        "children": [
                            { "type": "text", "text": "默认翻译引擎", "size": "sm", "weight": "medium" },
                            { "type": "spacer" },
                            {
                                "type": "select",
                                "id": "engine_sel",
                                "value": "youdao",
                                "options": [
                                    { "label": "有道词典", "value": "youdao" },
                                    { "label": "DeepL", "value": "deepl" },
                                    { "label": "Google 翻译", "value": "google" }
                                ]
                            }
                        ]
                    },
                    {
                        "type": "row",
                        "align": "center",
                        "gap": "md",
                        "children": [
                            { "type": "toggle", "id": "tg_stream", "label": "流式输出", "checked": true },
                            { "type": "spacer" },
                            { "type": "toggle", "id": "tg_pin", "label": "结果置顶", "checked": false }
                        ]
                    },
                    {
                        "type": "input",
                        "id": "multi_note",
                        "multiline": true,
                        "rows": 3,
                        "value": "支持多行文本输入与 Shift+Enter 换行。\n所有表单值均由 Rust 宿主原生维护。",
                        "placeholder": "输入多行备注..."
                    },
                    { "type": "divider" },
                    {
                        "type": "row",
                        "gap": "sm",
                        "wrap": true,
                        "children": [
                            {
                                "type": "button",
                                "id": "btn_primary",
                                "label": "保存设置",
                                "variant": "primary",
                                "on": { "press": { "toast": { "message": "设置已保存", "tone": "success", "durationMs": 3000 } } }
                            },
                            {
                                "type": "button",
                                "id": "btn_secondary",
                                "label": "打开详情页",
                                "variant": "secondary",
                                "action": "open_detail"
                            },
                            {
                                "type": "button",
                                "id": "btn_danger",
                                "label": "清空缓存",
                                "variant": "danger",
                                "on": {
                                    "press": {
                                        "confirm": {
                                            "title": "确认清空本地缓存？",
                                            "message": "此操作将清除所有翻译历史与离线图片缓存，且不可撤销。",
                                            "confirmLabel": "确认清空",
                                            "cancelLabel": "取消",
                                            "destructive": true
                                        },
                                        "action": "cleared_cache",
                                        "toast": { "message": "已清空缓存", "tone": "warning" }
                                    }
                                }
                            },
                            {
                                "type": "button",
                                "id": "btn_ghost",
                                "label": "轻量按钮",
                                "variant": "ghost",
                                "on": { "press": { "toast": { "message": "Ghost 按钮触发", "tone": "info" } } }
                            }
                        ]
                    }
                ]
            }
        ]
    });

    let tab_content = json!({
        "id": "content",
        "label": "图文与排版",
        "children": [
            {
                "type": "markdown",
                "text": "### 原生 Markdown 渲染\n支持 **粗体强调**、行内代码 `mioclip.patchUI()` 与结构化列表：\n- 零 WebView、极低内存常驻\n- 原子事务与配额守卫\n- 跨 Windows / macOS / Linux 一致体验"
            },
            { "type": "divider" },
            {
                "type": "row",
                "align": "center",
                "gap": "md",
                "children": [
                    { "type": "image", "id": "hero_svg", "src": HERO_SVG, "width": 72, "height": 56 },
                    {
                        "type": "col",
                        "gap": "xs",
                        "style": { "flex": 1 },
                        "children": [
                            { "type": "text", "text": "图文混排与等宽代码", "size": "md", "weight": "bold" },
                            { "type": "text", "text": "GET /v1/models -> 200 OK (42ms)", "mono": true, "size": "xs", "tone": "primary" },
                            {
                                "type": "row",
                                "gap": "sm",
                                "align": "center",
                                "children": [
                                    { "type": "icon", "name": "sparkles", "size": 14, "tone": "primary" },
                                    { "type": "icon", "name": "globe", "size": 14, "tone": "success" },
                                    { "type": "icon", "name": "copy", "size": 14, "tone": "muted" },
                                    { "type": "icon", "name": "pin", "size": 14, "tone": "warning" }
                                ]
                            }
                        ]
                    }
                ]
            }
        ]
    });

    let doc: ResultCardDoc = serde_json::from_value(json!({
        "title": "UI 引擎 · 全组件演练",
        "header": {
            "type": "row",
            "align": "center",
            "gap": "sm",
            "children": [
                { "type": "icon", "name": "sparkles", "size": 16, "tone": "primary" },
                { "type": "text", "text": "18 原语 · 零构建声明式 UI", "weight": "semibold", "size": "sm" },
                { "type": "spacer" },
                {
                    "type": "button",
                    "id": "hdr_toast",
                    "label": "Toast",
                    "variant": "secondary",
                    "on": {
                        "press": {
                            "toast": { "message": "配置已同步至本地存储", "tone": "success", "durationMs": 4000 }
                        }
                    }
                },
                {
                    "type": "button",
                    "id": "hdr_push",
                    "label": "详情页 →",
                    "variant": "primary",
                    "action": "open_detail"
                }
            ]
        },
        "blocks": [
            {
                "type": "tabs",
                "id": "showcase_tabs",
                "value": "list",
                "variant": "segmented",
                "tabs": [tab_list, tab_controls, tab_content]
            }
        ],
        "footer": {
            "type": "row",
            "align": "center",
            "gap": "sm",
            "children": [
                { "type": "text", "text": "↑↓ 导航 · Enter 进入详情 · Esc 返回", "size": "xs", "tone": "muted" },
                { "type": "spacer" },
                {
                    "type": "button",
                    "id": "ftr_confirm",
                    "label": "弹出确认框",
                    "variant": "secondary",
                    "on": {
                        "press": {
                            "confirm": {
                                "title": "确认提交变更？",
                                "message": "将同步应用当前所有组件配置。",
                                "confirmLabel": "立即提交",
                                "cancelLabel": "取消"
                            },
                            "action": "submitted"
                        }
                    }
                }
            ]
        }
    }))
    .expect("valid ui_engine showcase card doc");

    let sess = CardSessionHandle::new(TEST_WINDOW_ID, doc);
    let seq = stored(0_u64);

    let cbs = {
        let sess_ev = sess.clone();
        CardCallbacks {
            on_event_for_view: Rc::new(move |vid, vgen, _src, ev| {
                if ev.action.as_deref() == Some("open_detail") {
                    let sub: ResultCardDoc = serde_json::from_value(json!({
                        "title": "详情子页面 · ViewStack",
                        "blocks": [
                            {
                                "type": "markdown",
                                "text": "### ViewStack 二级详情页\n从列表项或顶部按钮推入的新页面，下层页面状态、筛选词与表单输入均被完整保留。"
                            },
                            {
                                "type": "group",
                                "id": "sub_meta",
                                "title": "运行时状态快照",
                                "collapsible": true,
                                "status": "ok",
                                "children": [
                                    { "type": "text", "text": "事务模式：Atomic（失败全回滚）", "size": "sm" },
                                    { "type": "text", "text": "渲染路径：NSH Keyed Each + 扁平 NodeKey", "size": "sm", "tone": "muted" },
                                    { "type": "progress", "id": "sub_prog", "value": 1.0, "label": "同步状态 100%", "tone": "success" }
                                ]
                            },
                            {
                                "type": "row",
                                "align": "center",
                                "gap": "sm",
                                "children": [
                                    {
                                        "type": "button",
                                        "id": "sub_back",
                                        "label": "← 返回上一页",
                                        "variant": "secondary",
                                        "on": { "press": { "pop": true } }
                                    },
                                    {
                                        "type": "button",
                                        "id": "sub_toast",
                                        "label": "触发 Toast",
                                        "variant": "primary",
                                        "on": {
                                            "press": {
                                                "toast": { "message": "详情页同步完成", "tone": "success", "durationMs": 4000 }
                                            }
                                        }
                                    }
                                ]
                            }
                        ]
                    }))
                    .expect("valid showcase detail subview");
                    let next_seq = seq
                        .try_with(|s| {
                            *s += 1;
                            *s
                        })
                        .unwrap_or(1);
                    sess_ev.apply_envelope(UiEnvelope {
                        window_id: TEST_WINDOW_ID,
                        view_id: vid,
                        generation: vgen,
                        execution_id: TEST_EXEC_ID,
                        sequence: next_seq,
                        update: UiUpdate::single_op(UiOp::PushView { doc: Box::new(sub) }),
                        single_entry_ignore_missing: false,
                    });
                }
            }),
            ..Default::default()
        }
    };

    let content = move || {
        let s_back_vis = sess.clone();
        let s_back_act = sess.clone();
        let s_title = sess.clone();
        let s_depth = sess.clone();
        view()
            .flex_1()
            .w_full()
            .h_full()
            .bg(move || theme().background)
            .p(px(14.0))
            .gap(px(10.0))
            .child(
                view()
                    .w_full()
                    .h(px(40.0))
                    .px(px(10.0))
                    .rounded(px(10.0))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(when(
                        move || s_back_vis.stack_depth_sig.get() > 1,
                        move || {
                            let s_pop = s_back_act.clone();
                            button()
                                .test_id("showcase-nav-back")
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(move || theme().border)
                                .bg(move || theme().secondary)
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.opacity(0.85))
                                .on_press(move || {
                                    let _ = s_pop.pop_view_user();
                                })
                                .child(icon(IconName::ChevronLeft, 14.0, 2.0, move || {
                                    theme().foreground
                                }))
                        },
                    ))
                    .child(
                        view()
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(6.0))
                            .bg(move || theme().primary)
                            .items_center()
                            .justify_center()
                            .child(icon(IconName::Sparkles, 12.0, 2.0, rgb(0xFFFFFF))),
                    )
                    .child(
                        text(move || {
                            s_title
                                .top_meta_sig
                                .get()
                                .title
                                .filter(|t| !t.trim().is_empty())
                                .unwrap_or_else(|| "MioClip UI 引擎".to_owned())
                        })
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || theme().foreground)
                        .number_of_lines(1),
                    )
                    .child(
                        view()
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded_full()
                            .bg(move || theme().secondary)
                            .child(
                                text(move || format!("层级 {}/4", s_depth.stack_depth_sig.get()))
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || theme().secondary_foreground),
                            ),
                    )
                    .child(view().flex_1())
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(icon(IconName::Pin, 13.0, 1.8, move || {
                                theme().muted_foreground
                            }))
                            .child(icon(IconName::Settings, 13.0, 1.8, move || {
                                theme().muted_foreground
                            })),
                    ),
            )
            .child(
                view()
                    .w_full()
                    .flex_1()
                    .p(px(12.0))
                    .rounded(px(12.0))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .shadow_md()
                    .child(
                        render_card_session(
                            sess.clone(),
                            String::new(),
                            false,
                            Some(640.0),
                            cbs.clone(),
                        )
                        .flex_1(),
                    ),
            )
    };

    app_window()
        .id("main")
        .kind(WindowKind::Normal)
        .title("MioClip UI 引擎 · 全组件演练场")
        .default_size(size(px(560.0), px(740.0)))
        .default_position(WindowPosition::Center)
        .open(true)
        .content(content)
}

fn installed_extension_main_js(pkg_dir: &str) -> Option<std::path::PathBuf> {
    let path = mioclip_runtime::settings::extensions_dir()?
        .join(pkg_dir)
        .join("main.js");
    path.is_file().then_some(path)
}

/// Builds a standalone real-window preview of the 6-engine `Multi-Engine Translate`
/// extension (STranslate-style floating card + unified custom settings UI running
/// the actual installed `main.js` inside an isolated temporary storage directory).
pub fn multi_translate_showcase_window() -> impl IntoElement {
    let source_code =
        installed_extension_main_js("pkg-com.mioclip.extension.multi-translate.mioclipext")
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
    let script_src = mioclip_ext::model::ScriptSource::Inline(source_code);
    let tmp_root = std::env::temp_dir().join("mioclip-mt-showcase");
    let local_dir = tmp_root.join("local");
    let sync_dir = tmp_root.join("sync");
    let data_dir = tmp_root.join("data");
    let _ = std::fs::remove_dir_all(&tmp_root);
    let ext_id = "com.mioclip.extension.multi-translate".to_owned();

    let build_card_doc = || -> ResultCardDoc {
        serde_json::from_value(json!({
            "frameless": true,
            "width": 440,
            "maxHeight": 580,
            "title": "多引擎划词翻译",
            "state": { "mode": "translate", "query": "start", "from": "auto", "to": "zh-CN" },
            "styles": {
                "examTag": {
                    "fontSize": 10.5,
                    "color": { "light": "#5C5C62", "dark": "#C7C7CC" },
                    "bg": { "light": "#0000000D", "dark": "#FFFFFF14" },
                    "padding": [1, 6],
                    "radius": 5
                }
            },
            "header": {
                "type": "col",
                "gap": "xs",
                "children": [
                    {
                        "type": "input",
                        "id": "query",
                        "value": "start",
                        "variant": "ghost",
                        "placeholder": "输入要翻译的文本，按回车查询…"
                    },
                    {
                        "type": "row",
                        "gap": "xs",
                        "align": "center",
                        "children": [
                            { "type": "select", "id": "from", "value": "auto", "variant": "ghost", "options": [{ "label": "自动检测", "value": "auto" }, { "label": "English", "value": "en" }] },
                            { "type": "text", "text": "→", "tone": "muted", "size": "xs" },
                            { "type": "select", "id": "to", "value": "zh-CN", "variant": "ghost", "options": [{ "label": "中文（简体）", "value": "zh-CN" }, { "label": "English", "value": "en" }] },
                            { "type": "spacer" },
                            { "type": "button", "icon": "volume2", "tooltip": "朗读输入" },
                            { "type": "button", "icon": "copy", "tooltip": "复制输入" },
                            { "type": "divider", "vertical": true },
                            { "type": "button", "icon": "x", "tooltip": "清空" },
                            { "type": "button", "id": "open_cfg", "icon": "settings", "tooltip": "翻译引擎与排序设置", "action": "open_settings" }
                        ]
                    }
                ]
            },
            "blocks": [
                {
                    "type": "group",
                    "id": "microsoft",
                    "title": "微软翻译",
                    "collapsible": true,
                    "status": "ok",
                    "children": [
                        { "type": "text", "text": "开始", "size": "md" },
                        { "type": "row", "gap": "xs", "children": [{ "type": "button", "icon": "volume2" }, { "type": "button", "icon": "copy" }] }
                    ]
                },
                {
                    "type": "group",
                    "id": "google",
                    "title": "Google 翻译",
                    "collapsible": true,
                    "status": "ok",
                    "children": [
                        { "type": "text", "text": "开始", "size": "md" },
                        { "type": "row", "gap": "xs", "children": [{ "type": "button", "icon": "volume2" }, { "type": "button", "icon": "copy" }] }
                    ]
                },
                {
                    "type": "group",
                    "id": "bilibili",
                    "title": "Bilibili 翻译",
                    "collapsible": true,
                    "status": "ok",
                    "children": [
                        { "type": "text", "text": "开始；启动；着手", "size": "md" },
                        { "type": "row", "gap": "xs", "children": [{ "type": "button", "icon": "volume2" }, { "type": "button", "icon": "copy" }] }
                    ]
                },
                {
                    "type": "group",
                    "id": "youdao",
                    "title": "有道词典",
                    "collapsible": true,
                    "status": "ok",
                    "children": [
                        { "type": "text", "text": "start", "size": "lg", "weight": "semibold" },
                        { "type": "row", "gap": "xs", "wrap": true, "children": [
                            { "type": "text", "text": "中考", "style": "examTag" },
                            { "type": "text", "text": "高考", "style": "examTag" },
                            { "type": "text", "text": "CET4", "style": "examTag" },
                            { "type": "text", "text": "考研", "style": "examTag" }
                        ] },
                        { "type": "row", "gap": "xs", "align": "center", "children": [
                            { "type": "text", "text": "英 /stɑːt/", "tone": "muted", "size": "xs" },
                            { "type": "button", "icon": "volume2" },
                            { "type": "text", "text": "美 /stɑːrt/", "tone": "muted", "size": "xs" },
                            { "type": "button", "icon": "volume2" }
                        ] },
                        { "type": "row", "gap": "xs", "align": "start", "children": [
                            { "type": "text", "text": "v.", "tone": "muted", "size": "xs", "style": { "minWidth": 26 } },
                            { "type": "text", "text": "开始，着手；（使）发生；发动，启动；创办，开办；出发", "size": "sm", "style": { "flex": 1 } }
                        ] },
                        { "type": "row", "gap": "xs", "align": "start", "children": [
                            { "type": "text", "text": "n.", "tone": "muted", "size": "xs", "style": { "minWidth": 26 } },
                            { "type": "text", "text": "开始，开端；启程，启动；比赛，上场；突然一惊", "size": "sm", "style": { "flex": 1 } }
                        ] },
                        { "type": "divider" },
                        { "type": "text", "text": "例句", "tone": "muted", "size": "xs" },
                        { "type": "text", "text": "It was a chance to start afresh.", "size": "sm" },
                        { "type": "text", "text": "这是个重新开始的机会。", "tone": "muted", "size": "xs" }
                    ]
                }
            ]
        }))
        .expect("valid mt card doc")
    };

    let sess = CardSessionHandle::new(TEST_WINDOW_ID, build_card_doc());
    let seq = stored(0_u64);
    let exec_seq = stored(1_u64);
    let card_doc_snapshot = build_card_doc();

    let cbs = {
        let sess_ev = sess.clone();
        let src_ev = script_src.clone();
        let l_dir = local_dir.clone();
        let s_dir = sync_dir.clone();
        let d_dir = data_dir.clone();
        let eid = ext_id.clone();
        CardCallbacks {
            on_event_for_view: Rc::new(move |vid, vgen, _src, ev| {
                let next_seq = |s: &Stored<u64>| {
                    s.try_with(|n| {
                        *n += 1;
                        *n
                    })
                    .unwrap_or(1)
                };
                let exec_id = ExecutionId(next_seq(&exec_seq));
                sess_ev.ensure_execution_registered(exec_id, vid, vgen);
                if ev.action.as_deref() == Some("open_settings") {
                    let opts = std::collections::HashMap::new();
                    let inv = mioclip_exec::Invocation {
                        full_text: "start",
                        matched: "start",
                        html: None,
                        markdown: None,
                        options: &opts,
                        boolean_options: None,
                        number_options: None,
                        item: None,
                        modifiers: mioclip_ext::keycombo::Modifiers::default(),
                        can_paste: false,
                        can_cut: false,
                        app_name: "",
                        process: "",
                        copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
                        paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
                        paste_settle_ms: None,
                    };
                    if let Ok(mioclip_exec::Effect::ShowCard(doc)) =
                        mioclip_exec::with_extension_scope(
                            Some(l_dir.clone()),
                            Some(s_dir.clone()),
                            Some(d_dir.clone()),
                            eid.clone(),
                            || {
                                mioclip_exec::module_rt::execute_module_settings_ui(
                                    &src_ev, None, None, None, &inv,
                                )
                            },
                        )
                    {
                        sess_ev.apply_envelope(UiEnvelope {
                            window_id: TEST_WINDOW_ID,
                            view_id: vid,
                            generation: vgen,
                            execution_id: exec_id,
                            sequence: next_seq(&seq),
                            update: UiUpdate::Replace { doc },
                            single_entry_ignore_missing: false,
                        });
                    }
                    return;
                }
                if ev.action.as_deref() == Some("apply_and_back") {
                    sess_ev.apply_envelope(UiEnvelope {
                        window_id: TEST_WINDOW_ID,
                        view_id: vid,
                        generation: vgen,
                        execution_id: exec_id,
                        sequence: next_seq(&seq),
                        update: UiUpdate::Replace {
                            doc: Box::new(card_doc_snapshot.clone()),
                        },
                        single_entry_ignore_missing: false,
                    });
                    return;
                }
                let opts = std::collections::HashMap::new();
                let inv = mioclip_exec::Invocation {
                    full_text: "start",
                    matched: "start",
                    html: None,
                    markdown: None,
                    options: &opts,
                    boolean_options: None,
                    number_options: None,
                    item: None,
                    modifiers: mioclip_ext::keycombo::Modifiers::default(),
                    can_paste: false,
                    can_cut: false,
                    app_name: "",
                    process: "",
                    copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
                    paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
                    paste_settle_ms: None,
                };
                let updates = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
                let u_cb = std::sync::Arc::clone(&updates);
                let _ = mioclip_exec::with_extension_scope(
                    Some(l_dir.clone()),
                    Some(s_dir.clone()),
                    Some(d_dir.clone()),
                    eid.clone(),
                    || {
                        mioclip_exec::with_live_card(
                            std::sync::Arc::new(move |upd, ign| {
                                u_cb.lock().unwrap().push((upd, ign));
                            }),
                            || {
                                mioclip_exec::module_rt::execute_module_settings_ui(
                                    &src_ev,
                                    None,
                                    Some(&ev),
                                    None,
                                    &inv,
                                )
                            },
                        )
                    },
                );
                let collected = std::mem::take(&mut *updates.lock().unwrap());
                for (upd, ign) in collected {
                    sess_ev.apply_envelope(UiEnvelope {
                        window_id: TEST_WINDOW_ID,
                        view_id: vid,
                        generation: vgen,
                        execution_id: exec_id,
                        sequence: next_seq(&seq),
                        update: upd,
                        single_entry_ignore_missing: ign,
                    });
                }
            }),
            ..Default::default()
        }
    };

    let content = move || {
        let s_back_vis = sess.clone();
        let s_back_title = sess.clone();
        let s_back_act = sess.clone();
        let sess_render = sess.clone();
        let cbs_render = cbs.clone();
        view()
            .flex_1()
            .w_full()
            .h_full()
            .bg(move || theme().background)
            .p(px(12.0))
            .child(
                view()
                    .w_full()
                    .flex_1()
                    .p(px(12.0))
                    .gap(px(8.0))
                    .rounded(px(12.0))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .shadow_md()
                    .child(when(
                        move || s_back_vis.stack_depth_sig.get() > 1,
                        move || {
                            let s_pop = s_back_act.clone();
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    nsh_base::button()
                                        .test_id("ext-custom-settings-back")
                                        .h(px(24.0))
                                        .px(px(8.0))
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .bg(AdaptiveColor::new(
                                            rgb(0xFFFFFF).opacity(0.82),
                                            rgb(0xFFFFFF).opacity(0.08),
                                        ))
                                        .hover(|s| {
                                            s.bg(AdaptiveColor::new(
                                                rgb(0x000000).opacity(0.06),
                                                rgb(0xFFFFFF).opacity(0.14),
                                            ))
                                        })
                                        .active(|s| s.opacity(0.80))
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(4.0))
                                        .on_press(move || {
                                            let _ = s_pop.pop_view_user();
                                        })
                                        .child(crate::ui::icons::icon(
                                            crate::ui::icons::IconName::ChevronLeft,
                                            13.0,
                                            1.9,
                                            crate::ui::surface::text_primary,
                                        ))
                                        .child(
                                            text("返回")
                                                .text_size(px(12.0))
                                                .text_color(crate::ui::surface::text_primary),
                                        ),
                                )
                                .child(when(
                                    move || {
                                        s_back_title.top_meta_sig.with(|m| {
                                            m.title.as_deref().is_some_and(|t| !t.is_empty())
                                        })
                                    },
                                    move || {
                                        text(move || {
                                            s_back_title
                                                .top_meta_sig
                                                .with(|m| m.title.clone().unwrap_or_default())
                                        })
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(crate::ui::surface::text_primary)
                                        .number_of_lines(1)
                                    },
                                ))
                        },
                    ))
                    .child(
                        render_card_session(
                            sess_render,
                            "start".to_owned(),
                            false,
                            Some(640.0),
                            cbs_render,
                        )
                        .flex_1(),
                    ),
            )
    };

    app_window()
        .id("main")
        .kind(WindowKind::Normal)
        .title("MioClip · 多引擎划词翻译 & 自定义设置")
        .default_size(size(px(480.0), px(680.0)))
        .default_position(WindowPosition::Center)
        .open(true)
        .content(content)
}

/// Real-host visual/interaction showcase for the installed `english-notebook`
/// extension (Issue #10: custom settings UI, reorderable AI commands, DPAPI secret
/// storage, local JSONL recall/compare review notebook, and offline exports).
pub fn english_notebook_showcase_window() -> impl IntoElement {
    let source_code =
        installed_extension_main_js("pkg-com.mioclip.extension.english-notebook.mioclipext")
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
    let script_src = mioclip_ext::model::ScriptSource::Inline(source_code);
    let tmp_root = std::env::temp_dir().join("mioclip-en-notebook-showcase");
    let local_dir = tmp_root.join("local");
    let sync_dir = tmp_root.join("sync");
    let secret_dir = tmp_root.join("secret_storage");
    let data_dir = tmp_root.join("data");
    let _ = std::fs::remove_dir_all(&tmp_root);
    let ext_id = "com.mioclip.extension.english-notebook".to_owned();

    // Seed two realistic JSONL entries into the extension's isolated dataDir.
    let ext_data = mioclip_exec::storage::extension_data_dir(&data_dir, &ext_id);
    let _ = std::fs::create_dir_all(&ext_data);
    let seeded_jsonl = format!(
        "{}\n{}\n",
        json!({
            "id": "nb_seed_1",
            "text": "ephemeral",
            "result": "`/ɪˈfem.ər.əl/` · adj. 短暂的；转瞬即逝的\n\n- *Fame in the social media era is often ephemeral.*  \n  社交媒体时代的名声往往转瞬即逝。",
            "service": "openai",
            "command": "词解",
            "app": "VS Code",
            "createdAt": "2026-12-25 14:20:00"
        }),
        json!({
            "id": "nb_seed_2",
            "text": "Notwithstanding the initial skepticism, the experiment succeeded.",
            "result": "**主干**：the experiment succeeded.\n\n**译文**：尽管最初存在怀疑，实验还是成功了。",
            "service": "deepl",
            "command": "长难句",
            "app": "Chrome",
            "createdAt": "2026-12-25 14:35:00"
        })
    );
    let _ = std::fs::write(ext_data.join("notebook.jsonl"), seeded_jsonl);
    let seeded_md = "# 英语学习本\n\n- 同步时间：2026-12-25 14:35:00\n- 条目总数：2\n\n## 1. Notwithstanding the initial skepticism, the experiment succeeded.\n> 2026-12-25 14:35:00 · deepl · 长难句 · Chrome\n\n**主干**：the experiment succeeded.\n\n**译文**：尽管最初存在怀疑，实验还是成功了。\n\n---\n\n## 2. ephemeral\n> 2026-12-25 14:20:00 · openai · 词解 · VS Code\n\n`/ɪˈfem.ər.əl/` · adj. 短暂的；转瞬即逝的\n\n- *Fame in the social media era is often ephemeral.*  \n  社交媒体时代的名声往往转瞬即逝。\n\n---\n";
    let _ = std::fs::write(ext_data.join("EnglishNotebook.md"), seeded_md);

    let opts = std::collections::HashMap::new();
    let inv = mioclip_exec::Invocation {
        full_text: "ephemeral",
        matched: "ephemeral",
        html: None,
        markdown: None,
        options: &opts,
        boolean_options: None,
        number_options: None,
        item: None,
        modifiers: mioclip_ext::keycombo::Modifiers::default(),
        can_paste: false,
        can_cut: false,
        app_name: "VS Code",
        process: "Code.exe",
        copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
        paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
        paste_settle_ms: None,
    };

    let init_doc = match mioclip_exec::with_extension_scope_full(
        Some(local_dir.clone()),
        Some(sync_dir.clone()),
        Some(secret_dir.clone()),
        Some(data_dir.clone()),
        ext_id.clone(),
        || mioclip_exec::module_rt::execute_module_settings_ui(&script_src, None, None, None, &inv),
    ) {
        Ok(mioclip_exec::Effect::ShowCard(doc)) => *doc,
        _ => serde_json::from_value(json!({
            "title": "英语学习本设置",
            "blocks": [{ "type": "text", "text": "未能加载 english-notebook/main.js", "tone": "danger" }]
        }))
        .expect("fallback doc"),
    };

    let sess = CardSessionHandle::new(TEST_WINDOW_ID, init_doc);
    let seq = stored(0_u64);
    let exec_seq = stored(1_u64);

    let cbs = {
        let sess_ev = sess.clone();
        let src_ev = script_src.clone();
        let l_dir = local_dir.clone();
        let s_dir = sync_dir.clone();
        let sec_dir = secret_dir.clone();
        let d_dir = data_dir.clone();
        let eid = ext_id.clone();
        CardCallbacks {
            on_event_for_view: Rc::new(move |vid, vgen, _src, ev| {
                let next_seq = |s: &Stored<u64>| {
                    s.try_with(|n| {
                        *n += 1;
                        *n
                    })
                    .unwrap_or(1)
                };
                let exec_id = ExecutionId(next_seq(&exec_seq));
                sess_ev.ensure_execution_registered(exec_id, vid, vgen);
                let opts = std::collections::HashMap::new();
                let inv = mioclip_exec::Invocation {
                    full_text: "ephemeral",
                    matched: "ephemeral",
                    html: None,
                    markdown: None,
                    options: &opts,
                    boolean_options: None,
                    number_options: None,
                    item: None,
                    modifiers: mioclip_ext::keycombo::Modifiers::default(),
                    can_paste: false,
                    can_cut: false,
                    app_name: "VS Code",
                    process: "Code.exe",
                    copy_shortcut: mioclip_core::manifest::CopyShortcut::default(),
                    paste_shortcut: mioclip_core::manifest::PasteShortcut::default(),
                    paste_settle_ms: None,
                };
                let updates = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
                let u_cb = std::sync::Arc::clone(&updates);
                let _ = mioclip_exec::with_extension_scope_full(
                    Some(l_dir.clone()),
                    Some(s_dir.clone()),
                    Some(sec_dir.clone()),
                    Some(d_dir.clone()),
                    eid.clone(),
                    || {
                        mioclip_exec::with_live_card(
                            std::sync::Arc::new(move |upd, ign| {
                                u_cb.lock().unwrap().push((upd, ign));
                            }),
                            || {
                                mioclip_exec::module_rt::execute_module_settings_ui(
                                    &src_ev,
                                    None,
                                    Some(&ev),
                                    None,
                                    &inv,
                                )
                            },
                        )
                    },
                );
                let collected = std::mem::take(&mut *updates.lock().unwrap());
                for (upd, ign) in collected {
                    sess_ev.apply_envelope(UiEnvelope {
                        window_id: TEST_WINDOW_ID,
                        view_id: vid,
                        generation: vgen,
                        execution_id: exec_id,
                        sequence: next_seq(&seq),
                        update: upd,
                        single_entry_ignore_missing: ign,
                    });
                }
            }),
            ..Default::default()
        }
    };

    let content = move || {
        let s_back_vis = sess.clone();
        let s_back_title = sess.clone();
        let s_back_act = sess.clone();
        let sess_render = sess.clone();
        let cbs_render = cbs.clone();
        view()
            .flex_1()
            .w_full()
            .h_full()
            .bg(move || theme().background)
            .p(px(12.0))
            .child(
                view()
                    .w_full()
                    .flex_1()
                    .p(px(12.0))
                    .gap(px(8.0))
                    .rounded(px(12.0))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .shadow_md()
                    .child(when(
                        move || s_back_vis.stack_depth_sig.get() > 1,
                        move || {
                            let s_pop = s_back_act.clone();
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    nsh_base::button()
                                        .test_id("ext-custom-settings-back")
                                        .h(px(24.0))
                                        .px(px(8.0))
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .bg(AdaptiveColor::new(
                                            rgb(0xFFFFFF).opacity(0.82),
                                            rgb(0xFFFFFF).opacity(0.08),
                                        ))
                                        .hover(|s| {
                                            s.bg(AdaptiveColor::new(
                                                rgb(0x000000).opacity(0.06),
                                                rgb(0xFFFFFF).opacity(0.14),
                                            ))
                                        })
                                        .active(|s| s.opacity(0.80))
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(4.0))
                                        .on_press(move || {
                                            let _ = s_pop.pop_view_user();
                                        })
                                        .child(crate::ui::icons::icon(
                                            crate::ui::icons::IconName::ChevronLeft,
                                            13.0,
                                            1.9,
                                            crate::ui::surface::text_primary,
                                        ))
                                        .child(
                                            text("返回")
                                                .text_size(px(12.0))
                                                .text_color(crate::ui::surface::text_primary),
                                        ),
                                )
                                .child(when(
                                    move || {
                                        s_back_title.top_meta_sig.with(|m| {
                                            m.title.as_deref().is_some_and(|t| !t.is_empty())
                                        })
                                    },
                                    move || {
                                        text(move || {
                                            s_back_title
                                                .top_meta_sig
                                                .with(|m| m.title.clone().unwrap_or_default())
                                        })
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(crate::ui::surface::text_primary)
                                        .number_of_lines(1)
                                    },
                                ))
                        },
                    ))
                    .child(
                        render_card_session(
                            sess_render,
                            "ephemeral".to_owned(),
                            false,
                            Some(640.0),
                            cbs_render,
                        )
                        .flex_1(),
                    ),
            )
    };

    app_window()
        .id("main")
        .kind(WindowKind::Normal)
        .title("MioClip · 英语学习本")
        .default_size(size(px(540.0), px(700.0)))
        .default_position(WindowPosition::Center)
        .open(true)
        .content(content)
}

/// Real-host visual/interaction showcase for `ui.menu` dropdown, drop-up, and
/// viewport-edge auto-flipping action menus.
pub fn ui_menu_showcase_window() -> impl IntoElement {
    let init_doc: ResultCardDoc = serde_json::from_value(json!({
        "title": "ui.menu 实机测试",
        "blocks": [
            {
                "type": "row",
                "gap": "sm",
                "align": "center",
                "children": [
                    { "type": "text", "text": "顶部工具栏", "weight": "semibold", "size": "sm" },
                    { "type": "spacer" },
                    {
                        "type": "menu",
                        "id": "menu_top",
                        "label": "强制上拉",
                        "placement": "top",
                        "align": "end",
                        "items": [
                            { "id": "pin", "label": "置顶窗口", "icon": "pin", "action": "menu_pin" },
                            { "id": "sync", "label": "立即同步", "icon": "refresh", "action": "menu_sync" }
                        ]
                    },
                    {
                        "type": "menu",
                        "id": "menu_bottom",
                        "placement": "bottom",
                        "align": "end",
                        "tooltip": "更多操作",
                        "items": [
                            { "id": "export", "label": "导出 Markdown", "icon": "download", "action": "menu_export" },
                            { "id": "copy", "label": "复制摘要", "icon": "copy", "action": "menu_copy" },
                            { "divider": true },
                            {
                                "id": "reset",
                                "label": "恢复默认",
                                "icon": "rotateCcw",
                                "tone": "danger",
                                "action": "menu_reset",
                                "confirm": {
                                    "title": "确认恢复默认？",
                                    "message": "将重置当前示例状态。",
                                    "confirmLabel": "恢复默认",
                                    "cancelLabel": "取消"
                                }
                            }
                        ]
                    }
                ]
            },
            { "type": "divider" },
            { "type": "text", "id": "menu_status", "text": "等待点击菜单项", "tone": "muted", "size": "sm" },
            { "type": "spacer", "size": 240 },
            { "type": "divider" },
            {
                "type": "row",
                "gap": "sm",
                "align": "center",
                "children": [
                    {
                        "type": "menu",
                        "id": "menu_auto_bottom",
                        "label": "底部自动翻转",
                        "placement": "auto",
                        "align": "start",
                        "items": [
                            { "id": "a1", "label": "查看详情", "icon": "info", "action": "auto_a1" },
                            { "id": "a2", "label": "编辑配置", "icon": "settings", "action": "auto_a2" },
                            { "id": "a3", "label": "打开目录", "icon": "folder", "action": "auto_a3" },
                            { "divider": true },
                            { "id": "a4", "label": "清空日志", "icon": "trash", "tone": "danger", "action": "auto_a4" },
                            { "id": "a5", "label": "关闭面板", "icon": "x", "action": "auto_a5" }
                        ]
                    },
                    { "type": "spacer" },
                    { "type": "text", "text": "靠近窗口底部，auto 应自动向上展开", "tone": "muted", "size": "xs" }
                ]
            }
        ]
    }))
    .expect("valid ui_menu showcase doc");

    let sess = CardSessionHandle::new(TEST_WINDOW_ID, init_doc);
    let seq = stored(0_u64);
    let exec_seq = stored(1_u64);

    let cbs = {
        let sess_ev = sess.clone();
        CardCallbacks {
            on_event_for_view: Rc::new(move |vid, vgen, _src, ev| {
                let next_seq = |s: &Stored<u64>| {
                    s.try_with(|n| {
                        *n += 1;
                        *n
                    })
                    .unwrap_or(1)
                };
                let exec_id = ExecutionId(next_seq(&exec_seq));
                sess_ev.ensure_execution_registered(exec_id, vid, vgen);
                let action_name = ev.action.as_deref().unwrap_or("");
                let upd = UiUpdate::single_op(UiOp::PatchNode {
                    id: "menu_status".to_owned(),
                    patch: Box::new(
                        serde_json::from_value(json!({
                            "text": format!("已执行：{action_name}")
                        }))
                        .expect("patch"),
                    ),
                });
                sess_ev.apply_envelope(UiEnvelope {
                    window_id: TEST_WINDOW_ID,
                    view_id: vid,
                    generation: vgen,
                    execution_id: exec_id,
                    sequence: next_seq(&seq),
                    update: upd,
                    single_entry_ignore_missing: false,
                });
            }),
            ..Default::default()
        }
    };

    let content = move || {
        view()
            .flex_1()
            .w_full()
            .h_full()
            .bg(move || theme().background)
            .p(px(12.0))
            .child(
                view()
                    .w_full()
                    .flex_1()
                    .p(px(12.0))
                    .rounded(px(12.0))
                    .bg(move || theme().card)
                    .border_1()
                    .border_color(move || theme().border)
                    .shadow_md()
                    .child(render_card_session(
                        sess.clone(),
                        String::new(),
                        false,
                        None,
                        cbs.clone(),
                    )),
            )
    };

    app_window()
        .id("main")
        .kind(WindowKind::Normal)
        .title("MioClip · ui.menu 实机测试")
        .default_size(size(px(560.0), px(440.0)))
        .default_position(WindowPosition::Center)
        .open(true)
        .content(content)
}
