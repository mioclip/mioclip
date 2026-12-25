//! Standalone Windows M0 prototype window for manual verification of
//! R06 (Chinese IME composition), R05 (text selection), R07 (scroll hold),
//! R10 (dynamic Visible -> KeepSpace -> Collapse -> Visible), and R01–R09
//! keyed `each()` identity/lifecycle behavior.
//!
//! Run:
//!   cargo run -p mioclip-app --example ui_engine_m0_prototype --release

#[cfg(target_os = "windows")]
mod windows_proto {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use nsh_base::{MarkdownOptions, TextViewLinks, button, text_view};
    use nsh_core::{
        element::{ScrollEvent, Selection, input},
        geometry::Point,
        prelude::*,
    };

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    struct NodeKey(u64);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum VisMode {
        Visible,
        KeepSpace,
        Collapse,
    }

    impl VisMode {
        fn next(self) -> Self {
            match self {
                Self::Visible => Self::KeepSpace,
                Self::KeepSpace => Self::Collapse,
                Self::Collapse => Self::Visible,
            }
        }

        fn label(self) -> &'static str {
            match self {
                Self::Visible => "Visible",
                Self::KeepSpace => "KeepSpace",
                Self::Collapse => "Collapse",
            }
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    enum ProtoKind {
        Message(String),
        Input { value: String },
        Markdown(String),
    }

    #[derive(Default, Clone, PartialEq)]
    struct Telemetry {
        total_mounts: usize,
        live_mounts: usize,
        unmounts: usize,
        scroll_mounts: usize,
        existing_remounts: usize,
        input_focused: bool,
        selection: Option<(u32, u32)>,
        scroll_y: f32,
        last_op_ms: f64,
        last_action: String,
        streaming: bool,
    }

    struct SharedCounters {
        total_mounts: usize,
        live_mounts: usize,
        unmounts: usize,
        scroll_mounts: usize,
        mounts_per_key: HashMap<NodeKey, usize>,
    }

    impl SharedCounters {
        fn existing_remounts(&self) -> usize {
            self.mounts_per_key
                .values()
                .filter(|&&c| c > 1)
                .map(|&c| c - 1)
                .sum()
        }
    }

    struct DropGuard {
        counters: Arc<Mutex<SharedCounters>>,
        telemetry: Signal<Telemetry>,
    }

    impl Drop for DropGuard {
        fn drop(&mut self) {
            let snap = {
                let mut c = self.counters.lock().unwrap();
                c.live_mounts = c.live_mounts.saturating_sub(1);
                c.unmounts += 1;
                (
                    c.total_mounts,
                    c.live_mounts,
                    c.unmounts,
                    c.existing_remounts(),
                )
            };
            if let Some(mut cur) = untracked(|| self.telemetry.try_get()) {
                cur.total_mounts = snap.0;
                cur.live_mounts = snap.1;
                cur.unmounts = snap.2;
                cur.existing_remounts = snap.3;
                let _ = self.telemetry.try_set(cur);
            }
        }
    }

    #[component]
    fn PrototypeApp() -> impl IntoElement {
        let counters = Arc::new(Mutex::new(SharedCounters {
            total_mounts: 0,
            live_mounts: 0,
            unmounts: 0,
            scroll_mounts: 0,
            mounts_per_key: HashMap::new(),
        }));
        let telemetry = signal(Telemetry {
            last_action: "已初始化 100 条消息 + 可编辑输入框 + 流式 Markdown".to_owned(),
            ..Telemetry::default()
        });
        let next_key = stored(1u64);
        let seq = stored(100u64);
        let order = signal(Vec::<NodeKey>::new());
        let nodes: Stored<HashMap<NodeKey, Signal<ProtoKind>>> = stored(HashMap::new());
        let id_to_key: Stored<HashMap<String, NodeKey>> = stored(HashMap::new());
        let recreate_log = signal(String::from("—"));
        let streaming_active = signal(false);
        let vis_mode = signal(VisMode::Visible);
        let input_ref_slot: Stored<Option<ElementRef>> = stored(None);
        let scroll_ref_slot: Stored<Option<ElementRef>> = stored(None);

        let alloc_key = move || {
            next_key
                .try_with(|n| {
                    let c = *n;
                    *n += 1;
                    NodeKey(c)
                })
                .unwrap_or(NodeKey(0))
        };

        let seed = move || {
            let mut ord = Vec::with_capacity(102);
            let mut map = HashMap::new();
            let mut ids = HashMap::new();
            let inp_k = alloc_key();
            let md_k = alloc_key();
            for i in 0..100 {
                let k = alloc_key();
                ord.push(k);
                map.insert(k, signal(ProtoKind::Message(format!("Message #{i:03}"))));
                ids.insert(format!("msg_{i}"), k);
                if i == 2 {
                    ord.push(inp_k);
                    map.insert(
                        inp_k,
                        signal(ProtoKind::Input {
                            value: "在此测试中文拼音 IME 组词与文字选区".to_owned(),
                        }),
                    );
                    ids.insert("editor".to_owned(), inp_k);
                    ord.push(md_k);
                    map.insert(
                        md_k,
                        signal(ProtoKind::Markdown(
                            "**Markdown 流式区域**：准备就绪。".to_owned(),
                        )),
                    );
                    ids.insert("stream_md".to_owned(), md_k);
                }
            }
            let _ = nodes.try_with(|m| *m = map);
            let _ = id_to_key.try_with(|m| *m = ids);
            order.set(ord);
        };

        seed();

        let append_one = move |label: &str| {
            let t = Instant::now();
            let n = seq
                .try_with(|s| {
                    let c = *s;
                    *s += 1;
                    c
                })
                .unwrap_or(0);
            let k = alloc_key();
            let _ = nodes.try_with(|m| {
                m.insert(
                    k,
                    signal(ProtoKind::Message(format!(
                        "Appended #{n:03} (key={})",
                        k.0
                    ))),
                )
            });
            let _ = id_to_key.try_with(|m| m.insert(format!("app_{n}"), k));
            order.update(|v| v.push(k));
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            let msg = label.to_owned();
            telemetry.update(|tel| {
                tel.last_op_ms = ms;
                tel.last_action = msg;
            });
        };

        let prepend_one = move || {
            let t = Instant::now();
            let n = seq
                .try_with(|s| {
                    let c = *s;
                    *s += 1;
                    c
                })
                .unwrap_or(0);
            let k = alloc_key();
            let _ = nodes.try_with(|m| {
                m.insert(
                    k,
                    signal(ProtoKind::Message(format!(
                        "Prepended #{n:03} (key={})",
                        k.0
                    ))),
                )
            });
            let _ = id_to_key.try_with(|m| m.insert(format!("pre_{n}"), k));
            order.update(|v| v.insert(0, k));
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            telemetry.update(|tel| {
                tel.last_op_ms = ms;
                tel.last_action = format!("头部前插 key={}", k.0);
            });
        };

        let delete_before_editor = move || {
            let t = Instant::now();
            let editor_key = id_to_key.try_with(|m| m.get("editor").copied()).flatten();
            let target = order
                .get_untracked()
                .into_iter()
                .next()
                .filter(|k| Some(*k) != editor_key);
            if let Some(rm) = target {
                order.update(|v| v.retain(|k| *k != rm));
                let _ = nodes.try_with(|m| m.remove(&rm));
                let _ = id_to_key.try_with(|m| m.retain(|_, v| *v != rm));
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                telemetry.update(|tel| {
                    tel.last_op_ms = ms;
                    tel.last_action = format!("已删除前方兄弟 key={}", rm.0);
                });
            }
        };

        let update_md = move |chunk: String| {
            let t = Instant::now();
            if let Some(key) = id_to_key
                .try_with(|m| m.get("stream_md").copied())
                .flatten()
                && let Some(sig) = nodes.try_with(|m| m.get(&key).copied()).flatten()
            {
                sig.update(|node| {
                    if let ProtoKind::Markdown(s) = node {
                        s.push_str(&chunk);
                    }
                });
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            telemetry.update(|tel| {
                tel.last_op_ms = ms;
                tel.last_action = "已追加 Markdown 分片".to_owned();
            });
        };

        let recreate_same_id = move || {
            let old_key = id_to_key.try_with(|m| m.remove("recreate_me")).flatten();
            if let Some(ok) = old_key {
                order.update(|v| v.retain(|k| *k != ok));
                let _ = nodes.try_with(|m| m.remove(&ok));
            }
            let new_key = alloc_key();
            let _ = nodes.try_with(|m| {
                m.insert(
                    new_key,
                    signal(ProtoKind::Message(format!(
                        "recreate_me (new key={})",
                        new_key.0
                    ))),
                )
            });
            let _ = id_to_key.try_with(|m| m.insert("recreate_me".to_owned(), new_key));
            order.update(|v| v.push(new_key));
            recreate_log.set(match old_key {
                Some(ok) => format!("old key={} → new key={}", ok.0, new_key.0),
                None => format!("created key={}", new_key.0),
            });
            telemetry.update(|tel| {
                tel.last_action = "已删并重建同 ID recreate_me".to_owned();
            });
        };

        let stress_50 = move || {
            let t = Instant::now();
            let mut added = Vec::with_capacity(50);
            for i in 0..50 {
                let k = alloc_key();
                added.push(k);
                let _ =
                    nodes.try_with(|m| m.insert(k, signal(ProtoKind::Message(format!("tmp {i}")))));
            }
            order.update(|v| v.extend_from_slice(&added));
            let owner = Owner::current();
            owner.run(|| {
                spawn(async move {
                    timer(Duration::from_millis(80)).await;
                    order.update(|v| v.retain(|k| !added.contains(k)));
                    let _ = nodes.try_with(|m| {
                        for k in &added {
                            m.remove(k);
                        }
                    });
                    let ms = t.elapsed().as_secs_f64() * 1000.0;
                    telemetry.update(|tel| {
                        tel.last_op_ms = ms;
                        tel.last_action = "已完成真实跨帧 50×挂载 + 50×卸载压测".to_owned();
                    });
                });
            });
        };

        let start_stream = move || {
            if streaming_active.get_untracked() {
                return;
            }
            streaming_active.set(true);
            telemetry.update(|t| {
                t.streaming = true;
                t.last_action = "持续追加中（每 120ms 追加 1 条并更新 Markdown）".to_owned();
            });
            let owner = Owner::current();
            owner.run(|| {
                spawn(async move {
                    let mut tick = 0u32;
                    while streaming_active.get_untracked() {
                        timer(Duration::from_millis(120)).await;
                        if !streaming_active.get_untracked() {
                            break;
                        }
                        tick += 1;
                        append_one(&format!("流式追加 tick={tick}"));
                        if tick.is_multiple_of(3) {
                            update_md(format!(" `s{tick}`"));
                        }
                    }
                });
            });
        };

        let stop_stream = move || {
            streaming_active.set(false);
            telemetry.update(|t| {
                t.streaming = false;
                t.last_action = "已停止持续追加".to_owned();
            });
        };

        let scroll_el_ref = element_ref();
        let _ = scroll_ref_slot.try_with(|r| *r = Some(scroll_el_ref));
        {
            let mut c = counters.lock().unwrap();
            c.scroll_mounts += 1;
            let sc = c.scroll_mounts;
            drop(c);
            telemetry.update(|t| t.scroll_mounts = sc);
        }

        let counters_row = Arc::clone(&counters);
        let rows = each(
            move || order.get(),
            |k| *k,
            move |key_sig, _idx_sig| {
                let key = key_sig.get_untracked();
                let snap = {
                    let mut c = counters_row.lock().unwrap();
                    c.total_mounts += 1;
                    c.live_mounts += 1;
                    *c.mounts_per_key.entry(key).or_insert(0) += 1;
                    (
                        c.total_mounts,
                        c.live_mounts,
                        c.unmounts,
                        c.existing_remounts(),
                    )
                };
                telemetry.update(|t| {
                    t.total_mounts = snap.0;
                    t.live_mounts = snap.1;
                    t.unmounts = snap.2;
                    t.existing_remounts = snap.3;
                });
                let _guard = stored(DropGuard {
                    counters: Arc::clone(&counters_row),
                    telemetry,
                });
                let Some(node_sig) = nodes.try_with(|m| m.get(&key).copied()).flatten() else {
                    return view().into_element();
                };
                match node_sig.get_untracked() {
                    ProtoKind::Message(_) => view()
                        .w_full()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.03),
                            rgb(0xFFFFFF).opacity(0.05),
                        ))
                        .child(
                            text(move || match node_sig.get() {
                                ProtoKind::Message(s) => SharedString::from(s),
                                _ => SharedString::default(),
                            })
                            .text_size(px(12.5)),
                        )
                        .into_element(),
                    ProtoKind::Input { .. } => {
                        let inp_ref = element_ref();
                        let _ = input_ref_slot.try_with(|r| *r = Some(inp_ref));
                        view()
                            .w_full()
                            .p(px(8.0))
                            .gap(px(4.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(AdaptiveColor::rgb(0x007AFF, 0x0A84FF))
                            .child(
                                text("R05 / R06 验证区（中文 IME 组词 + 选区）：")
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                input()
                                    .element_ref(&inp_ref)
                                    .w_full()
                                    .h(px(34.0))
                                    .px(px(8.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(AdaptiveColor::new(
                                        rgb(0x000000).opacity(0.15),
                                        rgb(0xFFFFFF).opacity(0.20),
                                    ))
                                    .placeholder("点击这里输入中文拼音组词，再开启下方持续追加…")
                                    .value(move || match node_sig.get() {
                                        ProtoKind::Input { value } => value,
                                        _ => String::new(),
                                    })
                                    .on_change(move |v: &str| {
                                        node_sig.set(ProtoKind::Input {
                                            value: v.to_owned(),
                                        });
                                    })
                                    .on_focus(move || {
                                        telemetry.update(|t| t.input_focused = true);
                                    })
                                    .on_blur(move || {
                                        telemetry.update(|t| t.input_focused = false);
                                    })
                                    .on_selection_change(move |sel: &Selection| {
                                        telemetry
                                            .update(|t| t.selection = Some((sel.start, sel.end)));
                                    }),
                            )
                            .into_element()
                    }
                    ProtoKind::Markdown(_) => view()
                        .w_full()
                        .p(px(8.0))
                        .rounded(px(8.0))
                        .bg(AdaptiveColor::new(
                            rgb(0x007AFF).opacity(0.06),
                            rgb(0x0A84FF).opacity(0.12),
                        ))
                        .child(
                            text_view()
                                .w_full()
                                .markdown(move || match node_sig.get() {
                                    ProtoKind::Markdown(s) => SharedString::from(s),
                                    _ => SharedString::default(),
                                })
                                .options(MarkdownOptions {
                                    streaming: true,
                                    preserve_line_breaks: true,
                                    ..MarkdownOptions::default()
                                })
                                .links(TextViewLinks::Open),
                        )
                        .into_element(),
                }
            },
        );

        let mk_btn = |label: &'static str, action: Box<dyn Fn()>| {
            button()
                .px(px(9.0))
                .h(px(28.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.12),
                    rgb(0xFFFFFF).opacity(0.18),
                ))
                .on_press(action)
                .child(text(label).text_size(px(12.0)))
        };

        view()
        .w_full()
        .h_full()
        .p(px(12.0))
        .gap(px(8.0))
        .child(
            text("MioClip UI Engine M0 Prototype (keyed each + ElementRef)")
                .text_size(px(15.0))
                .font_weight(FontWeight::BOLD),
        )
        .child(
            view()
                .w_full()
                .p(px(8.0))
                .rounded(px(8.0))
                .gap(px(3.0))
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.04),
                    rgb(0xFFFFFF).opacity(0.06),
                ))
                .child(
                    text(move || {
                        let t = telemetry.get();
                        SharedString::from(format!(
                            "累计挂载: {}  |  当前存活: {}  |  已卸载: {}  |  已有重挂: {}  |  Scroll挂载: {}",
                            t.total_mounts,
                            t.live_mounts,
                            t.unmounts,
                            t.existing_remounts,
                            t.scroll_mounts
                        ))
                    })
                    .text_size(px(12.0)),
                )
                .child(
                    text(move || {
                        let t = telemetry.get();
                        SharedString::from(format!(
                            "焦点: {}  |  选区: {:?}  |  滚动Y: {:.1}  |  显隐态: {}  |  耗时: {:.2}ms  |  流式: {}",
                            t.input_focused,
                            t.selection,
                            t.scroll_y,
                            vis_mode.get().label(),
                            t.last_op_ms,
                            if t.streaming { "ON" } else { "OFF" }
                        ))
                    })
                    .text_size(px(12.0)),
                )
                .child(
                    text(move || {
                        SharedString::from(format!(
                            "状态: {}  |  recreate_me: {}",
                            telemetry.get().last_action,
                            recreate_log.get()
                        ))
                    })
                    .text_size(px(11.5)),
                ),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .p(px(6.0))
                .rounded(px(6.0))
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.03),
                    rgb(0xFFFFFF).opacity(0.04),
                ))
                .child(
                    view()
                        .w(px(140.0))
                        .h(px(26.0))
                        .rounded(px(5.0))
                        .bg(AdaptiveColor::rgb(0xFF9500, 0xFF9F0A))
                        .items_center()
                        .justify_center()
                        .style_with(move |s| match vis_mode.get() {
                            VisMode::Visible => s,
                            VisMode::KeepSpace => s.invisible(),
                            VisMode::Collapse => s.hidden(),
                        })
                        .child(text("显隐测试块").text_size(px(12.0))),
                )
                .child(text("← 锚点文字（切换 KeepSpace 不动 / Collapse 左移）").text_size(px(11.5))),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .child(mk_btn("末尾追加", Box::new(move || append_one("手动末尾追加"))))
                .child(mk_btn("头部前插", Box::new(prepend_one)))
                .child(mk_btn("删除前方兄弟", Box::new(delete_before_editor)))
                .child(mk_btn(
                    "更新 Markdown",
                    Box::new(move || update_md(" **新增分片**".to_owned())),
                ))
                .child(mk_btn("删并重建同ID", Box::new(recreate_same_id)))
                .child(mk_btn(
                    "切换显隐三态",
                    Box::new(move || {
                        vis_mode.update(|m| *m = m.next());
                    }),
                )),
        )
        .child(
            scroll()
                .element_ref(&scroll_el_ref)
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .rounded(px(8.0))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.10),
                    rgb(0xFFFFFF).opacity(0.14),
                ))
                .on_scroll(move |ev: &ScrollEvent| {
                    telemetry.update(|t| t.scroll_y = ev.offset.y.0);
                })
                .child(view().w_full().p(px(8.0)).gap(px(4.0)).child(rows)),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .child(mk_btn("持续追加(120ms)", Box::new(start_stream)))
                .child(mk_btn("停止", Box::new(stop_stream)))
                .child(mk_btn(
                    "聚焦输入框(Ref)",
                    Box::new(move || {
                        if let Some(r) = input_ref_slot.try_with(|s| *s).flatten() {
                            r.focus();
                        }
                    }),
                ))
                .child(mk_btn(
                    "滚到中间(Ref)",
                    Box::new(move || {
                        if let Some(r) = scroll_ref_slot.try_with(|s| *s).flatten() {
                            r.scroll_to(Point::new(Points(0.0), Points(450.0)), false);
                        }
                    }),
                ))
                .child(mk_btn(
                    "滚到底部(Ref)",
                    Box::new(move || {
                        if let Some(r) = scroll_ref_slot.try_with(|s| *s).flatten() {
                            r.scroll_to_end(false);
                        }
                    }),
                ))
                .child(mk_btn("50×增删压测", Box::new(stress_50)))
                .child(mk_btn(
                    "重置",
                    Box::new(move || {
                        stop_stream();
                        seed();
                        vis_mode.set(VisMode::Visible);
                        recreate_log.set("—".to_owned());
                    }),
                )),
        )
    }

    pub(super) fn run() -> impl std::process::Termination {
        use nsh_core::platform::Appearance;
        use nsh_platform_windows::{AppOptions, AppSource, Limits, Root, run_app};

        let root = Root::of::<PrototypeApp>().app_id("com.unifan.mioclip.m0proto");
        run_app(
            AppSource::Rust(root),
            AppOptions {
                title: "MioClip UI Engine M0 Prototype".to_owned(),
                app_id: "com.unifan.mioclip.m0proto".to_owned(),
                size: (720, 800),
                appearance: Appearance::System,
                limits: Limits::standalone(),
                single_instance: false,
                ..Default::default()
            },
        )
    }
}

#[cfg(target_os = "windows")]
fn main() -> impl std::process::Termination {
    windows_proto::run()
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("ui_engine_m0_prototype is currently configured for Windows verification.");
}
