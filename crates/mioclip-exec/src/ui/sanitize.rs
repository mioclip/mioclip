//! Resource budgets, static sanitization, input validation, and safe template interpolation.

use std::collections::HashMap;

use serde_json::Value;

use crate::ui::schema::{
    CardActionRef, CardActionSpec, CardMenuItem, CardNode, CardRect, CardSelectOption, NodeCommon,
    ResultCardDoc, StyleRef,
};

pub const MAX_NODES: usize = 512;
pub const MAX_DEPTH: usize = 8;
pub const MAX_TEXT_CHARS: usize = 32_000;
pub const MAX_VIEW_TEXT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_STATE_BYTES: usize = 256 * 1024;
pub const MAX_UPDATE_JSON_BYTES: usize = 512 * 1024;
pub const MAX_BATCH_OPS: usize = 128;
pub const MAX_VIEW_STACK: usize = 4;
pub const MAX_INTERP_DEPTH: usize = 4;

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

pub(crate) fn sanitize_rect(rect: &mut Option<CardRect>) {
    if let Some(r) = rect.take() {
        *rect = Some(r.clamp());
    }
}

pub(crate) fn sanitize_common(common: &mut NodeCommon) {
    sanitize_rect(&mut common.rect);
    sanitize_style_ref(&mut common.style);
    if let Some(id) = &mut common.id {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            common.id = None;
        } else if trimmed.len() != id.len() {
            *id = trimmed.to_owned();
        }
    }
}

pub(crate) fn sanitize_action_map(on: &mut HashMap<String, CardActionRef>) {
    for r in on.values_mut() {
        if let CardActionRef::Inline(spec) = r {
            spec.clamp();
        }
    }
}

pub(crate) fn sanitize_select_options(options: &mut Vec<CardSelectOption>) {
    const MAX_SELECT_OPTIONS: usize = 256;
    if options.len() > MAX_SELECT_OPTIONS {
        options.truncate(MAX_SELECT_OPTIONS);
    }
    for opt in options.iter_mut() {
        clamp_text(&mut opt.label);
        clamp_text(&mut opt.value);
    }
}

pub(crate) fn sanitize_menu_items(items: &mut Vec<CardMenuItem>) {
    const MAX_MENU_ITEMS: usize = 32;
    if items.len() > MAX_MENU_ITEMS {
        items.truncate(MAX_MENU_ITEMS);
    }
    for item in items.iter_mut() {
        if item.divider {
            continue;
        }
        clamp_text(&mut item.label);
        let shorthand = CardActionSpec {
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
                .or_insert_with(|| CardActionRef::Inline(Box::new(shorthand)));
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
pub fn interpolate_card_values(template: &str, values: &HashMap<String, Value>) -> String {
    interpolate_template(template, values, &Value::Null)
}

pub(crate) fn sanitize_node(
    node: &mut CardNode,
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
        CardNode::Row { children, .. } => {
            for ch in children {
                sanitize_node(ch, depth + 1, count)?;
            }
        }
        CardNode::Col { on, children, .. } => {
            sanitize_action_map(on);
            for ch in children {
                sanitize_node(ch, depth + 1, count)?;
            }
        }
        CardNode::Group {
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
        CardNode::Tabs {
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
        CardNode::ListItem {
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
            let shorthand = CardActionSpec {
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
                    .or_insert_with(|| CardActionRef::Inline(Box::new(shorthand)));
            }
            sanitize_action_map(on);
        }
        CardNode::Canvas {
            width,
            height,
            children,
            ..
        } => {
            *width = width
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(40.0, 1200.0));
            *height = height
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(24.0, 1200.0));
            for ch in children {
                sanitize_node(ch, depth + 1, count)?;
            }
        }
        CardNode::Scroll {
            height,
            max_height,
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
            sanitize_action_map(on);
            for ch in children {
                sanitize_node(ch, depth + 1, count)?;
            }
        }
        CardNode::Text { text, .. } | CardNode::Markdown { text, .. } => {
            clamp_text(text);
        }
        CardNode::Icon { size, .. } => {
            *size = size.filter(|x| x.is_finite()).map(|x| x.clamp(10.0, 64.0));
        }
        CardNode::Image {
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
        CardNode::Progress { value, label, .. } => {
            *value = value.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1.0));
            if let Some(lbl) = label {
                clamp_text(lbl);
            }
        }
        CardNode::Divider { .. } => {}
        CardNode::Spacer { size, .. } => {
            *size = size.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 240.0));
        }
        CardNode::Button {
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
            let shorthand = CardActionSpec {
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
                    .or_insert_with(|| CardActionRef::Inline(Box::new(shorthand)));
            }
            sanitize_action_map(on);
        }
        CardNode::Menu {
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
        CardNode::Select { options, on, .. } => {
            sanitize_select_options(options);
            sanitize_action_map(on);
        }
        CardNode::Toggle { label, on, .. } => {
            if let Some(lbl) = label {
                clamp_text(lbl);
            }
            sanitize_action_map(on);
        }
        CardNode::Input {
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
        CardNode::Unknown => {}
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

pub(crate) fn collect_defaults_from_node(node: &CardNode, out: &mut HashMap<String, Value>) {
    match node {
        CardNode::Select { common, value, .. } | CardNode::Input { common, value, .. } => {
            if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                out.entry(id.to_owned())
                    .or_insert_with(|| Value::String(value.clone()));
            }
        }
        CardNode::Toggle {
            common, checked, ..
        } => {
            if let Some(id) = common.id.as_deref().filter(|s| !s.is_empty()) {
                out.entry(id.to_owned()).or_insert(Value::Bool(*checked));
            }
        }
        CardNode::Tabs {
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
        CardNode::Row { children, .. }
        | CardNode::Col { children, .. }
        | CardNode::Canvas { children, .. }
        | CardNode::Scroll { children, .. }
        | CardNode::Group { children, .. } => {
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

impl ResultCardDoc {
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
    pub fn resolve_action<'a>(&'a self, r: &'a CardActionRef) -> Option<&'a CardActionSpec> {
        match r {
            CardActionRef::Inline(spec) => Some(spec),
            CardActionRef::Named(name) => self.actions.get(name),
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
