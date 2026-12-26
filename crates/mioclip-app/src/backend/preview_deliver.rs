//! Action bar monitor geometry, offer preview, delivery, and event waiter.

use std::{future::Future, pin::Pin, sync::Mutex};

use serde_json::json;
#[cfg(windows)]
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};

use super::*;

#[cfg(windows)]
pub(super) fn monitor_scale(point_px: (i32, i32), hwnd: isize) -> f64 {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    let pt = POINT {
        x: point_px.0,
        y: point_px.1,
    };
    // SAFETY: read-only monitor/window DPI query.
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if !mon.is_invalid() {
            let mut dpi_x = 0_u32;
            let mut dpi_y = 0_u32;
            if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() && dpi_x > 0
            {
                return dpi_x.max(96) as f64 / 96.0;
            }
        }
        GetDpiForWindow(win::to_hwnd(hwnd)).max(96) as f64 / 96.0
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn monitor_scale(point_px: (i32, i32), hwnd: isize) -> f64 {
    win::monitor_scale(point_px, hwnd)
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub(super) fn monitor_scale(_point_px: (i32, i32), _hwnd: isize) -> f64 {
    1.0
}

#[cfg(windows)]
pub(super) fn monitor_work_area(point_px: (i32, i32), scale: f64) -> Option<[f32; 4]> {
    if let Some(sc) = screens::ScreenLayout::current().screen_for_point(point_px) {
        return Some(sc.work_logical);
    }
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    };
    let pt = POINT {
        x: point_px.0,
        y: point_px.1,
    };
    // SAFETY: read-only monitor query returning the nearest display's work area.
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if mon.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return None;
        }
        let r = info.rcWork;
        Some([
            (r.left as f64 / scale) as f32,
            (r.top as f64 / scale) as f32,
            (r.right as f64 / scale) as f32,
            (r.bottom as f64 / scale) as f32,
        ])
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn monitor_work_area(point_px: (i32, i32), scale: f64) -> Option<[f32; 4]> {
    win::monitor_work_area(point_px, scale)
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub(super) fn monitor_work_area(_point_px: (i32, i32), _scale: f64) -> Option<[f32; 4]> {
    None
}

pub(super) fn preview_compiled_submenu(
    items: &[mioclip_ext::CompiledAction],
    next_id: &mut u32,
    depth: usize,
) -> Vec<MenuEntry> {
    if depth >= 4 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pending_sep = false;
    for child in items {
        if matches!(child.kind, mioclip_ext::runtime::CompiledKind::Separator) {
            pending_sep = !out.is_empty();
            continue;
        }
        let nested_src = match &child.kind {
            mioclip_ext::runtime::CompiledKind::Submenu { items: sub } => sub.as_slice(),
            _ if !child.submenu.is_empty() => child.submenu.as_slice(),
            _ => &[],
        };
        let nested = if !nested_src.is_empty() {
            preview_compiled_submenu(nested_src, next_id, depth + 1)
        } else {
            Vec::new()
        };
        let is_pure_sub = matches!(
            child.kind,
            mioclip_ext::runtime::CompiledKind::Submenu { .. }
        );
        let id = *next_id;
        *next_id = next_id.saturating_add(1);
        out.push(MenuEntry {
            id,
            title: child.title.clone(),
            icon: child.icon.clone(),
            separator: pending_sep,
            deferred_wait: false,
            primary_action: !is_pure_sub && !nested.is_empty(),
            children: nested,
        });
        pending_sep = false;
    }
    out
}

pub(super) fn preview_resolve_offers(
    offer: &Offer,
    next_id: &mut u32,
    depth: usize,
) -> Vec<(Offer, Vec<MenuEntry>)> {
    if depth >= 4 {
        return Vec::new();
    }
    let is_user_folder = offer
        .extension_id
        .starts_with(mioclip_runtime::types::FOLDER_ID_PREFIX)
        && offer.folder_children.is_some();
    if !is_user_folder && !offer.action.matcher.options_allow(&offer.options) {
        return Vec::new();
    }
    if catalog::is_extension_submenu(offer)
        && let Some(children) = &offer.folder_children
    {
        let mut visible: Vec<(Offer, Vec<MenuEntry>, bool)> = Vec::new();
        let mut pending_sep = false;
        for child in children {
            if child.is_separator {
                pending_sep = !visible.is_empty();
                continue;
            }
            for (resolved_child, grand) in preview_resolve_offers(child, next_id, depth + 1) {
                visible.push((resolved_child, grand, pending_sep));
                pending_sep = false;
            }
        }
        if catalog::submenu_should_flatten(offer, &offer.options) {
            return visible
                .into_iter()
                .map(|(child, grand, _)| (child, grand))
                .collect();
        }
        return match visible.len() {
            0 => Vec::new(),
            1 if offer.action.auto_unwrap => {
                let (only, grand, _) = visible.pop().unwrap();
                vec![(only, grand)]
            }
            _ => {
                let submenu = visible
                    .into_iter()
                    .map(|(child, grand, sep)| {
                        let is_pure_sub = child.folder_children.is_some()
                            || matches!(
                                child.action.kind,
                                mioclip_ext::runtime::CompiledKind::Submenu { .. }
                            );
                        let id = *next_id;
                        *next_id = next_id.saturating_add(1);
                        MenuEntry {
                            id,
                            title: child.action.title.clone(),
                            icon: child.custom_icon.clone().or(child.action.icon.clone()),
                            separator: sep,
                            deferred_wait: false,
                            primary_action: !is_pure_sub && !grand.is_empty(),
                            children: grand,
                        }
                    })
                    .collect();
                vec![(offer.clone(), submenu)]
            }
        };
    }
    let submenu = preview_offer_submenu(offer, next_id, depth);
    vec![(offer.clone(), submenu)]
}

pub(super) fn preview_offer_submenu(
    offer: &Offer,
    next_id: &mut u32,
    depth: usize,
) -> Vec<MenuEntry> {
    if depth >= 4 {
        return Vec::new();
    }
    if let Some(children) = &offer.folder_children {
        let mut out = Vec::new();
        let mut pending_sep = false;
        for child in children {
            if child.is_separator {
                pending_sep = !out.is_empty();
                continue;
            }
            for (resolved_child, nested) in preview_resolve_offers(child, next_id, depth + 1) {
                let is_pure_sub = resolved_child.folder_children.is_some()
                    || matches!(
                        resolved_child.action.kind,
                        mioclip_ext::runtime::CompiledKind::Submenu { .. }
                    );
                let id = *next_id;
                *next_id = next_id.saturating_add(1);
                out.push(MenuEntry {
                    id,
                    title: resolved_child.action.title.clone(),
                    icon: resolved_child
                        .custom_icon
                        .clone()
                        .or(resolved_child.action.icon.clone()),
                    separator: pending_sep,
                    deferred_wait: false,
                    primary_action: !is_pure_sub && !nested.is_empty(),
                    children: nested,
                });
                pending_sep = false;
            }
        }
        return out;
    }
    let nested_src = match &offer.action.kind {
        mioclip_ext::runtime::CompiledKind::Submenu { items } => items.as_slice(),
        _ if !offer.action.submenu.is_empty() => offer.action.submenu.as_slice(),
        _ => return Vec::new(),
    };
    preview_compiled_submenu(nested_src, next_id, depth + 1)
}

pub(super) fn offer_action(
    offer: &Offer,
    separator: bool,
    deferred_wait: bool,
    submenu: Vec<MenuEntry>,
) -> ActionOffer {
    let is_pure_sub = offer.folder_children.is_some()
        || matches!(
            offer.action.kind,
            mioclip_ext::runtime::CompiledKind::Submenu { .. }
        );
    ActionOffer {
        title: offer.action.title.clone(),
        icon: offer.custom_icon.clone().or(offer.action.icon.clone()),
        separator,
        deferred_wait,
        has_submenu: !submenu.is_empty(),
        primary_action: !is_pure_sub && !submenu.is_empty(),
        submenu,
    }
}

pub(super) fn offer_label(
    offer: &Offer,
    separator: bool,
    deferred_wait: bool,
    submenu: Vec<serde_json::Value>,
) -> serde_json::Value {
    let is_pure_sub = offer.folder_children.is_some()
        || matches!(
            offer.action.kind,
            mioclip_ext::runtime::CompiledKind::Submenu { .. }
        );
    json!({
        "title": offer.action.title,
        "icon": offer.custom_icon.as_ref().or(offer.action.icon.as_ref()),
        "separator": separator,
        "deferredWait": deferred_wait,
        "hasSubmenu": !submenu.is_empty(),
        "primaryAction": !is_pure_sub && !submenu.is_empty(),
        "submenu": submenu,
    })
}

pub(super) fn deliver(event: Message) {
    let mut m = MODEL.lock().unwrap();
    let Message::Show(s, hotkey) = event else {
        m.dismiss();
        return;
    };
    let deliver_started = std::time::Instant::now();
    let trigger_ok = hotkey
        || if s.is_hold() {
            m.prefs.hold_trigger
        } else {
            m.prefs.auto_trigger
        };
    if !trigger_ok || !catalog::allowed_with_rules(&m.compiled_rules, &s, hotkey) {
        tracing::debug!(
            process = %s.process,
            trigger_ok,
            hotkey,
            is_hold = s.is_hold(),
            "deliver suppressed by trigger/rules"
        );
        m.dismiss();
        return;
    }
    let match_started = std::time::Instant::now();
    let matched_top: Vec<Option<LiveButton>> = catalog::match_actions(&s, &m.actions, &m.options);
    let match_ms = match_started.elapsed().as_millis() as u64;
    enum TopMeta {
        Offer {
            offer: Box<Offer>,
            separator: bool,
            deferred_wait: bool,
        },
        Module {
            separator: bool,
        },
        Snippet {
            title: String,
        },
    }
    let mut top_buttons = Vec::new();
    let mut top_meta: Vec<TopMeta> = Vec::new();
    let mut separator = false;
    let deferred_policy = s.deferred.then(|| {
        let source_snap = win::window_snapshot(win::to_hwnd(s.hwnd), Some(&s.process));
        m.compiled_rules.action_policy_for_window(&source_snap)
    });

    if !s.deferred
        && let Some(snip) = mioclip_ext::snippet::parse_snippet(&s.text)
    {
        let label = if m.is_english() {
            format!("Install: {}", snip.name)
        } else {
            format!("安装: {}", snip.name)
        };
        top_buttons.push(LiveButton {
            target: mioclip_runtime::types::LiveAction::InstallSnippet {
                raw: s.text.clone(),
                name: snip.name,
            },
            text: String::new(),
            full_text: String::new(),
            html: None,
            process: s.process.clone(),
            deferred: None,
            can_paste: false,
            can_cut: false,
        });
        top_meta.push(TopMeta::Snippet { title: label });
        separator = true;
    }

    for item in matched_top {
        let Some(button) = item else {
            separator = !top_buttons.is_empty();
            continue;
        };
        if matches!(
            button.target,
            mioclip_runtime::types::LiveAction::ModuleAction(_)
        ) {
            top_meta.push(TopMeta::Module { separator });
            top_buttons.push(button);
            separator = false;
            continue;
        }
        let Some(offer) = button.offer(&m.actions).cloned() else {
            continue;
        };
        let is_pure_sub = offer.folder_children.is_some()
            || matches!(
                offer.action.kind,
                mioclip_ext::runtime::CompiledKind::Submenu { .. }
            );
        let deferred_wait = !is_pure_sub
            && (is_async_script_action(&offer.action)
                || (button.deferred.is_some()
                    && deferred_policy.as_ref().is_some_and(|p| {
                        !action_runner::is_direct_keystroke_builtin(&offer.action, p)
                    })));
        top_meta.push(TopMeta::Offer {
            offer: Box::new(offer),
            separator,
            deferred_wait,
        });
        top_buttons.push(button);
        separator = false;
    }
    if top_buttons.is_empty() {
        tracing::debug!(
            process = %s.process,
            chars = s.text.chars().count(),
            deferred = s.deferred,
            is_editable = s.is_editable,
            "deliver suppressed: no matching actions"
        );
        m.dismiss();
        return;
    }

    let top_count = top_buttons.len();
    let mut extra_buttons = Vec::new();
    let mut extra_roots = Vec::new();
    let mut labels = Vec::with_capacity(top_count);
    for (root_idx, meta) in top_meta.iter().enumerate() {
        match meta {
            TopMeta::Snippet { title } => {
                labels.push(json!({
                    "title": title,
                    "icon": "download",
                    "separator": false,
                    "deferredWait": false,
                    "hasSubmenu": false,
                    "primaryAction": false,
                    "submenu": [],
                }));
            }
            TopMeta::Module { separator } => {
                let btn = top_buttons[root_idx].clone();
                if let mioclip_runtime::types::LiveAction::ModuleAction(ref mod_t) = btn.target {
                    let submenu = if !mod_t.dynamic_submenu.is_empty() {
                        Model::build_dynamic_module_entries(
                            &mod_t.dynamic_submenu,
                            mod_t,
                            &btn,
                            &mut extra_buttons,
                            &mut extra_roots,
                            top_count,
                            root_idx,
                        )
                    } else {
                        Vec::new()
                    };
                    labels.push(json!({
                        "title": mod_t.title,
                        "icon": mod_t.icon,
                        "separator": *separator,
                        "deferredWait": mod_t.has_primary,
                        "hasSubmenu": !submenu.is_empty(),
                        "primaryAction": mod_t.has_primary && !submenu.is_empty(),
                        "submenu": submenu,
                    }));
                }
            }
            TopMeta::Offer {
                offer,
                separator,
                deferred_wait,
            } => {
                let is_sub = offer.folder_children.is_some()
                    || matches!(
                        offer.action.kind,
                        mioclip_ext::runtime::CompiledKind::Submenu { .. }
                    )
                    || !offer.action.submenu.is_empty();
                let submenu = if is_sub {
                    Model::build_menu_entries(
                        &s,
                        offer,
                        &m.actions,
                        &m.options,
                        deferred_policy.as_ref(),
                        &mut extra_buttons,
                        &mut extra_roots,
                        top_count,
                        root_idx,
                        0,
                    )
                } else {
                    Vec::new()
                };
                labels.push(offer_label(offer, *separator, *deferred_wait, submenu));
            }
        }
    }
    let mut button_roots: Vec<usize> = (0..top_count).collect();
    button_roots.extend(extra_roots);
    top_buttons.extend(extra_buttons);

    let scale_pt = if s.pos_level == mioclip_core::PosLevel::SelFull {
        (s.end_bottom.x, s.end_bottom.y)
    } else {
        (s.mouse_end.x, s.mouse_end.y)
    };
    #[cfg(windows)]
    let screen_layout = screens::ScreenLayout::current();
    #[cfg(windows)]
    let scale_screen = screen_layout.screen_for_point(scale_pt);
    #[cfg(windows)]
    let scale = scale_screen
        .map(|sc| f64::from(sc.scale))
        .unwrap_or_else(|| monitor_scale(scale_pt, s.hwnd));
    #[cfg(not(windows))]
    let scale = monitor_scale(scale_pt, s.hwnd);
    let anchor = s
        .anchor_with(m.prefs.bar_offset, scale)
        .unwrap_or_else(|| mioclip_core::Anchor::at(s.mouse_end, Place::Below));
    #[cfg(windows)]
    let anchor_screen = screen_layout
        .screen_for_point((anchor.x, anchor.avoid_bottom))
        .or(scale_screen);
    #[cfg(windows)]
    let work_area = anchor_screen
        .map(|sc| sc.work_logical)
        .or_else(|| monitor_work_area((anchor.x, anchor.avoid_bottom), scale));
    #[cfg(not(windows))]
    let work_area = monitor_work_area((anchor.x, anchor.avoid_bottom), scale);
    let bar_h = f64::from(m.prefs.bar_size.height_px() * m.prefs.ui_scale.factor());
    #[cfg(windows)]
    let to_logical_x = |x_px: i32| -> f64 {
        anchor_screen.map_or(x_px as f64 / scale, |sc| sc.phys_x_to_logical(x_px))
    };
    #[cfg(not(windows))]
    let to_logical_x = |x_px: i32| -> f64 { x_px as f64 / scale };
    #[cfg(windows)]
    let to_logical_y = |y_px: i32| -> f64 {
        anchor_screen.map_or(y_px as f64 / scale, |sc| sc.phys_y_to_logical(y_px))
    };
    #[cfg(not(windows))]
    let to_logical_y = |y_px: i32| -> f64 { y_px as f64 / scale };
    let above_y = to_logical_y(anchor.avoid_top) - bar_h;
    let below_y = to_logical_y(anchor.avoid_bottom);
    let fits_above = match work_area {
        Some([_, wt, _, _]) => above_y >= f64::from(wt) + 4.0,
        None => above_y >= 4.0,
    };
    let fits_below = match work_area {
        Some([_, _, _, wb]) => below_y + bar_h <= f64::from(wb) - 4.0,
        None => true,
    };
    let placed_above = match anchor.place {
        Place::Above => fits_above || !fits_below,
        Place::Below => !fits_below && fits_above,
    };
    let mut y = if placed_above {
        above_y
    } else if anchor.place == Place::Above
        && s.pos_level != mioclip_core::PosLevel::SelFull
        && (anchor.avoid_bottom - s.mouse_end.y) as f64 > 240.0 * scale
    {
        to_logical_y(s.mouse_end.y) + (14 + m.prefs.bar_offset) as f64
    } else {
        below_y
    };
    if let Some([_, wt, _, wb]) = work_area {
        let min_y = f64::from(wt) + 4.0;
        let max_y = (f64::from(wb) - (bar_h + 4.0)).max(min_y);
        y = y.clamp(min_y, max_y);
    }
    let trigger = if hotkey {
        stats::PopupTrigger::Hotkey
    } else if s.is_hold() {
        stats::PopupTrigger::Hold
    } else {
        stats::PopupTrigger::Selection
    };
    let rev = m.revision.wrapping_add(1);
    let anchor_x = to_logical_x(anchor.x) + m.prefs.bar_offset_x as f64;
    let place_str = if placed_above { "above" } else { "below" };
    crate::backend::model::clear_and_cancel(&mut m.active_cancel);
    m.last_anchor = Some((anchor_x, y, place_str, s.hwnd, work_area));
    m.last_scale = scale;
    m.current_labels = labels.clone();
    m.event = json!({
        "x": anchor_x,
        "y": y,
        "place": place_str,
        "labels": labels,
        "rev": rev,
        "workArea": work_area,
    })
    .to_string();
    m.revision = rev;
    m.buttons = top_buttons;
    m.button_roots = button_roots;
    m.source = s.hwnd;
    if s.hwnd != 0 {
        m.last_source = s.hwnd;
    }
    mioclip_core::hook::MouseHook::set_bar_active(true);
    m.stats.record_popup(trigger, stats::LocalNow::now());
    tracing::debug!(
        process = %s.process,
        method = ?s.method,
        pos_level = ?s.pos_level,
        place = place_str,
        anchor_x,
        y,
        mouse_start = ?s.mouse_start,
        mouse_end = ?s.mouse_end,
        deferred = s.deferred,
        chars = s.text.chars().count(),
        buttons = m.buttons.len(),
        match_ms,
        deliver_ms = deliver_started.elapsed().as_millis() as u64,
        rev,
        "deliver showing bar"
    );
    EVENT_WAITER.notify();
}

pub(super) struct EventWaiterState {
    notified: bool,
    waker: Option<std::task::Waker>,
}

pub(super) struct EventWaiter(Mutex<EventWaiterState>);

impl EventWaiter {
    const fn new() -> Self {
        Self(Mutex::new(EventWaiterState {
            notified: false,
            waker: None,
        }))
    }

    pub(super) fn notify(&self) {
        let waker = {
            let mut st = self.0.lock().unwrap();
            st.notified = true;
            st.waker.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    pub(super) fn wait(&self) -> WaitEventFuture<'_> {
        WaitEventFuture(self)
    }
}

pub(super) struct WaitEventFuture<'a>(&'a EventWaiter);

impl Future for WaitEventFuture<'_> {
    type Output = ();

    fn poll(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let mut st = self.0.0.lock().unwrap();
        if st.notified {
            st.notified = false;
            std::task::Poll::Ready(())
        } else {
            st.waker = Some(cx.waker().clone());
            std::task::Poll::Pending
        }
    }
}

pub(super) static EVENT_WAITER: EventWaiter = EventWaiter::new();
