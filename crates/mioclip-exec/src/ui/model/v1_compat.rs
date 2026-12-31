//! Insert position helper, V1 compatibility `UiDoc::apply_patch`, and reorder tests.

use super::*;

#[derive(Debug, Clone, Copy)]
pub(super) enum InsertPosition {
    Append,
    Prepend,
    At(usize),
}

pub(super) fn insert_into_vec(
    list: &mut Vec<NodeKey>,
    pos: InsertPosition,
    mut added: Vec<NodeKey>,
) {
    match pos {
        InsertPosition::Append => list.extend(added),
        InsertPosition::Prepend => {
            added.extend(std::mem::take(list));
            *list = added;
        }
        InsertPosition::At(index) => {
            let at = index.min(list.len());
            list.splice(at..at, added);
        }
    }
}

// ---------------------------------------------------------------------------
// V1 compatibility `UiDoc::apply_patch`
// ---------------------------------------------------------------------------

impl UiDoc {
    /// Applies a V1-compatible partial patch to the node matching `target_id`.
    pub fn apply_patch(&mut self, target_id: &str, mut patch: UiNodePatch) -> bool {
        let mut count = 0usize;
        sanitize_style_ref(&mut patch.style);
        if let Some(sub) = &mut patch.subtitle {
            clamp_text(sub);
        }
        if let Some(tr) = &mut patch.trailing {
            clamp_text(tr);
        }
        if let Some(rep) = &mut patch.replace
            && sanitize_node(rep, 1, &mut count).is_err()
        {
            return false;
        }
        if let Some(children) = &mut patch.children {
            for ch in children {
                if sanitize_node(ch, 1, &mut count).is_err() {
                    return false;
                }
            }
        }
        let bump_value = patch.value.is_some() || patch.checked.is_some();
        let bump_collapsed = patch.collapsed.is_some();
        let applied = if let Some(header) = &mut self.header
            && v1_patch_node_recursive(header, target_id, &patch)
        {
            true
        } else if self
            .blocks
            .iter_mut()
            .any(|block| v1_patch_node_recursive(block, target_id, &patch))
        {
            true
        } else if let Some(footer) = &mut self.footer
            && v1_patch_node_recursive(footer, target_id, &patch)
        {
            true
        } else {
            false
        };
        if applied && (bump_value || bump_collapsed) {
            let rev = self.patched_revs.entry(target_id.to_owned()).or_insert(0);
            *rev += 1;
        }
        applied
    }
}

fn v1_apply_text_patch(target: &mut String, patch: &UiNodePatch) {
    if let Some(t) = &patch.text {
        *target = t.clone();
        clamp_text(target);
    } else if let Some(add) = &patch.append_text {
        target.push_str(add);
        clamp_text(target);
    }
}

fn v1_patch_node_recursive(node: &mut UiNode, target_id: &str, patch: &UiNodePatch) -> bool {
    if node.id() == Some(target_id) {
        if let Some(replacement) = &patch.replace {
            *node = (**replacement).clone();
            return true;
        }
        if let Some(common) = node.common_mut() {
            if let Some(h) = patch.hidden {
                common.hidden = h;
            }
            if let Some(st) = &patch.style {
                common.style = Some(st.clone());
            }
            if let Some(items) = &patch.context_menu {
                let mut clean = items.clone();
                sanitize_menu_items(&mut clean);
                common.context_menu = (!clean.is_empty()).then_some(clean);
            }
        }
        match node {
            UiNode::Group {
                title,
                status,
                collapsed,
                children,
                ..
            } => {
                if let Some(t) = &patch.title {
                    *title = t.clone();
                    clamp_text(title);
                }
                if let Some(s) = &patch.status {
                    *status = Some(s.clone());
                }
                if let Some(c) = patch.collapsed {
                    *collapsed = c;
                }
                if let Some(ch) = &patch.children {
                    *children = ch.clone();
                }
                return true;
            }
            UiNode::Tabs { value, .. } => {
                let mut hit =
                    patch.hidden.is_some() || patch.style.is_some() || patch.context_menu.is_some();
                if let Some(v) = &patch.value {
                    *value = v.clone();
                    hit = true;
                }
                return hit;
            }
            UiNode::ListItem {
                title,
                subtitle,
                trailing,
                selected,
                disabled,
                ..
            } => {
                let mut hit =
                    patch.hidden.is_some() || patch.style.is_some() || patch.context_menu.is_some();
                if let Some(t) = &patch.title {
                    *title = t.clone();
                    clamp_text(title);
                    hit = true;
                }
                if let Some(sub) = &patch.subtitle {
                    let mut s = sub.clone();
                    clamp_text(&mut s);
                    *subtitle = (!s.is_empty()).then_some(s);
                    hit = true;
                }
                if let Some(tr) = &patch.trailing {
                    let mut s = tr.clone();
                    clamp_text(&mut s);
                    *trailing = (!s.is_empty()).then_some(s);
                    hit = true;
                }
                if let Some(sel) = patch.selected {
                    *selected = sel;
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            UiNode::Row { children, .. }
            | UiNode::Col { children, .. }
            | UiNode::Canvas { children, .. }
            | UiNode::Scroll { children, .. } => {
                let mut hit =
                    patch.hidden.is_some() || patch.style.is_some() || patch.context_menu.is_some();
                if let Some(ch) = &patch.children {
                    *children = ch.clone();
                    hit = true;
                }
                return hit;
            }
            UiNode::Text { text, .. } | UiNode::Markdown { text, .. } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if patch.text.is_some() || patch.append_text.is_some() {
                    v1_apply_text_patch(text, patch);
                    hit = true;
                }
                return hit;
            }
            UiNode::Diff {
                original,
                modified,
                mode,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(o) = &patch.original {
                    *original = o.clone();
                    hit = true;
                }
                if let Some(m) = &patch.modified {
                    *modified = m.clone();
                    hit = true;
                } else if patch.append_text.is_some() {
                    v1_apply_text_patch(modified, patch);
                    hit = true;
                }
                if let Some(m) = &patch.mode {
                    *mode = match m.trim().to_ascii_lowercase().as_str() {
                        "inline" => Some("inline".to_owned()),
                        "split" => Some("split".to_owned()),
                        "result" => Some("result".to_owned()),
                        _ => None,
                    };
                    hit = true;
                }
                return hit;
            }
            UiNode::Progress { value, label, .. } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(v) = &patch.value
                    && let Ok(f) = v.parse::<f32>()
                {
                    *value = Some(f.clamp(0.0, 1.0));
                    hit = true;
                }
                if let Some(l) = &patch.label {
                    *label = Some(l.clone());
                    hit = true;
                }
                return hit;
            }
            UiNode::Icon { .. } | UiNode::Divider { .. } => {
                return patch.hidden.is_some() || patch.style.is_some();
            }
            UiNode::Spacer { .. } => {
                return patch.hidden.is_some();
            }
            UiNode::Button {
                label,
                variant,
                disabled,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(l) = &patch.label {
                    *label = Some(l.clone());
                    hit = true;
                }
                if let Some(v) = &patch.variant {
                    *variant = Some(v.clone());
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            UiNode::Menu {
                label,
                variant,
                disabled,
                items,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(l) = &patch.label {
                    *label = Some(l.clone());
                    hit = true;
                }
                if let Some(v) = &patch.variant {
                    *variant = Some(v.clone());
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                if let Some(next_items) = &patch.items {
                    let mut clean = next_items.clone();
                    sanitize_menu_items(&mut clean);
                    *items = clean;
                    hit = true;
                }
                return hit;
            }
            UiNode::Image {
                src,
                svg,
                data_uri,
                file_path,
                remote_url,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(new_src) = &patch.src {
                    *src = new_src.clone();
                    resolve_image_into_fields(new_src, svg, data_uri, file_path, remote_url);
                    hit = true;
                }
                return hit;
            }
            UiNode::Input {
                value,
                disabled,
                input_type,
                max_length,
                multiline,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(v) = &patch.value {
                    *value = sanitize_input_value_with_multiline(
                        v,
                        input_type.as_deref(),
                        *max_length,
                        *multiline,
                    );
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            UiNode::Select {
                value,
                options,
                disabled,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(v) = &patch.value {
                    *value = v.clone();
                    hit = true;
                }
                if let Some(opts) = &patch.options {
                    *options = opts.clone();
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            UiNode::Toggle {
                label,
                checked,
                disabled,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(l) = &patch.label {
                    *label = Some(l.clone());
                    hit = true;
                }
                if let Some(c) = patch.checked {
                    *checked = c;
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            UiNode::Slider {
                value,
                min,
                max,
                label,
                disabled,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(l) = &patch.label {
                    *label = Some(l.clone());
                    hit = true;
                }
                if let Some(v) = patch
                    .value
                    .as_deref()
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .filter(|n| n.is_finite())
                {
                    *value = v.clamp(*min, *max);
                    hit = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                    hit = true;
                }
                return hit;
            }
            UiNode::Unknown => return false,
        }
    }

    match node {
        UiNode::Row { children, .. }
        | UiNode::Col { children, .. }
        | UiNode::Canvas { children, .. }
        | UiNode::Scroll { children, .. }
        | UiNode::Group { children, .. } => {
            for ch in children {
                if v1_patch_node_recursive(ch, target_id, patch) {
                    return true;
                }
            }
        }
        UiNode::Tabs { tabs, .. } => {
            for tab in tabs {
                if tab.id == target_id {
                    let mut hit = false;
                    if let Some(lbl) = patch.label.as_ref().or(patch.title.as_ref()) {
                        tab.label = lbl.clone();
                        clamp_text(&mut tab.label);
                        hit = true;
                    }
                    if let Some(d) = patch.disabled {
                        tab.disabled = d;
                        hit = true;
                    }
                    if let Some(ch) = &patch.children {
                        tab.children = ch.clone();
                        hit = true;
                    }
                    return hit;
                }
                for ch in &mut tab.children {
                    if v1_patch_node_recursive(ch, target_id, patch) {
                        return true;
                    }
                }
            }
        }
        _ => {}
    }
    false
}

#[allow(dead_code)]
fn _keep_sanitize_action_map_used() {
    let _ = sanitize_action_map;
}

#[cfg(test)]
mod reorder_tests {
    use super::*;

    #[test]
    fn reorder_child_moves_items_and_rejects_noop_or_oob() {
        let doc: UiDoc = serde_json::from_value(serde_json::json!({
            "blocks": [
                {
                    "type": "col",
                    "id": "list",
                    "reorderable": true,
                    "on": { "reorder": { "action": "on_reorder" } },
                    "children": [
                        { "type": "text", "id": "a", "text": "A" },
                        { "type": "text", "id": "b", "text": "B" },
                        { "type": "text", "id": "c", "text": "C" }
                    ]
                }
            ]
        }))
        .unwrap();
        let mut model = UiModel::from_doc(doc).unwrap();
        let list_key = model.id_to_key["list"];

        // Forward move: a -> index 2 => [b, c, a]
        assert_eq!(
            model.reorder_child(list_key, 0, 2),
            Some((
                "a".to_owned(),
                vec!["b".to_owned(), "c".to_owned(), "a".to_owned()]
            ))
        );
        // Backward move: a -> index 0 => [a, b, c]
        assert_eq!(
            model.reorder_child(list_key, 2, 0),
            Some((
                "a".to_owned(),
                vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
            ))
        );
        // No-op & out-of-bounds
        assert_eq!(model.reorder_child(list_key, 1, 1), None);
        assert_eq!(model.reorder_child(list_key, 0, 5), None);
        assert_eq!(model.reorder_child(list_key, 5, 0), None);
    }
}
