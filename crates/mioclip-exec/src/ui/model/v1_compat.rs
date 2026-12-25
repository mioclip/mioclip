//! Insert position helper, V1 compatibility `ResultCardDoc::apply_patch`, and reorder tests.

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
// V1 compatibility `ResultCardDoc::apply_patch`
// ---------------------------------------------------------------------------

impl ResultCardDoc {
    /// Applies a V1-compatible partial patch to the node matching `target_id`.
    pub fn apply_patch(&mut self, target_id: &str, mut patch: CardNodePatch) -> bool {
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

fn v1_apply_text_patch(target: &mut String, patch: &CardNodePatch) {
    if let Some(t) = &patch.text {
        *target = t.clone();
        clamp_text(target);
    } else if let Some(add) = &patch.append_text {
        target.push_str(add);
        clamp_text(target);
    }
}

fn v1_patch_node_recursive(node: &mut CardNode, target_id: &str, patch: &CardNodePatch) -> bool {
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
        }
        match node {
            CardNode::Group {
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
            CardNode::Tabs { value, .. } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(v) = &patch.value {
                    *value = v.clone();
                    hit = true;
                }
                return hit;
            }
            CardNode::ListItem {
                title,
                subtitle,
                trailing,
                selected,
                disabled,
                ..
            } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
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
            CardNode::Row { children, .. }
            | CardNode::Col { children, .. }
            | CardNode::Canvas { children, .. }
            | CardNode::Scroll { children, .. } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if let Some(ch) = &patch.children {
                    *children = ch.clone();
                    hit = true;
                }
                return hit;
            }
            CardNode::Text { text, .. } | CardNode::Markdown { text, .. } => {
                let mut hit = patch.hidden.is_some() || patch.style.is_some();
                if patch.text.is_some() || patch.append_text.is_some() {
                    v1_apply_text_patch(text, patch);
                    hit = true;
                }
                return hit;
            }
            CardNode::Progress { value, label, .. } => {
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
            CardNode::Icon { .. } | CardNode::Divider { .. } => {
                return patch.hidden.is_some() || patch.style.is_some();
            }
            CardNode::Spacer { .. } => {
                return patch.hidden.is_some();
            }
            CardNode::Button {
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
            CardNode::Menu {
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
            CardNode::Image {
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
            CardNode::Input {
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
            CardNode::Select {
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
            CardNode::Toggle {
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
            CardNode::Unknown => return false,
        }
    }

    match node {
        CardNode::Row { children, .. }
        | CardNode::Col { children, .. }
        | CardNode::Canvas { children, .. }
        | CardNode::Scroll { children, .. }
        | CardNode::Group { children, .. } => {
            for ch in children {
                if v1_patch_node_recursive(ch, target_id, patch) {
                    return true;
                }
            }
        }
        CardNode::Tabs { tabs, .. } => {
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
        let doc: ResultCardDoc = serde_json::from_value(serde_json::json!({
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
