//! Resource budgets, static sanitization, input validation, and safe template interpolation.

use std::collections::HashMap;

use serde_json::Value;

use crate::ui::schema::{
    NodeCommon, StyleRef, UiActionRef, UiActionSpec, UiDoc, UiMenuItem, UiNode, UiRect,
    UiSelectOption, UiTimerSpec,
};

pub const MAX_NODES: usize = 8_192;
pub const MAX_DEPTH: usize = 8;
pub const MAX_TEXT_CHARS: usize = 32_000;
pub const MAX_VIEW_TEXT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_STATE_BYTES: usize = 256 * 1024;
pub const MAX_UPDATE_JSON_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_BATCH_OPS: usize = 128;
pub const MAX_VIEW_STACK: usize = 4;
pub const MAX_INTERP_DEPTH: usize = 4;
pub const MAX_TIMERS_PER_VIEW: usize = 8;
pub const MIN_TIMER_INTERVAL_MS: u64 = 250;
pub const MAX_TIMER_INTERVAL_MS: u64 = 3_600_000;
const MAX_TIMER_PAYLOAD_BYTES: usize = 16 * 1024;

pub(crate) fn sanitize_timers(timers: Vec<UiTimerSpec>) -> Vec<UiTimerSpec> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(timers.len().min(MAX_TIMERS_PER_VIEW));
    for mut t in timers {
        if out.len() >= MAX_TIMERS_PER_VIEW {
            break;
        }
        let id: String = t.id.trim().chars().take(64).collect();
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        t.id = id;
        t.interval_ms = t
            .interval_ms
            .clamp(MIN_TIMER_INTERVAL_MS, MAX_TIMER_INTERVAL_MS);
        t.action = t.action.and_then(|a| {
            let trimmed: String = a.trim().chars().take(64).collect();
            (!trimmed.is_empty()).then_some(trimmed)
        });
        if let Some(p) = &t.payload
            && json_byte_size(p) > MAX_TIMER_PAYLOAD_BYTES
        {
            t.payload = None;
        }
        out.push(t);
    }
    out
}

pub(crate) fn clamp_text(s: &mut String) {
    if s.chars().count() > MAX_TEXT_CHARS {
        let mut out: String = s.chars().take(MAX_TEXT_CHARS).collect();
        out.push('…');
        *s = out;
    }
}

pub(crate) fn sanitize_style_ref(style: &mut Option<StyleRef>) {
    if let Some(StyleRef::Inline(s)) = style {
        s.clamp();
    }
}

pub(crate) fn sanitize_rect(rect: &mut Option<UiRect>) {
    if let Some(r) = rect.take() {
        *rect = Some(r.clamp());
    }
}

pub(crate) fn sanitize_common(common: &mut NodeCommon) {
    sanitize_rect(&mut common.rect);
    sanitize_style_ref(&mut common.style);
    if let Some(items) = &mut common.context_menu {
        sanitize_menu_items(items);
        if items.is_empty() {
            common.context_menu = None;
        }
    }
    if let Some(id) = &mut common.id {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            common.id = None;
        } else if trimmed.len() != id.len() {
            *id = trimmed.to_owned();
        }
    }
}

pub(crate) fn sanitize_action_map(on: &mut HashMap<String, UiActionRef>) {
    for r in on.values_mut() {
        if let UiActionRef::Inline(spec) = r {
            spec.clamp();
        }
    }
}

pub(crate) fn sanitize_select_options(options: &mut Vec<UiSelectOption>) {
    const MAX_SELECT_OPTIONS: usize = 256;
    const MAX_SELECT_KEYWORDS: usize = 16;
    if options.len() > MAX_SELECT_OPTIONS {
        options.truncate(MAX_SELECT_OPTIONS);
    }
    for opt in options.iter_mut() {
        clamp_text(&mut opt.label);
        clamp_text(&mut opt.value);
        if let Some(mut g) = opt.group.take() {
            clamp_text(&mut g);
            let trimmed = g.trim();
            if !trimmed.is_empty() {
                opt.group = Some(trimmed.to_owned());
            }
        }
        if opt.keywords.len() > MAX_SELECT_KEYWORDS {
            opt.keywords.truncate(MAX_SELECT_KEYWORDS);
        }
        opt.keywords.retain_mut(|kw| {
            clamp_text(kw);
            let trimmed = kw.trim();
            if trimmed.is_empty() {
                false
            } else {
                if trimmed.len() != kw.len() {
                    *kw = trimmed.to_owned();
                }
                true
            }
        });
    }
}

pub(crate) fn sanitize_menu_items(items: &mut Vec<UiMenuItem>) {
    const MAX_MENU_ITEMS: usize = 32;
    if items.len() > MAX_MENU_ITEMS {
        items.truncate(MAX_MENU_ITEMS);
    }
    for item in items.iter_mut() {
        if item.divider {
            continue;
        }
        clamp_text(&mut item.label);
        if let Some(sc) = item.shortcut.take() {
            let trimmed = sc.trim();
            if !trimmed.is_empty() {
                item.shortcut = Some(trimmed.chars().take(32).collect());
            }
        }
        let shorthand = UiActionSpec {
            copy: item.copy.take(),
            paste: item.paste.take(),
            speak: item.speak.take(),
            lang: item.lang.take(),
            audio_url: item.audio_url.take(),
            open_url: item.open_url.take(),
            detach: item.detach.take(),
            pin: item.pin.take(),
            close: item.close.take(),
            pop: item.pop.take(),
            open_settings: item.open_settings.take(),
            action: item.action.take(),
            payload: item.payload.take(),
            confirm: item.confirm.take(),
            ..Default::default()
        };
        if !shorthand.is_empty() {
            item.on
                .entry("press".to_owned())
                .or_insert_with(|| UiActionRef::Inline(Box::new(shorthand)));
        }
        sanitize_action_map(&mut item.on);
    }
}

/// Sanitizes card input values. Single-line inputs strip newlines and apply
/// optional `inputType` filtering (`integer` / `number`); multiline inputs
/// normalize `\r\n` / `\r` to `\n` and preserve line breaks. Both enforce
/// optional `maxLength` in Unicode scalar values.
pub fn sanitize_input_value_with_multiline(
    raw: &str,
    input_type: Option<&str>,
    max_length: Option<u32>,
    multiline: bool,
) -> String {
    let filtered = if multiline {
        raw.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        let single_line: String = raw.chars().filter(|&c| c != '\r' && c != '\n').collect();
        match input_type.map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("integer" | "int") => {
                let mut out = String::with_capacity(single_line.len());
                for (i, ch) in single_line.chars().enumerate() {
                    if ch.is_ascii_digit() || (ch == '-' && i == 0) {
                        out.push(ch);
                    }
                }
                out
            }
            Some("number" | "decimal") => {
                let mut out = String::with_capacity(single_line.len());
                let mut saw_dot = false;
                for (i, ch) in single_line.chars().enumerate() {
                    if ch.is_ascii_digit() || (ch == '-' && i == 0) {
                        out.push(ch);
                    } else if ch == '.' && !saw_dot {
                        saw_dot = true;
                        out.push(ch);
                    }
                }
                out
            }
            _ => single_line,
        }
    };
    if let Some(limit) = max_length {
        filtered.chars().take(limit as usize).collect()
    } else {
        filtered
    }
}

/// Enforces single-line text, optional `inputType` filtering (`integer` / `number`),
/// and optional `maxLength` Unicode character limit on card input values.
pub fn sanitize_input_value(
    raw: &str,
    input_type: Option<&str>,
    max_length: Option<u32>,
) -> String {
    sanitize_input_value_with_multiline(raw, input_type, max_length, false)
}

fn push_json_scalar(out: &mut String, val: &Value) {
    match val {
        Value::String(s) => out.push_str(s),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::Null => {}
        other => out.push_str(&other.to_string()),
    }
}

fn resolve_state_path<'a>(state: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = state;
    let mut segs = 0usize;
    for seg in path.split('.') {
        if seg.is_empty() {
            return None;
        }
        segs += 1;
        if segs > MAX_INTERP_DEPTH {
            return None;
        }
        match cur {
            Value::Object(map) => {
                cur = map.get(seg)?;
            }
            Value::Array(arr) => {
                let idx: usize = seg.parse().ok()?;
                cur = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    if segs == 0 { None } else { Some(cur) }
}

/// Replaces `{{values.<id>}}` and `{{state.<dot.path>}}` placeholders in built-in
/// action strings with live control values and view state (max depth 4, no expressions).
pub fn interpolate_template(
    template: &str,
    values: &HashMap<String, Value>,
    state: &Value,
) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("}}") else {
            out.push_str("{{");
            rest = after_open;
            continue;
        };
        let expr = after_open[..end].trim();
        if let Some(key) = expr.strip_prefix("values.") {
            if let Some(val) = values.get(key.trim()) {
                push_json_scalar(&mut out, val);
            }
        } else if let Some(path) = expr.strip_prefix("state.") {
            if let Some(val) = resolve_state_path(state, path.trim()) {
                push_json_scalar(&mut out, val);
            }
        } else {
            out.push_str(&rest[start..start + 2 + end + 2]);
        }
        rest = &after_open[end + 2..];
    }
    out.push_str(rest);
    out
}

/// Backward-compatible wrapper replacing `{{values.<key>}}` placeholders.
pub fn interpolate_ui_values(template: &str, values: &HashMap<String, Value>) -> String {
    interpolate_template(template, values, &Value::Null)
}

pub(crate) fn sanitize_node(
    node: &mut UiNode,
    depth: usize,
    count: &mut usize,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("card nesting depth exceeds {MAX_DEPTH}"));
    }
    *count += 1;
    if *count > MAX_NODES {
        return Err(format!("card node count exceeds {MAX_NODES}"));
    }
    if let Some(common) = node.common_mut() {
        sanitize_common(common);
    }
    match node {
        UiNode::Row { on, children, .. } => {
            sanitize_action_map(on);
            for ch in children {
                sanitize_node(ch, depth + 1, count)?;
            }
        }
        UiNode::Col { on, children, .. } => {
            sanitize_action_map(on);
            for ch in children {
                sanitize_node(ch, depth + 1, count)?;
            }
        }
        UiNode::Group {
            title,
            on,
            children,
            ..
        } => {
            clamp_text(title);
            sanitize_action_map(on);
            for ch in children {
                sanitize_node(ch, depth + 1, count)?;
            }
        }
        UiNode::Tabs {
            value, tabs, on, ..
        } => {
            if value.is_empty()
                && let Some(first) = tabs.first()
            {
                *value = first.id.clone();
            }
            sanitize_action_map(on);
            for tab in tabs {
                clamp_text(&mut tab.label);
                for ch in &mut tab.children {
                    sanitize_node(ch, depth + 1, count)?;
                }
            }
        }
        UiNode::ListItem {
            title,
            subtitle,
            trailing,
            search_text,
            copy,
            paste,
            speak,
            lang,
            audio_url,
            open_url,
            close,
            action,
            payload,
            on,
            ..
        } => {
            clamp_text(title);
            if let Some(sub) = subtitle {
                clamp_text(sub);
            }
            if let Some(tr) = trailing {
                clamp_text(tr);
            }
            if let Some(st) = search_text {
                clamp_text(st);
            }
            let shorthand = UiActionSpec {
                copy: copy.take(),
                paste: paste.take(),
                speak: speak.take(),
                lang: lang.take(),
                audio_url: audio_url.take(),
                open_url: open_url.take(),
                close: close.take(),
                action: action.take(),
                payload: payload.take(),
                ..Default::default()
            };
            if !shorthand.is_empty() {
                on.entry("press".to_owned())
                    .or_insert_with(|| UiActionRef::Inline(Box::new(shorthand)));
            }
            sanitize_action_map(on);
        }
        UiNode::Canvas {
            width,
            height,
            on,
            children,
            ..
        } => {
            *width = width
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(40.0, 1200.0));
            *height = height
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(24.0, 1200.0));
            sanitize_action_map(on);
            for ch in children {
                sanitize_node(ch, depth + 1, count)?;
            }
        }
        UiNode::Scroll {
            height,
            max_height,
            estimated_item_height,
            on,
            children,
            ..
        } => {
            *height = height
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(24.0, 640.0));
            *max_height = max_height
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(24.0, 640.0));
            *estimated_item_height = estimated_item_height
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(16.0, 600.0));
            sanitize_action_map(on);
            for ch in children {
                sanitize_node(ch, depth + 1, count)?;
            }
        }
        UiNode::Text { text, .. } | UiNode::Markdown { text, .. } => {
            clamp_text(text);
        }
        UiNode::Diff {
            original,
            modified,
            mode,
            original_label,
            modified_label,
            ..
        } => {
            clamp_text(original);
            clamp_text(modified);
            *mode = mode
                .as_deref()
                .and_then(|m| match m.trim().to_ascii_lowercase().as_str() {
                    "inline" => Some("inline".to_owned()),
                    "split" => Some("split".to_owned()),
                    "result" => Some("result".to_owned()),
                    _ => None,
                });
            for lbl in [original_label, modified_label] {
                if let Some(s) = lbl.as_mut() {
                    *s = s.chars().take(64).collect();
                }
            }
        }
        UiNode::Icon { size, .. } => {
            *size = size.filter(|x| x.is_finite()).map(|x| x.clamp(10.0, 64.0));
        }
        UiNode::Image {
            src,
            svg,
            data_uri,
            file_path,
            remote_url,
            width,
            height,
            on,
            ..
        } => {
            *width = width
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(16.0, 640.0));
            *height = height
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(16.0, 640.0));
            sanitize_action_map(on);
            if svg.is_none()
                && data_uri.is_none()
                && file_path.is_none()
                && remote_url.is_none()
                && !src.trim().is_empty()
            {
                resolve_image_into_fields(src, svg, data_uri, file_path, remote_url);
            }
        }
        UiNode::Progress { value, label, .. } => {
            *value = value.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1.0));
            if let Some(lbl) = label {
                clamp_text(lbl);
            }
        }
        UiNode::Divider { .. } => {}
        UiNode::Spacer { size, .. } => {
            *size = size.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 240.0));
        }
        UiNode::Button {
            label,
            tooltip,
            copy,
            paste,
            speak,
            lang,
            audio_url,
            open_url,
            detach,
            pin,
            close,
            open_settings,
            action,
            payload,
            on,
            ..
        } => {
            if let Some(lbl) = label {
                clamp_text(lbl);
            }
            if let Some(tip) = tooltip {
                clamp_text(tip);
            }
            let shorthand = UiActionSpec {
                copy: copy.take(),
                paste: paste.take(),
                speak: speak.take(),
                lang: lang.take(),
                audio_url: audio_url.take(),
                open_url: open_url.take(),
                detach: detach.take(),
                pin: pin.take(),
                close: close.take(),
                open_settings: open_settings.take(),
                action: action.take(),
                payload: payload.take(),
                ..Default::default()
            };
            if !shorthand.is_empty() {
                on.entry("press".to_owned())
                    .or_insert_with(|| UiActionRef::Inline(Box::new(shorthand)));
            }
            sanitize_action_map(on);
        }
        UiNode::Menu {
            label,
            tooltip,
            placement,
            align,
            width,
            items,
            ..
        } => {
            if let Some(lbl) = label {
                clamp_text(lbl);
            }
            if let Some(tip) = tooltip {
                clamp_text(tip);
            }
            *placement = Some(match placement.as_deref() {
                Some(p) if p.eq_ignore_ascii_case("top") => "top".to_owned(),
                Some(p) if p.eq_ignore_ascii_case("bottom") => "bottom".to_owned(),
                _ => "auto".to_owned(),
            });
            *align = align.as_deref().and_then(|a| {
                if a.eq_ignore_ascii_case("start") {
                    Some("start".to_owned())
                } else if a.eq_ignore_ascii_case("center") {
                    Some("center".to_owned())
                } else if a.eq_ignore_ascii_case("end") {
                    Some("end".to_owned())
                } else {
                    None
                }
            });
            *width = width
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(120.0, 360.0));
            sanitize_menu_items(items);
        }
        UiNode::Select {
            placeholder,
            empty_text,
            options,
            on,
            ..
        } => {
            if let Some(ph) = placeholder {
                clamp_text(ph);
            }
            if let Some(et) = empty_text {
                clamp_text(et);
            }
            sanitize_select_options(options);
            sanitize_action_map(on);
        }
        UiNode::Toggle { label, on, .. } => {
            if let Some(lbl) = label {
                clamp_text(lbl);
            }
            sanitize_action_map(on);
        }
        UiNode::Slider {
            value,
            min,
            max,
            step,
            label,
            unit,
            on,
            ..
        } => {
            if !min.is_finite() {
                *min = 0.0;
            }
            if !max.is_finite() || *max < *min {
                *max = *min + 100.0;
            }
            *step = step.filter(|s| s.is_finite() && *s > 0.0);
            if !value.is_finite() {
                *value = *min;
            }
            *value = value.clamp(*min, *max);
            if let Some(lbl) = label {
                clamp_text(lbl);
            }
            if let Some(u) = unit {
                clamp_text(u);
            }
            sanitize_action_map(on);
        }
        UiNode::Input {
            value,
            input_type,
            max_length,
            multiline,
            rows,
            on,
            ..
        } => {
            *max_length = max_length.map(|n| n.clamp(1, 4_000));
            *rows = rows.map(|r| r.clamp(2, 12));
            clamp_text(value);
            *value = sanitize_input_value_with_multiline(
                value,
                input_type.as_deref(),
                *max_length,
                *multiline,
            );
            sanitize_action_map(on);
        }
        UiNode::Unknown => {}
    }
    Ok(())
}

pub(crate) fn resolve_image_into_fields(
    src: &str,
    svg: &mut Option<String>,
    data_uri: &mut Option<String>,
    file_path: &mut Option<String>,
    remote_url: &mut Option<String>,
) {
    *svg = None;
    *data_uri = None;
    *file_path = None;
    *remote_url = None;
    if crate::media::is_remote_image_url(src) {
        *remote_url = Some(src.trim().to_owned());
    } else if !src.trim().is_empty() {
        match crate::media::resolve_image_source(src) {
            Ok(crate::media::ResolvedImage::Svg(s)) => *svg = Some(s),
            Ok(crate::media::ResolvedImage::DataUri(u)) => *data_uri = Some(u),
            Ok(crate::media::ResolvedImage::FilePath(p)) => *file_path = Some(p),
            Err(e) => {
                tracing::warn!(error = %e, "card image rejected");
            }
        }
    }
}

pub(crate) fn collect_defaults_from_node(node: &UiNode, out: &mut HashMap<String, Value>) {
    match node {
        UiNode::Select { common, value, .. } | UiNode::Input { common, value, .. } => {
            if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                out.entry(id.to_owned())
                    .or_insert_with(|| Value::String(value.clone()));
            }
        }
        UiNode::Toggle {
            common, checked, ..
        } => {
            if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                out.entry(id.to_owned()).or_insert(Value::Bool(*checked));
            }
        }
        UiNode::Slider { common, value, .. } => {
            if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                out.entry(id.to_owned())
                    .or_insert_with(|| serde_json::json!(*value));
            }
        }
        UiNode::Tabs {
            common,
            value,
            tabs,
            ..
        } => {
            if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                let eff = if !value.is_empty() {
                    value.clone()
                } else {
                    tabs.first().map(|t| t.id.clone()).unwrap_or_default()
                };
                out.entry(id.to_owned())
                    .or_insert_with(|| Value::String(eff));
            }
            for tab in tabs {
                for ch in &tab.children {
                    collect_defaults_from_node(ch, out);
                }
            }
        }
        UiNode::Row { children, .. }
        | UiNode::Col { children, .. }
        | UiNode::Canvas { children, .. }
        | UiNode::Scroll { children, .. }
        | UiNode::Group { children, .. } => {
            for ch in children {
                collect_defaults_from_node(ch, out);
            }
        }
        _ => {}
    }
}

pub(crate) fn json_byte_size(v: &Value) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX, |b| b.len())
}

impl UiDoc {
    /// Validates and clamps dimensions, styles, depth, node count, state budget, and image sources.
    pub fn sanitize(mut self) -> Result<Self, String> {
        self.width = self
            .width
            .filter(|x| x.is_finite())
            .map(|x| x.clamp(220.0, 720.0));
        self.max_height = self
            .max_height
            .filter(|x| x.is_finite())
            .map(|x| x.clamp(160.0, 640.0));
        if let Some(title) = &mut self.title {
            clamp_text(title);
        }
        if let Some(help) = self.help.take() {
            let mut clamped = help;
            clamp_text(&mut clamped);
            if !clamped.trim().is_empty() {
                self.help = Some(clamped);
            }
        }
        if let Some(src) = &mut self.source {
            clamp_text(src);
        }
        if let Some(cp) = &mut self.copy_text {
            clamp_text(cp);
        }
        if json_byte_size(&self.state) > MAX_STATE_BYTES {
            return Err(format!("card state exceeds {MAX_STATE_BYTES} bytes"));
        }
        self.window = self.window.sanitized();
        for st in self.styles.values_mut() {
            st.clamp();
        }
        for act in self.actions.values_mut() {
            act.clamp();
        }
        sanitize_action_map(&mut self.shortcuts);
        sanitize_action_map(&mut self.on);
        self.timers = sanitize_timers(self.timers);
        let mut count = 0usize;
        if let Some(header) = &mut self.header {
            sanitize_node(header, 0, &mut count)?;
        }
        for block in &mut self.blocks {
            sanitize_node(block, 0, &mut count)?;
        }
        if let Some(footer) = &mut self.footer {
            sanitize_node(footer, 0, &mut count)?;
        }
        Ok(self)
    }

    /// Resolves a named or inline action reference against `self.actions`.
    pub fn resolve_action<'a>(&'a self, r: &'a UiActionRef) -> Option<&'a UiActionSpec> {
        match r {
            UiActionRef::Inline(spec) => Some(spec),
            UiActionRef::Named(name) => self.actions.get(name),
        }
    }

    /// Collects initial/default control values from every `Select`, `Toggle`, `Tabs`, and `Input` node.
    pub fn collect_default_values(&self) -> HashMap<String, Value> {
        let mut out = HashMap::new();
        if let Some(header) = &self.header {
            collect_defaults_from_node(header, &mut out);
        }
        for block in &self.blocks {
            collect_defaults_from_node(block, &mut out);
        }
        if let Some(footer) = &self.footer {
            collect_defaults_from_node(footer, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_combobox_fields_deserialize_and_sanitize() {
        let mut raw_keywords: Vec<String> = (0..20).map(|i| format!(" kw-{i} ")).collect();
        raw_keywords.push("   ".to_owned());
        let doc: UiDoc = serde_json::from_value::<UiDoc>(serde_json::json!({
            "blocks": [{
                "type": "select",
                "id": "model",
                "value": "",
                "placeholder": "Pick a model",
                "searchable": true,
                "clearable": true,
                "emptyText": "No models",
                "options": [{
                    "label": "GPT-4o mini",
                    "value": "gpt-4o-mini",
                    "group": " OpenAI ",
                    "keywords": raw_keywords
                }]
            }]
        }))
        .expect("deserialize combobox select")
        .sanitize()
        .expect("sanitize combobox select");

        let UiNode::Select {
            searchable,
            clearable,
            empty_text,
            options,
            ..
        } = &doc.blocks[0]
        else {
            panic!("expected UiNode::Select");
        };
        assert!(*searchable);
        assert!(*clearable);
        assert_eq!(empty_text.as_deref(), Some("No models"));
        assert_eq!(options[0].group.as_deref(), Some("OpenAI"));
        assert_eq!(options[0].keywords.len(), 16);
        assert_eq!(options[0].keywords[0], "kw-0");
    }
}
