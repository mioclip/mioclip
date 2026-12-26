//! In-app extension store browsing, filtering, and direct one-click install view.

use std::{collections::HashMap, rc::Rc, time::Duration};

use nsh_base::{SelectItem, button, theme};
use nsh_core::{element::input, prelude::*};

use mioclip_runtime::settings::StoreSourceConfig;

use crate::{
    backend::{
        AppBackend, ExtensionItem, StoreExtensionItem, StoreSourceStatus,
        store::{OFFICIAL_SOURCE_ID, StoreItemStatus, classify_store_item, is_catalog_expired},
    },
    i18n::{english, t_owned, tr},
    ui::{
        controls::{apple_select, choice, style_toolbar_button, toolbar_icon_button},
        extensions::{render_icon_glyph, store_sources_modal::store_sources_modal},
        icons::{IconName, icon},
        installer::{InstallerController, extract_required_app_version, format_bilingual_error},
        surface::{style_card_surface, text_muted, text_primary},
    },
};

const CATEGORIES: &[(&str, &str)] = &[
    ("all", "全部"),
    ("featured", "作者精选"),
    ("translation", "翻译与词典"),
    ("search_ai", "搜索与 AI"),
    ("text_tools", "文本处理"),
    ("developer", "开发工具"),
    ("shopping", "购物与生活"),
];

#[derive(PartialEq, Eq)]
struct IndexedStoreItem {
    item: Rc<StoreExtensionItem>,
    haystack: String,
    sort_zh: String,
    sort_en: String,
}

fn index_catalog(items: Vec<StoreExtensionItem>) -> Rc<Vec<IndexedStoreItem>> {
    let indexed = items
        .into_iter()
        .map(|raw| {
            let mut haystack = String::with_capacity(
                raw.name.len()
                    + raw.name_zh.len()
                    + raw.name_en.len()
                    + raw.description.len()
                    + raw.description_zh.len()
                    + raw.id.len()
                    + raw.author.as_deref().map_or(0, str::len)
                    + 8,
            );
            for part in [
                raw.name.as_str(),
                raw.name_zh.as_str(),
                raw.name_en.as_str(),
                raw.description.as_str(),
                raw.description_zh.as_str(),
                raw.id.as_str(),
                raw.author.as_deref().unwrap_or(""),
            ] {
                if !part.is_empty() {
                    haystack.push_str(&part.to_ascii_lowercase());
                    haystack.push('\n');
                }
            }
            let sort_zh = raw.name_zh.to_ascii_lowercase();
            let sort_en = raw.name_en.to_ascii_lowercase();
            IndexedStoreItem {
                item: Rc::new(raw),
                haystack,
                sort_zh,
                sort_en,
            }
        })
        .collect();
    Rc::new(indexed)
}

#[derive(Clone, Copy)]
pub struct StoreViewState {
    owner: Owner,
    loaded: Signal<bool>,
    loading: Signal<bool>,
    refreshing: Signal<bool>,
    error: Signal<Option<String>>,
    items: Signal<Rc<Vec<IndexedStoreItem>>>,
    pub(super) sources_status: Signal<Rc<Vec<StoreSourceStatus>>>,
    pub(super) source_filter: Signal<SharedString>,
    pub(super) sources_modal_open: Signal<bool>,
    from_cache: Signal<bool>,
    fetched_at_unix: Signal<u64>,
    category: Signal<String>,
    search: Signal<String>,
    debounced_search: Signal<String>,
    search_gen: Stored<u64>,
    installing_id: Signal<Option<String>>,
}

impl StoreViewState {
    pub fn new() -> Self {
        Self {
            owner: Owner::current(),
            loaded: signal(false),
            loading: signal(false),
            refreshing: signal(false),
            error: signal(None),
            items: signal(Rc::new(Vec::new())),
            sources_status: signal(Rc::new(Vec::new())),
            source_filter: signal(SharedString::from("all")),
            sources_modal_open: signal(false),
            from_cache: signal(false),
            fetched_at_unix: signal(0),
            category: signal("all".to_owned()),
            search: signal(String::new()),
            debounced_search: signal(String::new()),
            search_gen: stored(0),
            installing_id: signal(None),
        }
    }

    pub fn ensure_loaded(self, backend: &Rc<dyn AppBackend>) {
        let Some(loaded) = untracked(|| self.loaded.try_get()) else {
            return;
        };
        if !loaded {
            if !untracked(|| self.loading.try_get()).unwrap_or(true) {
                self.load(backend.clone(), false);
            }
            return;
        }
        if let Some(fetched_at) = untracked(|| self.fetched_at_unix.try_get())
            && is_catalog_expired(fetched_at)
        {
            self.refresh_background(backend.clone());
        }
    }

    fn refresh_background(self, backend: Rc<dyn AppBackend>) {
        let Some(refreshing) = untracked(|| self.refreshing.try_get()) else {
            return;
        };
        let Some(loading) = untracked(|| self.loading.try_get()) else {
            return;
        };
        if refreshing || loading {
            return;
        }
        let _ = self.refreshing.try_set(true);
        self.owner.run(|| {
            spawn(async move {
                let res = backend.fetch_store_catalog(true).await;
                let _ = self.refreshing.try_set(false);
                if let Ok(catalog) = res {
                    let _ = self.items.try_set(index_catalog(catalog.extensions));
                    let _ = self.sources_status.try_set(Rc::new(catalog.sources));
                    let _ = self.from_cache.try_set(catalog.from_cache);
                    let _ = self.fetched_at_unix.try_set(catalog.fetched_at_unix);
                    let _ = self.loaded.try_set(true);
                    let _ = self.error.try_set(None);
                }
            });
        });
    }

    pub fn load(self, backend: Rc<dyn AppBackend>, force: bool) {
        let Some(loading) = untracked(|| self.loading.try_get()) else {
            return;
        };
        if loading {
            return;
        }
        let _ = self.loading.try_set(true);
        let _ = self.error.try_set(None);
        let bg_backend = backend.clone();
        self.owner.run(|| {
            spawn(async move {
                let res = backend.fetch_store_catalog(force).await;
                let _ = self.loading.try_set(false);
                match res {
                    Ok(catalog) => {
                        let should_revalidate = !force && catalog.stale;
                        let _ = self.items.try_set(index_catalog(catalog.extensions));
                        let _ = self.sources_status.try_set(Rc::new(catalog.sources));
                        let _ = self.from_cache.try_set(catalog.from_cache);
                        let _ = self.fetched_at_unix.try_set(catalog.fetched_at_unix);
                        let _ = self.loaded.try_set(true);
                        let _ = self.error.try_set(None);
                        if should_revalidate {
                            self.refresh_background(bg_backend);
                        }
                    }
                    Err(err) => {
                        let _ = self.error.try_set(Some(format_bilingual_error(&err)));
                    }
                }
            });
        });
    }

    fn install_direct(
        self,
        backend: Rc<dyn AppBackend>,
        installer: InstallerController,
        on_refresh: Rc<dyn Fn()>,
        item: Rc<StoreExtensionItem>,
        is_update: bool,
    ) {
        if self.installing_id.get_untracked().is_some() {
            return;
        }
        let ext_id = item.id.clone();
        let download_url = item.download_url.clone();
        let display_name = localized_title(&item);
        let _ = self.installing_id.try_set(Some(ext_id.clone()));
        let _ = installer.message.try_set(None);
        self.owner.run(|| {
            spawn(async move {
                let res = backend.install_store_extension(download_url, ext_id).await;
                let _ = self.installing_id.try_set(None);
                match res {
                    Ok(done) => {
                        let verb = if is_update || done.updated {
                            tr("已更新", "Updated")
                        } else {
                            tr("已安装", "Installed")
                        };
                        let label = if display_name.is_empty() {
                            done.name
                        } else {
                            display_name
                        };
                        installer.set_info(format!("{verb} {label}"));
                        on_refresh();
                    }
                    Err(err) => {
                        if let Some(req) = extract_required_app_version(&err) {
                            let _ = installer
                                .upgrade_required
                                .try_set(Some((req, format_bilingual_error(&err))));
                        } else {
                            installer.set_error(err);
                        }
                    }
                }
            });
        });
    }
}

fn localized_title(item: &StoreExtensionItem) -> String {
    if english() {
        if !item.name_en.trim().is_empty() {
            item.name_en.clone()
        } else {
            item.name.clone()
        }
    } else if !item.name_zh.trim().is_empty() {
        item.name_zh.clone()
    } else {
        item.name.clone()
    }
}

fn localized_desc(item: &StoreExtensionItem) -> String {
    if english() {
        if !item.description.trim().is_empty() {
            item.description.clone()
        } else {
            item.description_zh.clone()
        }
    } else if !item.description_zh.trim().is_empty() {
        item.description_zh.clone()
    } else {
        item.description.clone()
    }
}

fn open_web_store() {
    let url = if english() {
        "https://mioclip.github.io/extensions/"
    } else {
        "https://mioclip.github.io/zh/extensions/"
    };
    drop(open_url(url));
}

pub struct StoreViewParams {
    pub state: StoreViewState,
    pub backend: Rc<dyn AppBackend>,
    pub installer: InstallerController,
    pub on_refresh_snapshot: Rc<dyn Fn()>,
    pub get_store_sources: Rc<dyn Fn() -> Vec<StoreSourceConfig>>,
    pub ext_by_id: Memo<Rc<HashMap<String, Rc<ExtensionItem>>>>,
    pub settings_modal_id: Signal<Option<String>>,
}

pub fn store_view(params: StoreViewParams) -> impl IntoElement {
    let state = params.state;
    let backend_refresh = params.backend.clone();
    let backend_retry = params.backend.clone();
    let backend_modal = params.backend.clone();
    let backend_cards = params.backend;
    let inst_cards = params.installer;
    let refresh_modal = params.on_refresh_snapshot.clone();
    let refresh_cards = params.on_refresh_snapshot;
    let get_sources_filter = params.get_store_sources.clone();
    let get_sources_modal = params.get_store_sources;
    let ext_by_id = params.ext_by_id;
    let settings_modal_id = params.settings_modal_id;

    let filtered_items: Memo<Rc<Vec<Rc<StoreExtensionItem>>>> = computed(move || {
        let cat = state.category.get();
        let src_filter = state.source_filter.get();
        let q = state
            .debounced_search
            .with(|s| s.trim().to_ascii_lowercase());
        let is_en = english();
        let all = state.items.get();
        let mut matched: Vec<&IndexedStoreItem> = all
            .iter()
            .filter(|entry| {
                let src_ok = if src_filter == "all" {
                    true
                } else if src_filter == OFFICIAL_SOURCE_ID {
                    entry.item.source_id.is_empty() || entry.item.source_id == OFFICIAL_SOURCE_ID
                } else {
                    entry.item.source_id == src_filter.as_ref()
                };
                let cat_ok = match cat.as_str() {
                    "all" => true,
                    "featured" => entry.item.featured,
                    other => entry.item.category == other,
                };
                src_ok && cat_ok && (q.is_empty() || entry.haystack.contains(&q))
            })
            .collect();

        matched.sort_by(|a, b| {
            let fa = a.item.featured_order.unwrap_or(usize::MAX);
            let fb = b.item.featured_order.unwrap_or(usize::MAX);
            if cat == "featured" {
                return fa.cmp(&fb);
            }
            match (a.item.featured, b.item.featured) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                (true, true) => fa.cmp(&fb),
                (false, false) => {
                    if is_en {
                        a.sort_en.cmp(&b.sort_en)
                    } else {
                        a.sort_zh.cmp(&b.sort_zh)
                    }
                }
            }
        });

        Rc::new(matched.into_iter().map(|e| Rc::clone(&e.item)).collect())
    });

    let search_bar = view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            input()
                .test_id("store-search")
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
                .placeholder(|| t_owned("搜索商店扩展、简介或作者").to_string())
                .value(move || state.search.get())
                .on_change(move |v: &str| {
                    let next = v.to_owned();
                    state.search.set(next.clone());
                    let seq = state
                        .search_gen
                        .try_with(|g| {
                            *g = g.wrapping_add(1);
                            *g
                        })
                        .unwrap_or(0);
                    if next.trim().is_empty() {
                        state.debounced_search.set(String::new());
                    } else {
                        state.owner.run(|| {
                            spawn(async move {
                                timer(Duration::from_millis(50)).await;
                                let still_current =
                                    state.search_gen.try_with(|g| *g == seq).unwrap_or(false);
                                if still_current {
                                    let _ = state.debounced_search.try_set(next);
                                }
                            });
                        });
                    }
                }),
        )
        .child(dynamic(move || {
            let sources = get_sources_filter();
            if sources.is_empty() {
                return view().into_element();
            }
            let _ = crate::i18n::language();
            let mut items = Vec::with_capacity(sources.len() + 2);
            items.push(SelectItem::new("all", t_owned("全部源")));
            items.push(SelectItem::new(OFFICIAL_SOURCE_ID, t_owned("官方源")));
            for s in sources {
                if s.enabled {
                    items.push(SelectItem::new(s.id, s.name));
                }
            }
            untracked(move || {
                apple_select(
                    items,
                    move || state.source_filter.get(),
                    move || t_owned("商店源"),
                    false,
                    Some(132.0),
                    move |next| state.source_filter.set(SharedString::from(next.to_owned())),
                )
                .into_element()
            })
        }))
        .child(
            style_toolbar_button(button())
                .test_id("store-manage-sources")
                .flex_row()
                .gap(px(5.0))
                .px_2p5()
                .accessibility_label(move || Some(t_owned("管理扩展商店源")))
                .on_press(move || state.sources_modal_open.set(true))
                .child(icon(IconName::Globe, 13.5, 2.0, move || theme().foreground))
                .child(
                    text(|| t_owned("商店源"))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                ),
        )
        .child(toolbar_icon_button(
            IconName::RotateCcw,
            move || t_owned("刷新商店索引"),
            move || state.loading.get(),
            move || state.load(backend_refresh.clone(), true),
        ))
        .child(
            style_toolbar_button(button())
                .test_id("store-open-web")
                .flex_row()
                .gap(px(5.0))
                .px_2p5()
                .accessibility_label(move || Some(t_owned("在网页浏览")))
                .on_press(open_web_store)
                .child(icon(IconName::ExternalLink, 13.5, 2.0, move || {
                    theme().foreground
                }))
                .child(
                    text(|| t_owned("网页版"))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().foreground),
                ),
        );

    let mut cat_row = view().flex_row().flex_wrap().items_center().gap(px(6.0));
    for &(key, label) in CATEGORIES {
        let key_s = key.to_owned();
        let key_cmp = key_s.clone();
        let key_hover = key_s.clone();
        let key_border = key_s.clone();
        let key_text = key_s.clone();
        let key_press = key_s;
        cat_row = cat_row.child(
            button()
                .test_id(&format!("store-cat-{key}"))
                .accessibility_label(move || Some(t_owned(label)))
                .h(px(28.0))
                .px(px(11.0))
                .flex_row()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(move || {
                    if state.category.get() == key_border {
                        theme().primary
                    } else {
                        theme().border
                    }
                })
                .bg(move || {
                    if state.category.get() == key_cmp {
                        theme().primary.opacity(0.12)
                    } else {
                        theme().card
                    }
                })
                .hover(move |s| {
                    let key_h = key_hover.clone();
                    s.bg(move || {
                        if state.category.get() == key_h {
                            theme().primary.opacity(0.18)
                        } else {
                            theme().muted
                        }
                    })
                })
                .active(|s| s.opacity(0.85))
                .on_press(move || {
                    state.category.set(key_press.clone());
                })
                .child(
                    text(move || t_owned(label))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            if state.category.get() == key_text {
                                theme().primary
                            } else {
                                theme().foreground
                            }
                        }),
                ),
        );
    }

    let make_summary_bar = move || {
        view()
            .flex_row()
            .items_center()
            .justify_between()
            .px_1()
            .child(
                text(move || {
                    let total = filtered_items.with(|l| l.len());
                    SharedString::from(if english() {
                        format!("{total} extensions")
                    } else {
                        format!("共 {total} 个扩展")
                    })
                })
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground),
            )
            .child(when(
                move || state.refreshing.get() || (state.loaded.get() && state.from_cache.get()),
                move || {
                    text(move || {
                        if state.refreshing.get() {
                            SharedString::from(tr("正在自动更新…", "Updating…"))
                        } else {
                            SharedString::from(tr(
                                "已缓存 · 6 小时自动刷新",
                                "Cached · auto-refreshes every 6h",
                            ))
                        }
                    })
                    .text_size(px(11.0))
                    .text_color(move || theme().muted_foreground.opacity(0.85))
                },
            ))
    };

    let source_errors_banner = when(
        move || {
            state
                .sources_status
                .with(|sts| sts.iter().any(|s| s.enabled && s.error.is_some()))
        },
        move || {
            view()
                .test_id("store-source-errors-banner")
                .px_3()
                .py(px(7.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(AdaptiveColor::new(
                    rgb(0xF59E0B).opacity(0.35),
                    rgb(0xF59E0B).opacity(0.45),
                ))
                .bg(AdaptiveColor::new(
                    rgb(0xFEF3C7).opacity(0.85),
                    rgb(0x78350F).opacity(0.30),
                ))
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(icon(IconName::AlertCircle, 13.5, 2.0, || {
                    AdaptiveColor::rgb(0xB45309, 0xFCD34D)
                }))
                .child(
                    text(move || {
                        let summary = state.sources_status.with(|sts| {
                            sts.iter()
                                .filter(|s| s.enabled && s.error.is_some())
                                .map(|s| s.name.clone())
                                .collect::<Vec<_>>()
                                .join("、")
                        });
                        if english() {
                            SharedString::from(format!("Failed to refresh source: {summary}"))
                        } else {
                            SharedString::from(format!("以下商店源同步失败：{summary}"))
                        }
                    })
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(11.5))
                    .text_color(|| AdaptiveColor::rgb(0x92400E, 0xFDE68A))
                    .truncate(),
                )
        },
    );

    let sources_modal = store_sources_modal(state, backend_modal, get_sources_modal, refresh_modal);

    view()
        .test_id("extension-store")
        .gap(px(12.0))
        .child(search_bar)
        .child(cat_row)
        .child(source_errors_banner)
        .child(
            when(
                move || state.loading.get() && !state.loaded.get(),
                || {
                    style_card_surface(view())
                        .py(px(36.0))
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .child(
                            text(|| t_owned("正在加载扩展商店…"))
                                .text_size(px(13.0))
                                .text_color(text_muted),
                        )
                },
            )
            .otherwise(move || {
                let backend_retry = backend_retry.clone();
                let backend_cards = backend_cards.clone();
                let inst_cards = inst_cards.clone();
                let refresh_cards = refresh_cards.clone();
                when(
                    move || state.error.get().is_some() && !state.loaded.get(),
                    move || {
                        let backend_retry = backend_retry.clone();
                        style_card_surface(view())
                            .py(px(28.0))
                            .px_4()
                            .items_center()
                            .justify_center()
                            .gap(px(10.0))
                            .child(icon(IconName::WifiOff, 20.0, 1.8, text_muted))
                            .child(
                                text(move || {
                                    SharedString::from(state.error.get().unwrap_or_default())
                                })
                                .text_size(px(13.0))
                                .text_color(text_muted),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(choice(
                                        Some(IconName::RotateCcw),
                                        || t_owned("重试"),
                                        true,
                                        false,
                                        move || state.load(backend_retry.clone(), true),
                                    ))
                                    .child(choice(
                                        Some(IconName::ExternalLink),
                                        || t_owned("在网页浏览"),
                                        false,
                                        false,
                                        open_web_store,
                                    )),
                            )
                    },
                )
                .otherwise(move || {
                    let backend_cards = backend_cards.clone();
                    let inst_cards = inst_cards.clone();
                    let refresh_cards = refresh_cards.clone();
                    view().gap(px(10.0)).child(make_summary_bar()).child(
                        when(
                            move || filtered_items.with(|l| l.is_empty()),
                            || {
                                style_card_surface(view())
                                    .py(px(28.0))
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        text(|| t_owned("没有匹配的商店扩展"))
                                            .text_size(px(13.0))
                                            .text_color(text_muted),
                                    )
                            },
                        )
                        .otherwise(move || {
                            let backend_cards = backend_cards.clone();
                            let inst_cards = inst_cards.clone();
                            let refresh_cards = refresh_cards.clone();
                            style_card_surface(view()).px(px(8.0)).py(px(8.0)).child(
                                list(
                                    move || filtered_items.with(|l| l.len()),
                                    move |at| {
                                        render_store_cell(
                                            state,
                                            at,
                                            filtered_items,
                                            backend_cards.clone(),
                                            inst_cards.clone(),
                                            refresh_cards.clone(),
                                            ext_by_id,
                                            settings_modal_id,
                                        )
                                    },
                                )
                                .viewport(ListViewport::Parent)
                                .key_at(move |i| {
                                    filtered_items.with(|l| {
                                        l.get(i).map(|it| it.id.clone()).unwrap_or_default()
                                    })
                                })
                                .estimated_item_size(px(74.0))
                                .row_gap(px(6.0)),
                            )
                        }),
                    )
                })
            }),
        )
        .child(sources_modal)
}

#[allow(clippy::too_many_arguments)]
fn render_store_cell(
    state: StoreViewState,
    at: Position,
    filtered_items: Memo<Rc<Vec<Rc<StoreExtensionItem>>>>,
    backend: Rc<dyn AppBackend>,
    installer: InstallerController,
    on_refresh: Rc<dyn Fn()>,
    ext_by_id: Memo<Rc<HashMap<String, Rc<ExtensionItem>>>>,
    settings_modal_id: Signal<Option<String>>,
) -> impl IntoElement {
    let item: Memo<Option<Rc<StoreExtensionItem>>> =
        computed(move || filtered_items.with(|l| l.get(at.index()).cloned()));

    let status: Memo<StoreItemStatus> = computed(move || {
        item.with(|opt| {
            let Some(cur) = opt.as_ref() else {
                return StoreItemStatus::NotInstalled;
            };
            let installed_ver = ext_by_id.with(|map| {
                map.get(&cur.id)
                    .map(|ext| ext.version.as_deref().map(str::to_owned))
            });
            let ver_ref = installed_ver.as_ref().map(|opt_v| opt_v.as_deref());
            classify_store_item(cur, ver_ref, mioclip_core::manifest::CURRENT_APP_VERSION)
        })
    });

    let busy_this: Memo<bool> = computed(move || {
        let cur_id = item.with(|opt| opt.as_ref().map(|i| i.id.clone()));
        let Some(cur_id) = cur_id else {
            return false;
        };
        state
            .installing_id
            .with(|id| id.as_deref() == Some(cur_id.as_str()))
    });
    let is_busy_any = move || state.installing_id.with(Option::is_some);

    let icon_key: Memo<String> =
        computed(move || item.with(|opt| opt.as_ref().map(|i| i.icon.clone()).unwrap_or_default()));

    let version_badge = when(
        move || {
            item.with(|opt| {
                opt.as_ref()
                    .and_then(|i| i.version.as_deref())
                    .is_some_and(|v| !v.trim().is_empty())
            })
        },
        move || {
            view()
                .px(px(5.5))
                .py(px(1.5))
                .rounded_full()
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.05),
                    rgb(0xFFFFFF).opacity(0.08),
                ))
                .child(
                    text(move || {
                        item.with(|opt| {
                            let ver = opt
                                .as_ref()
                                .and_then(|i| i.version.as_deref())
                                .unwrap_or("");
                            if ver.starts_with('v') {
                                SharedString::from(ver.to_owned())
                            } else {
                                SharedString::from(format!("v{ver}"))
                            }
                        })
                    })
                    .text_size(px(10.5))
                    .font_family("monospace")
                    .text_color(text_muted),
                )
        },
    );

    let featured_badge = when(
        move || item.with(|opt| opt.as_ref().is_some_and(|i| i.featured)),
        || {
            view()
                .flex_row()
                .items_center()
                .gap(px(3.0))
                .px(px(6.0))
                .py(px(1.5))
                .rounded_full()
                .bg(AdaptiveColor::new(
                    rgb(0xF59E0B).opacity(0.14),
                    rgb(0xFBBF24).opacity(0.18),
                ))
                .child(icon(IconName::Star, 10.0, 2.0, || {
                    AdaptiveColor::rgb(0xB45309, 0xFCD34D)
                }))
                .child(
                    text(|| t_owned("精选"))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(|| AdaptiveColor::rgb(0xB45309, 0xFCD34D)),
                )
        },
    );

    let author_badge = when(
        move || {
            item.with(|opt| {
                opt.as_ref()
                    .and_then(|i| i.author.as_deref())
                    .is_some_and(|a| !a.trim().is_empty())
            })
        },
        move || {
            when(
                move || {
                    item.with(|opt| {
                        opt.as_ref()
                            .and_then(|i| i.author_url.as_deref())
                            .is_some_and(|u| !u.trim().is_empty())
                    })
                },
                move || {
                    button()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .accessibility_label(move || {
                            item.with(|opt| {
                                opt.as_ref()
                                    .and_then(|i| i.author.as_deref())
                                    .map(|a| SharedString::from(format!("@{a}")))
                            })
                        })
                        .px(px(5.5))
                        .py(px(1.5))
                        .rounded_full()
                        .bg(AdaptiveColor::new(
                            rgb(0x000000).opacity(0.045),
                            rgb(0xFFFFFF).opacity(0.075),
                        ))
                        .hover(|s| s.bg(move || theme().primary.opacity(0.12)))
                        .on_press(move || {
                            let url = item.with_untracked(|opt| {
                                opt.as_ref().and_then(|i| i.author_url.clone())
                            });
                            if let Some(u) = url {
                                drop(open_url(&u));
                            }
                        })
                        .child(
                            text(move || {
                                item.with(|opt| {
                                    let a = opt
                                        .as_ref()
                                        .and_then(|i| i.author.as_deref())
                                        .unwrap_or("");
                                    SharedString::from(format!("@{a}"))
                                })
                            })
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().primary),
                        )
                },
            )
            .otherwise(move || {
                text(move || {
                    item.with(|opt| {
                        let a = opt.as_ref().and_then(|i| i.author.as_deref()).unwrap_or("");
                        SharedString::from(format!("@{a}"))
                    })
                })
                .text_size(px(10.5))
                .text_color(text_muted)
            })
        },
    );

    let source_badge = when(
        move || {
            item.with(|opt| {
                opt.as_ref()
                    .is_some_and(|i| !i.source_id.is_empty() && i.source_id != OFFICIAL_SOURCE_ID)
            })
        },
        move || {
            view()
                .test_id("store-item-source-badge")
                .px(px(5.5))
                .py(px(1.5))
                .rounded_full()
                .bg(AdaptiveColor::new(
                    rgb(0x6366F1).opacity(0.10),
                    rgb(0x818CF8).opacity(0.18),
                ))
                .child(
                    text(move || {
                        item.with(|opt| {
                            opt.as_ref()
                                .map(|i| {
                                    if i.source_name.trim().is_empty() {
                                        t_owned("第三方")
                                    } else {
                                        SharedString::from(i.source_name.clone())
                                    }
                                })
                                .unwrap_or_default()
                        })
                    })
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(|| AdaptiveColor::rgb(0x4338CA, 0xC7D2FE))
                    .number_of_lines(1),
                )
        },
    );

    let meta_row = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .min_w(px(0.0))
        .child(
            text(move || {
                item.with(|opt| {
                    opt.as_ref()
                        .map(|i| SharedString::from(localized_title(i)))
                        .unwrap_or_default()
                })
            })
            .text_size(px(13.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text_primary)
            .number_of_lines(1),
        )
        .child(version_badge)
        .child(featured_badge)
        .child(source_badge)
        .child(author_badge);

    let action_button = button()
        .flex_shrink_0()
        .h(px(28.0))
        .px(px(11.0))
        .rounded(px(7.0))
        .border_1()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .border_color(move || {
            if busy_this.get() {
                return theme().primary.opacity(0.35);
            }
            status.with(|st| match st {
                StoreItemStatus::NotInstalled | StoreItemStatus::UpdateAvailable { .. } => {
                    theme().primary.opacity(0.0)
                }
                StoreItemStatus::Installed => theme().border,
                StoreItemStatus::Incompatible { .. } => theme().border.opacity(0.6),
            })
        })
        .bg(move || {
            if busy_this.get() {
                return theme().primary.opacity(0.75);
            }
            status.with(|st| match st {
                StoreItemStatus::NotInstalled | StoreItemStatus::UpdateAvailable { .. } => {
                    theme().primary
                }
                StoreItemStatus::Installed => theme().card,
                StoreItemStatus::Incompatible { .. } => theme().muted.opacity(0.5),
            })
        })
        .hover(move |s| {
            s.bg(move || {
                if busy_this.get() {
                    return theme().primary.opacity(0.75);
                }
                status.with(|st| match st {
                    StoreItemStatus::NotInstalled | StoreItemStatus::UpdateAvailable { .. } => {
                        theme().primary.opacity(0.88)
                    }
                    StoreItemStatus::Installed => theme().muted,
                    StoreItemStatus::Incompatible { .. } => theme().muted.opacity(0.5),
                })
            })
        })
        .active(|s| s.opacity(0.82))
        .disabled(move || {
            status.with(|st| match st {
                StoreItemStatus::Incompatible { .. } => true,
                StoreItemStatus::NotInstalled | StoreItemStatus::UpdateAvailable { .. } => {
                    is_busy_any()
                }
                StoreItemStatus::Installed => false,
            })
        })
        .disabled_style(|s| s.opacity(0.6))
        .accessibility_label(move || {
            let title =
                item.with(|opt| opt.as_ref().map(|i| localized_title(i)).unwrap_or_default());
            let action = if busy_this.get() {
                tr("安装中…", "Installing…").to_owned()
            } else {
                status.with(|st| match st {
                    StoreItemStatus::NotInstalled => tr("安装", "Install").to_owned(),
                    StoreItemStatus::UpdateAvailable { latest, .. } => {
                        format!("{} v{latest}", tr("更新", "Update"))
                    }
                    StoreItemStatus::Installed => tr("已安装", "Installed").to_owned(),
                    StoreItemStatus::Incompatible { required } => {
                        format!("{} v{required}+", tr("需", "Needs"))
                    }
                })
            };
            let label = if title.is_empty() {
                action
            } else {
                format!("{action} {title}")
            };
            Some(SharedString::from(label))
        })
        .on_press(move || {
            let Some(cur) = item.get_untracked() else {
                return;
            };
            match status.get_untracked() {
                StoreItemStatus::NotInstalled => {
                    if cur.source_id.is_empty() || cur.source_id == OFFICIAL_SOURCE_ID {
                        state.install_direct(
                            backend.clone(),
                            installer.clone(),
                            on_refresh.clone(),
                            cur,
                            false,
                        );
                    } else {
                        installer.prepare_url(cur.download_url.clone());
                    }
                }
                StoreItemStatus::UpdateAvailable { .. } => {
                    if cur.source_id.is_empty() || cur.source_id == OFFICIAL_SOURCE_ID {
                        state.install_direct(
                            backend.clone(),
                            installer.clone(),
                            on_refresh.clone(),
                            cur,
                            true,
                        );
                    } else {
                        installer.prepare_url(cur.download_url.clone());
                    }
                }
                StoreItemStatus::Installed => {
                    settings_modal_id.set(Some(cur.id.clone()));
                }
                StoreItemStatus::Incompatible { .. } => {}
            }
        })
        .child(
            text(move || {
                if busy_this.get() {
                    return t_owned("安装中…");
                }
                status.with(|st| match st {
                    StoreItemStatus::NotInstalled => t_owned("安装"),
                    StoreItemStatus::UpdateAvailable { latest, .. } => {
                        SharedString::from(format!("{} v{latest}", tr("更新", "Update")))
                    }
                    StoreItemStatus::Installed => t_owned("已安装"),
                    StoreItemStatus::Incompatible { required } => {
                        SharedString::from(format!("{} v{required}+", tr("需", "Needs")))
                    }
                })
            })
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(move || {
                if busy_this.get() {
                    return theme().primary_foreground;
                }
                status.with(|st| match st {
                    StoreItemStatus::NotInstalled | StoreItemStatus::UpdateAvailable { .. } => {
                        theme().primary_foreground
                    }
                    StoreItemStatus::Installed => theme().foreground,
                    StoreItemStatus::Incompatible { .. } => theme().muted_foreground,
                })
            }),
        );

    view()
        .test_id("store-card-cell")
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(10.0))
        .py(px(10.0))
        .rounded(px(9.0))
        .border_1()
        .border_color(AdaptiveColor::new(
            rgb(0x000000).opacity(0.05),
            rgb(0xFFFFFF).opacity(0.07),
        ))
        .bg(AdaptiveColor::new(
            rgb(0xFFFFFF).opacity(0.55),
            rgb(0xFFFFFF).opacity(0.03),
        ))
        .child(
            view()
                .w(px(36.0))
                .h(px(36.0))
                .flex_shrink_0()
                .rounded(px(9.0))
                .items_center()
                .justify_center()
                .bg(AdaptiveColor::new(
                    rgb(0x000000).opacity(0.045),
                    rgb(0xFFFFFF).opacity(0.075),
                ))
                .child(dynamic(move || {
                    let raw = icon_key.get();
                    render_icon_glyph(&raw, true, 18.0, IconName::Package)
                })),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(3.0))
                .child(meta_row)
                .child(
                    text(move || {
                        item.with(|opt| {
                            opt.as_ref()
                                .map(|i| SharedString::from(localized_desc(i)))
                                .unwrap_or_default()
                        })
                    })
                    .text_size(px(12.0))
                    .text_color(text_muted)
                    .number_of_lines(2),
                ),
        )
        .child(action_button)
}
