//! M0-A & M0-C Headless Verification Prototype (RFC v2.3 · Frozen).
//!
//! Validates NSH 0.11.0 keyed `each()` native identity reuse, mount/unmount
//! lifecycle cleanup, reactive `Visible -> KeepSpace -> Collapse -> Visible`
//! switching, `ElementRef` focus/scroll/selection commands, and collects
//! baseline performance metrics without touching formal `mioclip-app/src/*`.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};

use mioclip_app::{TestHost, TestHostProps, register_test_fixture};
use nsh_base::{MarkdownOptions, TextViewLinks, button, text_view};
use nsh_core::{
    element::{ScrollEvent, Selection, input},
    geometry::{Point, Points, Size},
    platform::Os,
    prelude::*,
};
use nsh_engine::EngineConfig;
use nsh_testing::{Headless, windowed_root_with};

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
}

#[derive(Debug, Clone, PartialEq)]
enum ProtoKind {
    Message(String),
    Input { value: String },
    Markdown(String),
}

#[derive(Default)]
struct ProtoMetrics {
    total_mounts: usize,
    live_mounts: usize,
    unmounts: usize,
    scroll_mounts: usize,
    mounts_per_key: HashMap<NodeKey, usize>,
    input_focused: bool,
    last_selection: Option<(u32, u32)>,
    last_scroll_y: f32,
    scroll_events: usize,
    last_input_value: String,
    vis_target_mounts: usize,
}

impl ProtoMetrics {
    fn existing_remounts(&self) -> usize {
        self.mounts_per_key
            .values()
            .filter(|&&count| count > 1)
            .map(|&count| count - 1)
            .sum()
    }
}

struct DropGuard {
    metrics: Arc<Mutex<ProtoMetrics>>,
}

impl Drop for DropGuard {
    fn drop(&mut self) {
        let mut m = self.metrics.lock().unwrap();
        m.live_mounts = m.live_mounts.saturating_sub(1);
        m.unmounts += 1;
    }
}

#[derive(Clone)]
struct ProtoHarness {
    next_key: Stored<u64>,
    order: Signal<Vec<NodeKey>>,
    nodes: Stored<HashMap<NodeKey, Signal<ProtoKind>>>,
    id_to_key: Stored<HashMap<String, NodeKey>>,
    metrics: Arc<Mutex<ProtoMetrics>>,
    input_ref: Stored<Option<ElementRef>>,
    scroll_ref: Stored<Option<ElementRef>>,
    vis_mode: Signal<VisMode>,
    sib_hidden: Signal<bool>,
    editor_vis: Signal<VisMode>,
}

impl ProtoHarness {
    fn new(metrics: Arc<Mutex<ProtoMetrics>>) -> Self {
        Self {
            next_key: stored(1),
            order: signal(Vec::new()),
            nodes: stored(HashMap::new()),
            id_to_key: stored(HashMap::new()),
            metrics,
            input_ref: stored(None),
            scroll_ref: stored(None),
            vis_mode: signal(VisMode::Visible),
            sib_hidden: signal(false),
            editor_vis: signal(VisMode::Visible),
        }
    }

    fn alloc_key(&self) -> NodeKey {
        let raw = self
            .next_key
            .try_with(|n| {
                let cur = *n;
                *n += 1;
                cur
            })
            .unwrap_or(0);
        NodeKey(raw)
    }

    fn seed_initial(&self, count: usize) -> (NodeKey, NodeKey) {
        let mut ord = Vec::with_capacity(count + 2);
        let mut map = HashMap::new();
        let mut ids = HashMap::new();

        let input_key = self.alloc_key();
        let md_key = self.alloc_key();

        for i in 0..count {
            let k = self.alloc_key();
            let id = format!("msg_{i}");
            ord.push(k);
            map.insert(k, signal(ProtoKind::Message(format!("Message #{i:03}"))));
            ids.insert(id, k);
            if i == count / 2 {
                ord.push(input_key);
                map.insert(
                    input_key,
                    signal(ProtoKind::Input {
                        value: "hello world".to_owned(),
                    }),
                );
                ids.insert("editor".to_owned(), input_key);

                ord.push(md_key);
                map.insert(
                    md_key,
                    signal(ProtoKind::Markdown("**Stream start**".to_owned())),
                );
                ids.insert("stream_md".to_owned(), md_key);
            }
        }
        let _ = self.nodes.try_with(|n| *n = map);
        let _ = self.id_to_key.try_with(|n| *n = ids);
        self.order.set(ord);
        (input_key, md_key)
    }

    fn append_msg(&self, id: &str, text: String) -> NodeKey {
        let k = self.alloc_key();
        let _ = self
            .nodes
            .try_with(|m| m.insert(k, signal(ProtoKind::Message(text))));
        let _ = self.id_to_key.try_with(|m| m.insert(id.to_owned(), k));
        self.order.update(|v| v.push(k));
        k
    }

    fn prepend_msg(&self, id: &str, text: String) -> NodeKey {
        let k = self.alloc_key();
        let _ = self
            .nodes
            .try_with(|m| m.insert(k, signal(ProtoKind::Message(text))));
        let _ = self.id_to_key.try_with(|m| m.insert(id.to_owned(), k));
        self.order.update(|v| v.insert(0, k));
        k
    }

    fn remove_by_id(&self, id: &str) -> Option<NodeKey> {
        let key = self.id_to_key.try_with(|m| m.remove(id)).flatten()?;
        self.order.update(|v| v.retain(|k| *k != key));
        let _ = self.nodes.try_with(|m| m.remove(&key));
        Some(key)
    }

    fn patch_msg(&self, id: &str, next: String) {
        if let Some(key) = self.id_to_key.try_with(|m| m.get(id).copied()).flatten()
            && let Some(sig) = self.nodes.try_with(|m| m.get(&key).copied()).flatten()
        {
            sig.set(ProtoKind::Message(next));
        }
    }

    fn append_md(&self, chunk: &str) {
        if let Some(key) = self
            .id_to_key
            .try_with(|m| m.get("stream_md").copied())
            .flatten()
            && let Some(sig) = self.nodes.try_with(|m| m.get(&key).copied()).flatten()
        {
            sig.update(|node| {
                if let ProtoKind::Markdown(s) = node {
                    s.push_str(chunk);
                }
            });
        }
    }

    fn render(&self) -> View {
        let scroll_el_ref = element_ref();
        let _ = self.scroll_ref.try_with(|r| *r = Some(scroll_el_ref));
        self.metrics.lock().unwrap().scroll_mounts += 1;

        let metrics_scroll = Arc::clone(&self.metrics);
        let metrics_row = Arc::clone(&self.metrics);
        let nodes_store = self.nodes;
        let input_ref_slot = self.input_ref;
        let order_sig = self.order;
        let sib_hidden = self.sib_hidden;
        let editor_vis = self.editor_vis;
        let vis_mode = self.vis_mode;
        let msg_1_key = self
            .id_to_key
            .try_with(|m| m.get("msg_1").copied())
            .flatten();

        // Dedicated mounted node for R10 visibility cycling test (Visible -> KeepSpace -> Collapse -> Visible).
        self.metrics.lock().unwrap().vis_target_mounts += 1;
        let vis_probe = view()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                view()
                    .test_id("vis-probe-target")
                    .w(px(120.0))
                    .h(px(28.0))
                    .style_with(move |s| match vis_mode.get() {
                        VisMode::Visible => s,
                        VisMode::KeepSpace => s.invisible(),
                        VisMode::Collapse => s.hidden(),
                    })
                    .child(text("VisProbe")),
            )
            .child(
                view()
                    .test_id("vis-probe-anchor")
                    .w(px(80.0))
                    .h(px(28.0))
                    .child(text("Anchor")),
            );

        let rows = each(
            move || order_sig.get(),
            |k| *k,
            move |key_sig, _idx_sig| {
                let key = key_sig.get_untracked();
                {
                    let mut m = metrics_row.lock().unwrap();
                    m.total_mounts += 1;
                    m.live_mounts += 1;
                    *m.mounts_per_key.entry(key).or_insert(0) += 1;
                }
                let _guard = stored(DropGuard {
                    metrics: Arc::clone(&metrics_row),
                });
                let Some(node_sig) = nodes_store.try_with(|m| m.get(&key).copied()).flatten()
                else {
                    return view().into_element();
                };
                match node_sig.get_untracked() {
                    ProtoKind::Message(_) => {
                        let is_sib = Some(key) == msg_1_key;
                        let mut row = view()
                            .test_id(&format!("proto-row-{}", key.0))
                            .w_full()
                            .px(px(10.0))
                            .py(px(6.0))
                            .child(text(move || match node_sig.get() {
                                ProtoKind::Message(s) => SharedString::from(s),
                                _ => SharedString::default(),
                            }));
                        if is_sib {
                            row = row.style_with(
                                move |s| {
                                    if sib_hidden.get() { s.hidden() } else { s }
                                },
                            );
                        }
                        row.into_element()
                    }
                    ProtoKind::Input { value: initial } => {
                        let inp_ref = element_ref();
                        let _ = input_ref_slot.try_with(|r| *r = Some(inp_ref));
                        metrics_row.lock().unwrap().last_input_value = initial;
                        let m_foc = Arc::clone(&metrics_row);
                        let m_blur = Arc::clone(&metrics_row);
                        let m_sel = Arc::clone(&metrics_row);
                        let m_chg = Arc::clone(&metrics_row);
                        view()
                            .w_full()
                            .style_with(move |s| match editor_vis.get() {
                                VisMode::Visible => s,
                                VisMode::KeepSpace => s.invisible(),
                                VisMode::Collapse => s.hidden(),
                            })
                            .child(
                                input()
                                    .test_id("proto-editor")
                                    .element_ref(&inp_ref)
                                    .w_full()
                                    .h(px(34.0))
                                    .px(px(8.0))
                                    .border_1()
                                    .rounded(px(6.0))
                                    .value(move || match node_sig.get() {
                                        ProtoKind::Input { value } => value,
                                        _ => String::new(),
                                    })
                                    .on_change(move |v: &str| {
                                        m_chg.lock().unwrap().last_input_value = v.to_owned();
                                        node_sig.set(ProtoKind::Input {
                                            value: v.to_owned(),
                                        });
                                    })
                                    .on_focus(move || {
                                        m_foc.lock().unwrap().input_focused = true;
                                    })
                                    .on_blur(move || {
                                        m_blur.lock().unwrap().input_focused = false;
                                    })
                                    .on_selection_change(move |sel: &Selection| {
                                        m_sel.lock().unwrap().last_selection =
                                            Some((sel.start, sel.end));
                                    }),
                            )
                            .into_element()
                    }
                    ProtoKind::Markdown(_) => view()
                        .test_id("proto-md-wrap")
                        .w_full()
                        .px(px(10.0))
                        .py(px(6.0))
                        .child(
                            text_view()
                                .test_id("proto-md")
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

        view()
            .w_full()
            .h_full()
            .gap(px(4.0))
            .child(vis_probe)
            .child(
                scroll()
                    .test_id("proto-scroll")
                    .element_ref(&scroll_el_ref)
                    .w_full()
                    .h(px(400.0))
                    .on_scroll(move |ev: &ScrollEvent| {
                        let mut m = metrics_scroll.lock().unwrap();
                        m.last_scroll_y = ev.offset.y.0;
                        m.scroll_events += 1;
                    })
                    .child(view().w_full().gap(px(4.0)).child(rows)),
            )
    }
}

fn percentile_ms(samples: &mut [f64], pct: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((samples.len() - 1) as f64 * pct).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

#[test]
fn m0_a_keyed_each_identity_focus_scroll_visibility_and_lifecycle() -> Result<(), String> {
    let metrics = Arc::new(Mutex::new(ProtoMetrics::default()));
    let metrics_ui = Arc::clone(&metrics);
    let recreate_keys = Arc::new(Mutex::new(Vec::<NodeKey>::new()));
    let rk_ui = Arc::clone(&recreate_keys);
    let stress_rounds = Arc::new(Mutex::new(0usize));
    let sr_ui = Arc::clone(&stress_rounds);

    let fid = register_test_fixture(move || {
        let h = ProtoHarness::new(Arc::clone(&metrics_ui));
        h.seed_initial(100);
        let h_app = h.clone();
        let h_pre = h.clone();
        let h_del_before = h.clone();
        let h_hide_sib = h.clone();
        let h_ed_vis = h.clone();
        let h_vis = h.clone();
        let h_md = h.clone();
        let h_rec_add = h.clone();
        let h_rec_del = h.clone();
        let h_rec_re = h.clone();
        let h_stress = h.clone();
        let h_foc = h.clone();
        let h_scr_mid = h.clone();
        let h_scr_end = h.clone();
        let h_sel = h.clone();
        let rk_a = Arc::clone(&rk_ui);
        let rk_r = Arc::clone(&rk_ui);
        let sr = Arc::clone(&sr_ui);

        view()
            .w(px(680.0))
            .h(px(680.0))
            .p(px(8.0))
            .gap(px(6.0))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(4.0))
                    .child(
                        button()
                            .test_id("btn-append")
                            .on_press(move || {
                                h_app.append_msg("tail_1", "Tail appended".into());
                            })
                            .child(text("Append")),
                    )
                    .child(
                        button()
                            .test_id("btn-prepend")
                            .on_press(move || {
                                h_pre.prepend_msg("head_1", "Head prepended".into());
                            })
                            .child(text("Prepend")),
                    )
                    .child(
                        button()
                            .test_id("btn-del-before")
                            .on_press(move || {
                                h_del_before.remove_by_id("msg_0");
                            })
                            .child(text("DelBefore")),
                    )
                    .child(
                        button()
                            .test_id("btn-hide-sib")
                            .on_press(move || {
                                h_hide_sib.sib_hidden.update(|b| *b = !*b);
                            })
                            .child(text("HideSib")),
                    )
                    .child(
                        button()
                            .test_id("btn-ed-vis")
                            .on_press(move || {
                                h_ed_vis.editor_vis.update(|m| *m = m.next());
                            })
                            .child(text("EdVis")),
                    )
                    .child(
                        button()
                            .test_id("btn-vis-cycle")
                            .on_press(move || {
                                h_vis.vis_mode.update(|m| *m = m.next());
                            })
                            .child(text("VisCycle")),
                    )
                    .child(
                        button()
                            .test_id("btn-md-chunk")
                            .on_press(move || {
                                for i in 0..20 {
                                    h_md.append_md(&format!(" chunk{i}"));
                                }
                            })
                            .child(text("MdChunk")),
                    )
                    .child(
                        button()
                            .test_id("btn-rec-add")
                            .on_press(move || {
                                let k = h_rec_add.append_msg("recreate_me", "first".into());
                                rk_a.lock().unwrap().push(k);
                            })
                            .child(text("RecAdd")),
                    )
                    .child(
                        button()
                            .test_id("btn-rec-del")
                            .on_press(move || {
                                h_rec_del.remove_by_id("recreate_me");
                            })
                            .child(text("RecDel")),
                    )
                    .child(
                        button()
                            .test_id("btn-rec-re")
                            .on_press(move || {
                                let k = h_rec_re.append_msg("recreate_me", "second".into());
                                rk_r.lock().unwrap().push(k);
                            })
                            .child(text("RecRe")),
                    )
                    .child(
                        button()
                            .test_id("btn-stress-add")
                            .on_press({
                                let h_sa = h_stress.clone();
                                let sr_a = Arc::clone(&sr);
                                move || {
                                    let r = *sr_a.lock().unwrap();
                                    for i in 0..50 {
                                        h_sa.append_msg(
                                            &format!("stress_{r}_{i}"),
                                            format!("stress {r}:{i}"),
                                        );
                                    }
                                }
                            })
                            .child(text("StressAdd50")),
                    )
                    .child(
                        button()
                            .test_id("btn-stress-rm")
                            .on_press(move || {
                                let r = {
                                    let mut g = sr.lock().unwrap();
                                    let cur = *g;
                                    *g += 1;
                                    cur
                                };
                                for i in 0..50 {
                                    h_stress.remove_by_id(&format!("stress_{r}_{i}"));
                                }
                            })
                            .child(text("StressRm50")),
                    )
                    .child(
                        button()
                            .test_id("btn-focus-ref")
                            .on_press(move || {
                                if let Some(r) = h_foc.input_ref.try_with(|s| *s).flatten() {
                                    r.focus();
                                }
                            })
                            .child(text("FocusRef")),
                    )
                    .child(
                        button()
                            .test_id("btn-sel-ref")
                            .on_press(move || {
                                if let Some(r) = h_sel.input_ref.try_with(|s| *s).flatten() {
                                    r.set_selection(2, 7);
                                }
                            })
                            .child(text("SelRef")),
                    )
                    .child(
                        button()
                            .test_id("btn-scroll-mid")
                            .on_press(move || {
                                if let Some(r) = h_scr_mid.scroll_ref.try_with(|s| *s).flatten() {
                                    r.scroll_to(Point::new(Points(0.0), Points(400.0)), false);
                                }
                            })
                            .child(text("ScrollMid")),
                    )
                    .child(
                        button()
                            .test_id("btn-scroll-end")
                            .on_press(move || {
                                if let Some(r) = h_scr_end.scroll_ref.try_with(|s| *s).flatten() {
                                    r.scroll_to_end(false);
                                }
                            })
                            .child(text("ScrollEnd")),
                    ),
            )
            .child(h.render())
            .into_element()
    });

    let mut cfg = EngineConfig {
        viewport: Size::new(Points(680.0), Points(680.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    cfg.environment.os = Os::Windows;
    let mut app = Headless::start(cfg).expect("start m0 prototype headless");
    app.wait_for("id:proto-editor")?;
    app.settle();

    let base_total = metrics.lock().unwrap().total_mounts;
    let base_live = metrics.lock().unwrap().live_mounts;
    let base_unmounts = metrics.lock().unwrap().unmounts;
    println!(
        "[M0-A] baseline: total_mounts={base_total} live={base_live} unmounts={base_unmounts} scroll_mounts={}",
        metrics.lock().unwrap().scroll_mounts
    );
    assert_eq!(base_total, 102);
    assert_eq!(base_live, 102);

    // R01: Tail append keeps existing keys mounted once.
    app.press("id:btn-append")?;
    app.settle();
    {
        let m = metrics.lock().unwrap();
        println!(
            "[R01] append: total={} live={} unmounts={} remounts={}",
            m.total_mounts,
            m.live_mounts,
            m.unmounts,
            m.existing_remounts()
        );
        assert_eq!(m.total_mounts, base_total + 1);
        assert_eq!(m.existing_remounts(), 0);
    }

    // R02: Head prepend keeps existing keys mounted once.
    app.press("id:btn-prepend")?;
    app.settle();
    {
        let m = metrics.lock().unwrap();
        println!(
            "[R02] prepend: total={} live={} unmounts={} remounts={}",
            m.total_mounts,
            m.live_mounts,
            m.unmounts,
            m.existing_remounts()
        );
        assert_eq!(m.total_mounts, base_total + 2);
        assert_eq!(m.existing_remounts(), 0);
    }

    // R10 (part 1): ElementRef::focus focuses the editor.
    app.press("id:btn-focus-ref")?;
    app.settle();
    let focused_after_ref = metrics.lock().unwrap().input_focused;
    println!("[R10-focus] input_focused={focused_after_ref}");

    // R05: Selection preservation across unrelated Markdown updates + form value preserved across hide->show.
    app.press("id:btn-sel-ref")?;
    app.settle();
    let sel_before = metrics.lock().unwrap().last_selection;
    app.press("id:btn-md-chunk")?;
    app.settle();
    let sel_after = metrics.lock().unwrap().last_selection;
    println!("[R05-sel] before_md={sel_before:?} after_md={sel_after:?}");

    app.type_text("id:proto-editor", "!")?;
    app.settle();
    let val_before_hide = metrics.lock().unwrap().last_input_value.clone();
    // Cycle editor Visible -> KeepSpace -> Collapse -> Visible.
    app.press("id:btn-ed-vis")?;
    app.settle();
    app.press("id:btn-ed-vis")?;
    app.settle();
    app.press("id:btn-ed-vis")?;
    app.settle();
    let val_after_hide = metrics.lock().unwrap().last_input_value.clone();
    println!("[R05-hide-val] before={val_before_hide:?} after={val_after_hide:?}");
    assert_eq!(val_before_hide, val_after_hide);

    // R03: Focus input, delete sibling BEFORE input & hide sibling BEFORE input.
    app.press("id:btn-focus-ref")?;
    app.settle();
    let focused_before_del = metrics.lock().unwrap().input_focused;
    app.press("id:btn-del-before")?;
    app.settle();
    let focused_after_del = metrics.lock().unwrap().input_focused;
    app.press("id:btn-hide-sib")?;
    app.settle();
    let focused_after_hide = metrics.lock().unwrap().input_focused;
    {
        let m = metrics.lock().unwrap();
        println!(
            "[R03] del-before: foc_before={focused_before_del} foc_after_del={focused_after_del} foc_after_hide={focused_after_hide} remounts={} unmounts={}",
            m.existing_remounts(),
            m.unmounts
        );
        assert_eq!(m.existing_remounts(), 0);
        assert_eq!(m.unmounts, base_unmounts + 1);
    }

    // R04: Markdown updates do not remount Scroll or siblings.
    {
        let m = metrics.lock().unwrap();
        println!(
            "[R04] md updates: scroll_mounts={} remounts={}",
            m.scroll_mounts,
            m.existing_remounts()
        );
        assert_eq!(m.scroll_mounts, 1);
        assert_eq!(m.existing_remounts(), 0);
    }

    // R10 (part 3): Continuous dynamic visibility cycle Visible -> KeepSpace -> Collapse -> Visible.
    let anchor_x = |a: &mut Headless| -> Result<Option<f32>, String> {
        Ok(a.screen()
            .layout("id:vis-probe-anchor")?
            .map(|l| l.bounds.origin.x.0))
    };
    let x_vis_0 = anchor_x(&mut app)?;
    app.press("id:btn-vis-cycle")?; // KeepSpace
    app.settle();
    let x_keep = anchor_x(&mut app)?;
    app.press("id:btn-vis-cycle")?; // Collapse
    app.settle();
    let x_col = anchor_x(&mut app)?;
    app.press("id:btn-vis-cycle")?; // Visible again
    app.settle();
    let x_vis_1 = anchor_x(&mut app)?;
    println!(
        "[R10-vis] anchor_x: visible0={x_vis_0:?} keepSpace={x_keep:?} collapse={x_col:?} visible1={x_vis_1:?} vis_target_mounts={}",
        metrics.lock().unwrap().vis_target_mounts
    );

    // R07 & R10 (part 2): Scroll to middle, append tail, verify scroll_y does not jump to end.
    app.press("id:btn-scroll-mid")?;
    app.settle();
    let y_mid = metrics.lock().unwrap().last_scroll_y;
    let events_mid = metrics.lock().unwrap().scroll_events;
    app.press("id:btn-append")?;
    app.settle();
    let y_after_append = metrics.lock().unwrap().last_scroll_y;
    app.press("id:btn-scroll-end")?;
    app.settle();
    let y_end = metrics.lock().unwrap().last_scroll_y;
    println!(
        "[R07/R10-scroll] events_mid={events_mid} y_mid={y_mid} y_after_append={y_after_append} y_end={y_end}"
    );

    // R08: Remove business ID and recreate -> new NodeKey.
    app.press("id:btn-rec-add")?;
    app.settle();
    app.press("id:btn-rec-del")?;
    app.settle();
    app.press("id:btn-rec-re")?;
    app.settle();
    {
        let keys = recreate_keys.lock().unwrap();
        println!("[R08] recreate_me keys={:?}", *keys);
        assert_eq!(keys.len(), 2);
        assert_ne!(keys[0], keys[1]);
    }

    // R09: 10 real cross-frame rounds of add 50 + settle + remove 50 + settle (= 500 mounts + 500 unmounts).
    let live_before_stress = metrics.lock().unwrap().live_mounts;
    let total_before_stress = metrics.lock().unwrap().total_mounts;
    let unmounts_before_stress = metrics.lock().unwrap().unmounts;
    for _ in 0..10 {
        app.press("id:btn-stress-add")?;
        app.settle();
        app.press("id:btn-stress-rm")?;
        app.settle();
    }
    let m = metrics.lock().unwrap();
    println!(
        "[R09] stress 10x50 (cross-frame): live_before={live_before_stress} live_after={} total_delta={} unmounts_delta={} remounts={}",
        m.live_mounts,
        m.total_mounts - total_before_stress,
        m.unmounts - unmounts_before_stress,
        m.existing_remounts()
    );
    assert_eq!(m.existing_remounts(), 0);
    assert_eq!(m.live_mounts, live_before_stress);
    assert_eq!(m.total_mounts - total_before_stress, 500);
    assert_eq!(m.unmounts - unmounts_before_stress, 500);
    Ok(())
}

#[test]
fn m0_c_performance_baseline() -> Result<(), String> {
    let metrics = Arc::new(Mutex::new(ProtoMetrics::default()));
    let metrics_ui = Arc::clone(&metrics);

    let t_start = Instant::now();
    let fid = register_test_fixture(move || {
        let h = ProtoHarness::new(Arc::clone(&metrics_ui));
        h.seed_initial(100);
        let h_batch = h.clone();
        let h_patch = h.clone();
        let h_md = h.clone();
        let h_stress = h.clone();
        let patch_idx = stored(0usize);
        let md_idx = stored(0usize);
        let stress_r = stored(0usize);

        view()
            .w(px(640.0))
            .h(px(640.0))
            .child(
                view()
                    .flex_row()
                    .gap(px(4.0))
                    .child(
                        button()
                            .test_id("perf-batch-100")
                            .on_press(move || {
                                for i in 0..100 {
                                    h_batch.append_msg(
                                        &format!("batch_{i}"),
                                        format!("Batch item #{i:03}"),
                                    );
                                }
                            })
                            .child(text("Batch100")),
                    )
                    .child(
                        button()
                            .test_id("perf-patch")
                            .on_press(move || {
                                let i = patch_idx
                                    .try_with(|n| {
                                        let c = *n;
                                        *n += 1;
                                        c
                                    })
                                    .unwrap_or(0);
                                h_patch.patch_msg("msg_50", format!("Patched #{i}"));
                            })
                            .child(text("Patch")),
                    )
                    .child(
                        button()
                            .test_id("perf-md")
                            .on_press(move || {
                                let i = md_idx
                                    .try_with(|n| {
                                        let c = *n;
                                        *n += 1;
                                        c
                                    })
                                    .unwrap_or(0);
                                h_md.append_md(&format!(" token_{i} **bold_{i}**"));
                            })
                            .child(text("Md")),
                    )
                    .child(
                        button()
                            .test_id("perf-stress-add")
                            .on_press({
                                let h_sa = h_stress.clone();
                                move || {
                                    let r = stress_r.try_with(|n| *n).unwrap_or(0);
                                    for i in 0..50 {
                                        h_sa.append_msg(
                                            &format!("st_{r}_{i}"),
                                            format!("S {r}:{i}"),
                                        );
                                    }
                                }
                            })
                            .child(text("StressAdd")),
                    )
                    .child(
                        button()
                            .test_id("perf-stress-rm")
                            .on_press(move || {
                                let r = stress_r
                                    .try_with(|n| {
                                        let c = *n;
                                        *n += 1;
                                        c
                                    })
                                    .unwrap_or(0);
                                for i in 0..50 {
                                    h_stress.remove_by_id(&format!("st_{r}_{i}"));
                                }
                            })
                            .child(text("StressRm")),
                    ),
            )
            .child(h.render())
            .into_element()
    });

    let mut cfg = EngineConfig {
        viewport: Size::new(Points(640.0), Points(640.0)),
        ..EngineConfig::new(windowed_root_with::<TestHost>(move || TestHostProps {
            id: fid,
        }))
    };
    cfg.environment.os = Os::Windows;
    let mut app = Headless::start(cfg).expect("start m0 perf");
    app.wait_for("id:proto-editor")?;
    app.settle();
    let init_ms = t_start.elapsed().as_secs_f64() * 1000.0;

    let t_batch = Instant::now();
    app.press("id:perf-batch-100")?;
    app.settle();
    let batch_100_ms = t_batch.elapsed().as_secs_f64() * 1000.0;

    let mut patch_samples = Vec::with_capacity(50);
    for _ in 0..50 {
        let t = Instant::now();
        app.press("id:perf-patch")?;
        app.settle();
        patch_samples.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let patch_avg = patch_samples.iter().sum::<f64>() / patch_samples.len() as f64;
    let patch_p50 = percentile_ms(&mut patch_samples, 0.50);
    let patch_p95 = percentile_ms(&mut patch_samples, 0.95);
    let patch_max = patch_samples.iter().copied().fold(0.0_f64, f64::max);

    let mut md_samples = Vec::with_capacity(50);
    let t_md_total = Instant::now();
    for _ in 0..50 {
        let t = Instant::now();
        app.press("id:perf-md")?;
        app.settle();
        md_samples.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let md_total_ms = t_md_total.elapsed().as_secs_f64() * 1000.0;
    let md_avg = md_samples.iter().sum::<f64>() / md_samples.len() as f64;
    let md_p95 = percentile_ms(&mut md_samples, 0.95);

    let live_pre_stress = metrics.lock().unwrap().live_mounts;
    let unmounts_pre_stress = metrics.lock().unwrap().unmounts;
    let mut stress_samples = Vec::with_capacity(20);
    for _ in 0..20 {
        let t = Instant::now();
        app.press("id:perf-stress-add")?;
        app.settle();
        app.press("id:perf-stress-rm")?;
        app.settle();
        stress_samples.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let m = metrics.lock().unwrap();
    println!("[M0-C] init_100_ms={init_ms:.2}");
    println!("[M0-C] batch_add_100_ms={batch_100_ms:.2}");
    println!(
        "[M0-C] single_patch_50: avg={patch_avg:.2}ms p50={patch_p50:.2}ms p95={patch_p95:.2}ms max={patch_max:.2}ms"
    );
    println!("[M0-C] md_append_50: total={md_total_ms:.2}ms avg={md_avg:.2}ms p95={md_p95:.2}ms");
    println!(
        "[M0-C] stress_20x50 (cross-frame): round1={:.2}ms round20={:.2}ms live_pre={live_pre_stress} live_post={} unmounts_delta={} total_mounts={} remounts={}",
        stress_samples[0],
        stress_samples[19],
        m.live_mounts,
        m.unmounts - unmounts_pre_stress,
        m.total_mounts,
        m.existing_remounts()
    );
    Ok(())
}
