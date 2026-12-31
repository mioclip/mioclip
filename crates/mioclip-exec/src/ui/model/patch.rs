//! Mutation, patching, child list reordering, and in-place node sync for `UiModel`.

use super::*;

impl UiModel {
    pub(super) fn apply_patch_node(
        &mut self,
        id: &str,
        mut patch: NodePropsPatch,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        if let PatchField::Set(style) = &mut patch.style {
            let mut opt = Some(style.clone());
            sanitize_style_ref(&mut opt);
            if let Some(clean) = opt {
                *style = clean;
            }
        }
        if let PatchField::Set(items) = &mut patch.context_menu {
            sanitize_menu_items(items);
        }

        // Check tab-panel target first (`tab.id`).
        if let Some(&(tabs_key, tab_idx)) = self.tab_id_to_slot.get(id) {
            let Some(UiNode::Tabs { tabs, .. }) = self.nodes.get_mut(&tabs_key) else {
                return Err(UiTxError::MissingTarget(id.to_owned()));
            };
            let Some(tab) = tabs.get_mut(tab_idx) else {
                return Err(UiTxError::MissingTarget(id.to_owned()));
            };
            let old_bytes = tab.label.len();
            if let PatchField::Set(mut lbl) = patch.label {
                clamp_text(&mut lbl);
                tab.label = lbl;
            } else if let Some(mut title) = patch.title {
                clamp_text(&mut title);
                tab.label = title;
            }
            if let Some(d) = patch.disabled {
                tab.disabled = d;
            }
            let new_bytes = tab.label.len();
            self.adjust_text_bytes(old_bytes, new_bytes)?;
            res.dirty_nodes.insert(tabs_key);
            return Ok(());
        }

        let key = *self
            .id_to_key
            .get(id)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;

        let old_vis = self
            .nodes
            .get(&key)
            .map(UiNode::visibility)
            .unwrap_or_default();
        let old_bytes = self.nodes.get(&key).map(UiNode::text_byte_len).unwrap_or(0);

        let mut new_collapsed: Option<bool> = None;
        let mut new_active_tab: Option<usize> = None;
        let mut new_form_val: Option<Value> = None;
        let mut bump_ext_rev = false;

        let node = self
            .nodes
            .get_mut(&key)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;

        // Common fields.
        if let Some(common) = node.common_mut() {
            if let Some(h) = patch.hidden {
                common.hidden = h;
            }
            match patch.style.clone() {
                PatchField::Absent => {}
                PatchField::Clear => common.style = None,
                PatchField::Set(st) => common.style = Some(st),
            }
            match patch.context_menu.clone() {
                PatchField::Absent => {}
                PatchField::Clear => common.context_menu = None,
                PatchField::Set(items) => {
                    common.context_menu = (!items.is_empty()).then_some(items);
                }
            }
        }

        match node {
            UiNode::Group {
                title,
                status,
                collapsed,
                ..
            } => {
                if let Some(mut t) = patch.title {
                    clamp_text(&mut t);
                    *title = t;
                }
                match patch.status {
                    PatchField::Absent => {}
                    PatchField::Clear => *status = None,
                    PatchField::Set(s) => *status = Some(s),
                }
                if let Some(c) = patch.collapsed {
                    *collapsed = c;
                    new_collapsed = Some(c);
                }
            }
            UiNode::Tabs { value, tabs, .. } => {
                if let PatchField::Set(Value::String(v)) = patch.value {
                    *value = v.clone();
                    if let Some(idx) = tabs.iter().position(|t| t.id == v) {
                        new_active_tab = Some(idx);
                    }
                    new_form_val = Some(Value::String(v));
                    bump_ext_rev = true;
                }
            }
            UiNode::ListItem {
                title,
                subtitle,
                trailing,
                search_text,
                selected,
                disabled,
                ..
            } => {
                if let Some(mut t) = patch.title {
                    clamp_text(&mut t);
                    *title = t;
                }
                match patch.subtitle {
                    PatchField::Absent => {}
                    PatchField::Clear => *subtitle = None,
                    PatchField::Set(mut sub) => {
                        clamp_text(&mut sub);
                        *subtitle = (!sub.is_empty()).then_some(sub);
                    }
                }
                match patch.trailing {
                    PatchField::Absent => {}
                    PatchField::Clear => *trailing = None,
                    PatchField::Set(mut tr) => {
                        clamp_text(&mut tr);
                        *trailing = (!tr.is_empty()).then_some(tr);
                    }
                }
                match patch.search_text {
                    PatchField::Absent => {}
                    PatchField::Clear => *search_text = None,
                    PatchField::Set(mut st) => {
                        clamp_text(&mut st);
                        *search_text = (!st.is_empty()).then_some(st);
                    }
                }
                if let Some(sel) = patch.selected {
                    *selected = sel;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
            }
            UiNode::Text { text, tone, .. } => {
                if let Some(mut t) = patch.text {
                    clamp_text(&mut t);
                    *text = t;
                } else if let Some(add) = patch.append_text {
                    let combined_chars = text.chars().count() + add.chars().count();
                    if combined_chars > MAX_TEXT_CHARS {
                        return Err(UiTxError::BudgetExceeded(format!(
                            "node `{id}` text exceeds MAX_TEXT_CHARS ({MAX_TEXT_CHARS})"
                        )));
                    }
                    text.push_str(&add);
                }
                match patch.tone {
                    PatchField::Absent => {}
                    PatchField::Clear => *tone = None,
                    PatchField::Set(t) => *tone = Some(t),
                }
            }
            UiNode::Markdown { text, .. } => {
                if let Some(mut t) = patch.text {
                    clamp_text(&mut t);
                    *text = t;
                } else if let Some(add) = patch.append_text {
                    let combined_chars = text.chars().count() + add.chars().count();
                    if combined_chars > MAX_TEXT_CHARS {
                        return Err(UiTxError::BudgetExceeded(format!(
                            "node `{id}` text exceeds MAX_TEXT_CHARS ({MAX_TEXT_CHARS})"
                        )));
                    }
                    text.push_str(&add);
                }
            }
            UiNode::Diff {
                original,
                modified,
                mode,
                ..
            } => {
                if let Some(mut o) = patch.original {
                    clamp_text(&mut o);
                    *original = o;
                }
                if let Some(mut m) = patch.modified {
                    clamp_text(&mut m);
                    *modified = m;
                } else if let Some(add) = patch.append_text {
                    let combined_chars = modified.chars().count() + add.chars().count();
                    if combined_chars > MAX_TEXT_CHARS {
                        return Err(UiTxError::BudgetExceeded(format!(
                            "node `{id}` modified text exceeds MAX_TEXT_CHARS ({MAX_TEXT_CHARS})"
                        )));
                    }
                    modified.push_str(&add);
                }
                match patch.mode {
                    PatchField::Absent => {}
                    PatchField::Clear => *mode = None,
                    PatchField::Set(m) => {
                        *mode = match m.trim().to_ascii_lowercase().as_str() {
                            "inline" => Some("inline".to_owned()),
                            "split" => Some("split".to_owned()),
                            "result" => Some("result".to_owned()),
                            _ => None,
                        };
                    }
                }
            }
            UiNode::Progress {
                value, label, tone, ..
            } => {
                match patch.value {
                    PatchField::Absent => {}
                    PatchField::Clear => *value = None,
                    PatchField::Set(Value::Number(n)) => {
                        let f = n.as_f64().unwrap_or(0.0) as f32;
                        if !f.is_finite() {
                            return Err(UiTxError::InvalidPatch(
                                "progress value must be finite".to_owned(),
                            ));
                        }
                        *value = Some(f.clamp(0.0, 1.0));
                    }
                    PatchField::Set(other) => {
                        return Err(UiTxError::InvalidPatch(format!(
                            "progress value must be a number or null, got {other}"
                        )));
                    }
                }
                match patch.label {
                    PatchField::Absent => {}
                    PatchField::Clear => *label = None,
                    PatchField::Set(mut l) => {
                        clamp_text(&mut l);
                        *label = (!l.is_empty()).then_some(l);
                    }
                }
                match patch.tone {
                    PatchField::Absent => {}
                    PatchField::Clear => *tone = None,
                    PatchField::Set(t) => *tone = Some(t),
                }
            }
            UiNode::Button {
                label,
                variant,
                disabled,
                ..
            } => {
                match patch.label {
                    PatchField::Absent => {}
                    PatchField::Clear => *label = None,
                    PatchField::Set(mut l) => {
                        clamp_text(&mut l);
                        *label = Some(l);
                    }
                }
                match patch.variant {
                    PatchField::Absent => {}
                    PatchField::Clear => *variant = None,
                    PatchField::Set(mut v) => {
                        clamp_text(&mut v);
                        *variant = Some(v);
                    }
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
            }
            UiNode::Menu {
                label,
                variant,
                disabled,
                items,
                ..
            } => {
                match patch.label {
                    PatchField::Absent => {}
                    PatchField::Clear => *label = None,
                    PatchField::Set(mut l) => {
                        clamp_text(&mut l);
                        *label = Some(l);
                    }
                }
                match patch.variant {
                    PatchField::Absent => {}
                    PatchField::Clear => *variant = None,
                    PatchField::Set(mut v) => {
                        clamp_text(&mut v);
                        *variant = Some(v);
                    }
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
                if let Some(mut next_items) = patch.items {
                    sanitize_menu_items(&mut next_items);
                    *items = next_items;
                }
            }
            UiNode::Image {
                src,
                svg,
                data_uri,
                file_path,
                remote_url,
                ..
            } => {
                if let Some(new_src) = patch.src {
                    *src = new_src.clone();
                    resolve_image_into_fields(&new_src, svg, data_uri, file_path, remote_url);
                }
            }
            UiNode::Input {
                value,
                disabled,
                input_type,
                max_length,
                multiline,
                ..
            } => {
                if let PatchField::Set(val) = patch.value {
                    let s = match val {
                        Value::String(s) => s,
                        Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    let mut clean = sanitize_input_value_with_multiline(
                        &s,
                        input_type.as_deref(),
                        *max_length,
                        *multiline,
                    );
                    clamp_text(&mut clean);
                    *value = clean.clone();
                    new_form_val = Some(Value::String(clean));
                    bump_ext_rev = true;
                } else if let PatchField::Clear = patch.value {
                    value.clear();
                    new_form_val = Some(Value::String(String::new()));
                    bump_ext_rev = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
            }
            UiNode::Select {
                value,
                options,
                disabled,
                ..
            } => {
                match patch.value {
                    PatchField::Absent => {}
                    PatchField::Clear => {
                        value.clear();
                        new_form_val = Some(Value::String(String::new()));
                        bump_ext_rev = true;
                    }
                    PatchField::Set(Value::String(v)) => {
                        *value = v.clone();
                        new_form_val = Some(Value::String(v));
                        bump_ext_rev = true;
                    }
                    PatchField::Set(_) => {}
                }
                if let Some(mut opts) = patch.options {
                    sanitize_select_options(&mut opts);
                    *options = opts;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
            }
            UiNode::Toggle {
                label,
                checked,
                disabled,
                ..
            } => {
                match patch.label {
                    PatchField::Absent => {}
                    PatchField::Clear => *label = None,
                    PatchField::Set(mut l) => {
                        clamp_text(&mut l);
                        *label = Some(l);
                    }
                }
                if let Some(c) = patch.checked {
                    *checked = c;
                    new_form_val = Some(Value::Bool(c));
                    bump_ext_rev = true;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
            }
            UiNode::Slider {
                value,
                min,
                max,
                step,
                label,
                unit,
                show_value,
                disabled,
                ..
            } => {
                let mut bounds_changed = false;
                if let Some(mn) = patch.min.filter(|v| v.is_finite()) {
                    *min = mn;
                    bounds_changed = true;
                }
                if let Some(mx) = patch.max.filter(|v| v.is_finite()) {
                    *max = mx.max(*min);
                    bounds_changed = true;
                } else if *max < *min {
                    *max = *min;
                    bounds_changed = true;
                }
                if let Some(st) = patch.step {
                    *step = (st.is_finite() && st > 0.0).then_some(st);
                }
                match patch.label {
                    PatchField::Absent => {}
                    PatchField::Clear => *label = None,
                    PatchField::Set(mut l) => {
                        clamp_text(&mut l);
                        *label = Some(l);
                    }
                }
                match patch.unit {
                    PatchField::Absent => {}
                    PatchField::Clear => *unit = None,
                    PatchField::Set(mut u) => {
                        clamp_text(&mut u);
                        *unit = Some(u);
                    }
                }
                if let Some(sv) = patch.show_value {
                    *show_value = sv;
                }
                if let Some(d) = patch.disabled {
                    *disabled = d;
                }
                match patch.value {
                    PatchField::Absent => {
                        if bounds_changed {
                            let clamped = value.clamp(*min, *max);
                            if (clamped - *value).abs() > f64::EPSILON {
                                *value = clamped;
                                new_form_val = Some(serde_json::json!(*value));
                                bump_ext_rev = true;
                            }
                        }
                    }
                    PatchField::Clear => {
                        *value = *min;
                        new_form_val = Some(serde_json::json!(*value));
                        bump_ext_rev = true;
                    }
                    PatchField::Set(raw_v) => {
                        let parsed = raw_v
                            .as_f64()
                            .or_else(|| raw_v.as_str().and_then(|s| s.trim().parse::<f64>().ok()));
                        if let Some(num) = parsed.filter(|v| v.is_finite()) {
                            *value = num.clamp(*min, *max);
                            new_form_val = Some(serde_json::json!(*value));
                            bump_ext_rev = true;
                        }
                    }
                }
            }
            UiNode::Row { .. }
            | UiNode::Col { .. }
            | UiNode::Canvas { .. }
            | UiNode::Scroll { .. }
            | UiNode::Icon { .. }
            | UiNode::Divider { .. }
            | UiNode::Spacer { .. }
            | UiNode::Unknown => {}
        }

        let new_vis = self
            .nodes
            .get(&key)
            .map(UiNode::visibility)
            .unwrap_or_default();
        let new_bytes = self.nodes.get(&key).map(UiNode::text_byte_len).unwrap_or(0);
        self.adjust_text_bytes(old_bytes, new_bytes)?;

        if let Some(c) = new_collapsed {
            self.collapsed.insert(key, c);
        }
        if let Some(idx) = new_active_tab {
            self.active_tab.insert(key, idx);
        }
        if let Some(fv) = new_form_val {
            self.form_values.insert(id.to_owned(), fv);
            res.form_dirty = true;
        }
        if bump_ext_rev {
            self.bump_external_value_rev(key, res);
        }
        if old_vis.is_visible() && new_vis.is_hidden() {
            res.hidden_keys.push(key);
        }
        res.dirty_nodes.insert(key);
        // If visibility or disabled state changed on a direct child of a list container,
        // clear stale `active_list_key` and mark parent for nav refresh.
        let is_unavailable_list_item = matches!(
            self.nodes.get(&key),
            Some(UiNode::ListItem { disabled, common, .. })
                if *disabled || !common.hidden.is_visible()
        );
        if let Some(ParentSlot::Container(pk)) = self.parent_of.get(&key).copied() {
            if old_vis != new_vis {
                res.dirty_containers.insert(pk);
            }
            if is_unavailable_list_item && self.active_list_key.get(&pk).copied() == Some(Some(key))
            {
                let next = self.next_available_list_item(pk, None);
                self.active_list_key.insert(pk, next);
                res.dirty_containers.insert(pk);
            }
        }
        Ok(())
    }

    fn adjust_text_bytes(&mut self, old_bytes: usize, new_bytes: usize) -> Result<(), UiTxError> {
        let next = self
            .total_text_bytes
            .saturating_sub(old_bytes)
            .saturating_add(new_bytes);
        if next > MAX_VIEW_TEXT_BYTES {
            return Err(UiTxError::BudgetExceeded(format!(
                "view text exceeds {MAX_VIEW_TEXT_BYTES} bytes"
            )));
        }
        self.total_text_bytes = next;
        Ok(())
    }

    pub(super) fn apply_insert_children(
        &mut self,
        id: &str,
        pos: InsertPosition,
        new_children: Vec<UiNode>,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        if let Some(&(tabs_key, tab_idx)) = self.tab_id_to_slot.get(id) {
            let depth = self.node_depth(tabs_key);
            let mut added_keys = Vec::with_capacity(new_children.len());
            for ch in new_children {
                let ck = self.attach_subtree(
                    ch,
                    ParentSlot::TabPanel { tabs_key, tab_idx },
                    depth + 1,
                    true,
                    res,
                )?;
                added_keys.push(ck);
            }
            let list = self.tab_children.entry((tabs_key, tab_idx)).or_default();
            insert_into_vec(list, pos, added_keys);
            res.dirty_tab_panels.insert((tabs_key, tab_idx));
            return Ok(());
        }

        let key = *self
            .id_to_key
            .get(id)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        let is_container = self.nodes.get(&key).is_some_and(Self::is_container_node);
        if !is_container {
            return Err(UiTxError::InvalidTargetType {
                id: id.to_owned(),
                op: "insertChildren",
            });
        }
        let is_scroll = matches!(self.nodes.get(&key), Some(UiNode::Scroll { .. }));
        let depth = self.node_depth(key);
        let mut added_keys = Vec::with_capacity(new_children.len());
        for ch in new_children {
            let ck = self.attach_subtree(ch, ParentSlot::Container(key), depth + 1, true, res)?;
            added_keys.push(ck);
        }
        let list = self.children.entry(key).or_default();
        insert_into_vec(list, pos, added_keys);
        res.dirty_containers.insert(key);
        if is_scroll && matches!(pos, InsertPosition::Append) {
            res.appended_scrolls.insert(key);
        }
        Ok(())
    }

    pub(super) fn apply_replace_children(
        &mut self,
        id: &str,
        new_children: Vec<UiNode>,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        if let Some(&(tabs_key, tab_idx)) = self.tab_id_to_slot.get(id) {
            let old = self
                .tab_children
                .remove(&(tabs_key, tab_idx))
                .unwrap_or_default();
            for ck in old {
                self.detach_subtree(ck, res);
            }
            let depth = self.node_depth(tabs_key);
            let mut next_keys = Vec::with_capacity(new_children.len());
            for ch in new_children {
                let ck = self.attach_subtree(
                    ch,
                    ParentSlot::TabPanel { tabs_key, tab_idx },
                    depth + 1,
                    true,
                    res,
                )?;
                next_keys.push(ck);
            }
            self.tab_children.insert((tabs_key, tab_idx), next_keys);
            res.dirty_tab_panels.insert((tabs_key, tab_idx));
            return Ok(());
        }

        let key = *self
            .id_to_key
            .get(id)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        let is_container = self.nodes.get(&key).is_some_and(Self::is_container_node);
        if !is_container {
            return Err(UiTxError::InvalidTargetType {
                id: id.to_owned(),
                op: "replaceChildren",
            });
        }
        let old = self.children.remove(&key).unwrap_or_default();
        for ck in old {
            self.detach_subtree(ck, res);
        }
        let depth = self.node_depth(key);
        let mut next_keys = Vec::with_capacity(new_children.len());
        for ch in new_children {
            let ck = self.attach_subtree(ch, ParentSlot::Container(key), depth + 1, true, res)?;
            next_keys.push(ck);
        }
        self.children.insert(key, next_keys);
        if let Some(slot) = self.active_list_key.get_mut(&key) {
            *slot = None;
        }
        res.dirty_containers.insert(key);
        Ok(())
    }

    pub(super) fn apply_remove_node(
        &mut self,
        id: &str,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        let key = *self
            .id_to_key
            .get(id)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        let slot = self
            .parent_of
            .get(&key)
            .copied()
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        match slot {
            ParentSlot::RootHeader => {
                if self.root_header == Some(key) {
                    self.root_header = None;
                    res.root_replaced = true;
                }
            }
            ParentSlot::RootBlocks => {
                self.root_blocks.retain(|k| *k != key);
                res.root_replaced = true;
            }
            ParentSlot::RootFooter => {
                if self.root_footer == Some(key) {
                    self.root_footer = None;
                    res.root_replaced = true;
                }
            }
            ParentSlot::Container(pk) => {
                if let Some(list) = self.children.get_mut(&pk) {
                    list.retain(|k| *k != key);
                }
                res.dirty_containers.insert(pk);
                if let Some(Some(active_k)) = self.active_list_key.get(&pk).copied()
                    && active_k == key
                {
                    let next = self.next_available_list_item(pk, None);
                    self.active_list_key.insert(pk, next);
                }
            }
            ParentSlot::TabPanel { tabs_key, tab_idx } => {
                if let Some(list) = self.tab_children.get_mut(&(tabs_key, tab_idx)) {
                    list.retain(|k| *k != key);
                }
                res.dirty_tab_panels.insert((tabs_key, tab_idx));
            }
        }
        self.detach_subtree(key, res);
        Ok(())
    }

    /// Moves a direct child inside `container_key` from `from_idx` to `to_idx`.
    /// Returns `(moved_item_id, new_order_ids)` on success, or `None` if no-op / out of bounds.
    pub fn reorder_child(
        &mut self,
        container_key: NodeKey,
        from_idx: usize,
        to_idx: usize,
    ) -> Option<(String, Vec<String>)> {
        let list = self.children.get_mut(&container_key)?;
        if from_idx >= list.len() || to_idx >= list.len() || from_idx == to_idx {
            return None;
        }
        let moved = list.remove(from_idx);
        list.insert(to_idx, moved);
        let order_keys = list.clone();
        let moved_id = self
            .nodes
            .get(&moved)
            .and_then(|n| n.id())
            .unwrap_or_default()
            .to_owned();
        let order = order_keys
            .into_iter()
            .map(|k| {
                self.nodes
                    .get(&k)
                    .and_then(|n| n.id())
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        Some((moved_id, order))
    }

    pub(super) fn apply_replace_node(
        &mut self,
        id: &str,
        node: UiNode,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        let old_key = *self
            .id_to_key
            .get(id)
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        let slot = self
            .parent_of
            .get(&old_key)
            .copied()
            .ok_or_else(|| UiTxError::MissingTarget(id.to_owned()))?;
        let depth = self.node_depth(old_key);

        // Detach old node first so reusing the same `id` succeeds with a brand-new `NodeKey`.
        self.detach_subtree(old_key, res);
        let new_key = self.attach_subtree(node, slot, depth, true, res)?;

        match slot {
            ParentSlot::RootHeader => {
                self.root_header = Some(new_key);
                res.root_replaced = true;
            }
            ParentSlot::RootBlocks => {
                if let Some(pos) = self.root_blocks.iter().position(|k| *k == old_key) {
                    self.root_blocks[pos] = new_key;
                }
                res.root_replaced = true;
            }
            ParentSlot::RootFooter => {
                self.root_footer = Some(new_key);
                res.root_replaced = true;
            }
            ParentSlot::Container(pk) => {
                if let Some(list) = self.children.get_mut(&pk)
                    && let Some(pos) = list.iter().position(|k| *k == old_key)
                {
                    list[pos] = new_key;
                }
                if self.active_list_key.get(&pk).copied() == Some(Some(old_key)) {
                    let next = self.next_available_list_item(pk, None);
                    self.active_list_key.insert(pk, next);
                }
                res.dirty_containers.insert(pk);
            }
            ParentSlot::TabPanel { tabs_key, tab_idx } => {
                if let Some(list) = self.tab_children.get_mut(&(tabs_key, tab_idx))
                    && let Some(pos) = list.iter().position(|k| *k == old_key)
                {
                    list[pos] = new_key;
                }
                res.dirty_tab_panels.insert((tabs_key, tab_idx));
            }
        }
        Ok(())
    }

    pub(super) fn apply_set_state(
        &mut self,
        value: Value,
        merge: bool,
        res: &mut ApplyResult,
    ) -> Result<(), UiTxError> {
        let next_state = if merge {
            let mut base = if self.state.is_null() {
                Map::new()
            } else if let Value::Object(map) = self.state.clone() {
                map
            } else {
                return Err(UiTxError::InvalidPatch(
                    "cannot merge into non-object state; pass { merge: false }".to_owned(),
                ));
            };
            let Value::Object(incoming) = value else {
                return Err(UiTxError::InvalidPatch(
                    "setState with merge: true requires an object value".to_owned(),
                ));
            };
            for (k, v) in incoming {
                base.insert(k, v);
            }
            Value::Object(base)
        } else {
            value
        };

        if json_byte_size(&next_state) > MAX_STATE_BYTES {
            return Err(UiTxError::BudgetExceeded(format!(
                "view state exceeds {MAX_STATE_BYTES} bytes"
            )));
        }
        self.state = next_state;
        res.state_dirty = true;
        Ok(())
    }

    /// Returns the first non-disabled, non-hidden direct `listItem` child in `container`
    /// that also satisfies the container's active `filterBy` query (if any).
    fn next_available_list_item(
        &self,
        container: NodeKey,
        _after: Option<NodeKey>,
    ) -> Option<NodeKey> {
        let filter_by = match self.nodes.get(&container) {
            Some(UiNode::Scroll { filter_by, .. }) | Some(UiNode::Col { filter_by, .. }) => {
                filter_by.as_deref()
            }
            _ => None,
        };
        let query_terms: Vec<String> = filter_by
            .and_then(|fb| self.form_values.get(fb))
            .and_then(|v| v.as_str())
            .map(|q| q.to_ascii_lowercase())
            .map(|q| q.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default();
        let list = self.children.get(&container)?;
        list.iter().copied().find(|k| {
            let Some(UiNode::ListItem {
                title,
                subtitle,
                search_text,
                disabled: false,
                common,
                ..
            }) = self.nodes.get(k)
            else {
                return false;
            };
            if !common.hidden.is_visible() {
                return false;
            }
            if query_terms.is_empty() {
                return true;
            }
            let haystack = if let Some(st) = search_text.as_deref().filter(|s| !s.is_empty()) {
                st.to_ascii_lowercase()
            } else {
                format!("{} {}", title, subtitle.as_deref().unwrap_or("")).to_ascii_lowercase()
            };
            query_terms.iter().all(|term| haystack.contains(term))
        })
    }

    /// Returns the live form values snapshot (`ev.values`).
    pub fn form_values_snapshot(&self) -> HashMap<String, Value> {
        self.form_values.clone()
    }

    /// Reconstructs a full nested `UiDoc` from the flattened `UiModel`
    /// (for offline/test inspection and legacy snapshots).
    pub fn to_doc(&self) -> UiDoc {
        let header = self
            .root_header
            .and_then(|k| self.materialize_node(k))
            .map(Box::new);
        let blocks = self
            .root_blocks
            .iter()
            .filter_map(|&k| self.materialize_node(k))
            .collect();
        let footer = self
            .root_footer
            .and_then(|k| self.materialize_node(k))
            .map(Box::new);
        UiDoc {
            title: self.meta.title.clone(),
            icon: self.meta.icon.clone(),
            help: self.meta.help.clone(),
            source: self.meta.source.clone(),
            width: self.meta.width,
            max_height: self.meta.max_height,
            frameless: self.meta.frameless,
            window: self.meta.window.clone(),
            styles: self.meta.styles.clone(),
            actions: self.meta.actions.clone(),
            shortcuts: self.meta.shortcuts.clone(),
            on: self.meta.on.clone(),
            state: self.state.clone(),
            header,
            blocks,
            footer,
            copy_text: self.meta.copy_text.clone(),
            timers: self.meta.timers.clone(),
            patched_revs: HashMap::new(),
        }
    }

    fn materialize_node(&self, key: NodeKey) -> Option<UiNode> {
        let mut node = self.nodes.get(&key)?.clone();
        match &mut node {
            UiNode::Row { children, .. }
            | UiNode::Col { children, .. }
            | UiNode::Canvas { children, .. }
            | UiNode::Scroll { children, .. }
            | UiNode::Group { children, .. } => {
                if let Some(ckeys) = self.children.get(&key) {
                    *children = ckeys
                        .iter()
                        .filter_map(|&ck| self.materialize_node(ck))
                        .collect();
                }
            }
            UiNode::Tabs { tabs, .. } => {
                for (idx, tab) in tabs.iter_mut().enumerate() {
                    if let Some(ckeys) = self.tab_children.get(&(key, idx)) {
                        tab.children = ckeys
                            .iter()
                            .filter_map(|&ck| self.materialize_node(ck))
                            .collect();
                    }
                }
            }
            _ => {}
        }
        Some(node)
    }

    /// Directly updates a user-edited form value (called natively on Input/Select/Toggle/Tabs edits).
    pub fn set_form_value(&mut self, id: &str, value: Value) {
        self.form_values.insert(id.to_owned(), value);
    }

    /// Directly updates a group's collapsed state (user interaction only — never mutates
    /// declarative `self.nodes` so future diff/sync preserves the user's fold state).
    pub fn set_collapsed(&mut self, key: NodeKey, is_collapsed: bool) {
        self.collapsed.insert(key, is_collapsed);
    }

    /// Directly updates a tabs node's active tab index and form value (user interaction
    /// only — never mutates declarative `self.nodes`).
    pub fn set_active_tab(&mut self, key: NodeKey, idx: usize) {
        self.active_tab.insert(key, idx);
        if let Some(UiNode::Tabs { common, tabs, .. }) = self.nodes.get(&key)
            && let Some(tab) = tabs.get(idx)
            && let Some(id) = common.id.as_deref()
        {
            self.form_values
                .insert(id.to_owned(), Value::String(tab.id.clone()));
        }
    }

    /// Legacy `Signal<UiDoc>` bridge: updates changed properties and
    /// child lists *in place* while keeping matching `NodeKey`s alive so header
    /// inputs, focus, selection, and collapsed siblings are never torn down.
    ///
    /// Returns `None` if root shape changed so the caller can fall back to `Replace`.
    pub fn sync_from_doc_in_place(&mut self, next: &UiDoc) -> Option<ApplyResult> {
        let mut staged = self.clone();
        let mut res = ApplyResult::empty();
        if staged.meta != ViewMeta::from_doc(next) {
            staged.meta = ViewMeta::from_doc(next);
            res.meta_dirty = true;
        }
        if staged.state != next.state {
            staged.state = next.state.clone();
            res.state_dirty = true;
        }
        if staged.root_header.is_some() != next.header.is_some()
            || staged.root_blocks.len() != next.blocks.len()
            || staged.root_footer.is_some() != next.footer.is_some()
        {
            return None;
        }
        if let (Some(hk), Some(hn)) = (staged.root_header, next.header.as_deref()) {
            staged.sync_node_in_place(hk, hn, &next.patched_revs, 0, &mut res)?;
        }
        for (i, bn) in next.blocks.iter().enumerate() {
            let bk = staged.root_blocks[i];
            staged.sync_node_in_place(bk, bn, &next.patched_revs, 0, &mut res)?;
        }
        if let (Some(fk), Some(fn_)) = (staged.root_footer, next.footer.as_deref()) {
            staged.sync_node_in_place(fk, fn_, &next.patched_revs, 0, &mut res)?;
        }
        staged.synced_patched_revs = next.patched_revs.clone();
        *self = staged;
        Some(res)
    }

    fn sync_node_in_place(
        &mut self,
        key: NodeKey,
        next: &UiNode,
        patched_revs: &HashMap<String, u64>,
        depth: usize,
        res: &mut ApplyResult,
    ) -> Option<()> {
        let old = self.nodes.get(&key)?.clone();
        if std::mem::discriminant(&old) != std::mem::discriminant(next) || old.id() != next.id() {
            return None;
        }
        let mut next_shell = next.clone();
        let mut next_children: Option<Vec<UiNode>> = None;
        let mut next_tab_children: Option<Vec<Vec<UiNode>>> = None;
        match &mut next_shell {
            UiNode::Row { children, .. }
            | UiNode::Col { children, .. }
            | UiNode::Canvas { children, .. }
            | UiNode::Scroll { children, .. }
            | UiNode::Group { children, .. } => {
                next_children = Some(std::mem::take(children));
            }
            UiNode::Tabs { tabs, .. } => {
                next_tab_children = Some(
                    tabs.iter_mut()
                        .map(|t| std::mem::take(&mut t.children))
                        .collect(),
                );
            }
            _ => {}
        }

        let id_opt = next_shell.id().map(str::to_owned);
        let bumped = id_opt.as_deref().is_some_and(|id| {
            patched_revs.get(id).copied().unwrap_or(0)
                != self.synced_patched_revs.get(id).copied().unwrap_or(0)
        });
        if old != next_shell || bumped {
            let old_bytes = old.text_byte_len();
            let new_bytes = next_shell.text_byte_len();
            self.adjust_text_bytes(old_bytes, new_bytes).ok()?;
            match (&old, &next_shell) {
                (UiNode::Group { collapsed: oc, .. }, UiNode::Group { collapsed: nc, .. })
                    if oc != nc || bumped =>
                {
                    self.collapsed.insert(key, *nc);
                }
                (
                    UiNode::Tabs { value: ov, .. },
                    UiNode::Tabs {
                        value: nv, tabs, ..
                    },
                ) if ov != nv || bumped => {
                    if let Some(idx) = tabs.iter().position(|t| t.id == *nv) {
                        self.active_tab.insert(key, idx);
                    }
                    if let Some(id) = id_opt.as_deref() {
                        self.form_values
                            .insert(id.to_owned(), Value::String(nv.clone()));
                        res.form_dirty = true;
                    }
                    self.bump_external_value_rev(key, res);
                }
                (UiNode::Input { value: ov, .. }, UiNode::Input { value: nv, .. })
                    if ov != nv || bumped =>
                {
                    if let Some(id) = id_opt.as_deref() {
                        self.form_values
                            .insert(id.to_owned(), Value::String(nv.clone()));
                        res.form_dirty = true;
                    }
                    self.bump_external_value_rev(key, res);
                }
                (UiNode::Select { value: ov, .. }, UiNode::Select { value: nv, .. })
                    if ov != nv || bumped =>
                {
                    if let Some(id) = id_opt.as_deref() {
                        self.form_values
                            .insert(id.to_owned(), Value::String(nv.clone()));
                        res.form_dirty = true;
                    }
                    self.bump_external_value_rev(key, res);
                }
                (UiNode::Toggle { checked: oc, .. }, UiNode::Toggle { checked: nc, .. })
                    if oc != nc || bumped =>
                {
                    if let Some(id) = id_opt.as_deref() {
                        self.form_values.insert(id.to_owned(), Value::Bool(*nc));
                        res.form_dirty = true;
                    }
                    self.bump_external_value_rev(key, res);
                }
                (UiNode::Slider { value: ov, .. }, UiNode::Slider { value: nv, .. })
                    if (ov - nv).abs() > f64::EPSILON || bumped =>
                {
                    if let Some(id) = id_opt.as_deref() {
                        self.form_values
                            .insert(id.to_owned(), serde_json::json!(*nv));
                        res.form_dirty = true;
                    }
                    self.bump_external_value_rev(key, res);
                }
                _ => {}
            }
            if old.visibility().is_visible() && next_shell.visibility().is_hidden() {
                res.hidden_keys.push(key);
            }
            self.nodes.insert(key, next_shell);
            res.dirty_nodes.insert(key);
        }

        if let Some(nch) = next_children {
            let cur_keys = self.children.get(&key).cloned().unwrap_or_default();
            if cur_keys.len() == nch.len()
                && cur_keys.iter().zip(nch.iter()).all(|(ck, cn)| {
                    self.nodes.get(ck).is_some_and(|co| {
                        std::mem::discriminant(co) == std::mem::discriminant(cn)
                            && co.id() == cn.id()
                    })
                })
            {
                for (ck, cn) in cur_keys.into_iter().zip(nch.iter()) {
                    self.sync_node_in_place(ck, cn, patched_revs, depth + 1, res)?;
                }
            } else {
                for ck in cur_keys {
                    self.detach_subtree(ck, res);
                }
                let mut rebuilt = Vec::with_capacity(nch.len());
                for cn in nch {
                    let ck = self
                        .attach_subtree(cn, ParentSlot::Container(key), depth + 1, false, res)
                        .ok()?;
                    rebuilt.push(ck);
                }
                self.children.insert(key, rebuilt);
                if let Some(slot) = self.active_list_key.get_mut(&key) {
                    *slot = None;
                }
                res.dirty_containers.insert(key);
            }
        }

        if let Some(tab_lists) = next_tab_children {
            for (tidx, nch) in tab_lists.into_iter().enumerate() {
                let cur_keys = self
                    .tab_children
                    .get(&(key, tidx))
                    .cloned()
                    .unwrap_or_default();
                if cur_keys.len() == nch.len()
                    && cur_keys.iter().zip(nch.iter()).all(|(ck, cn)| {
                        self.nodes.get(ck).is_some_and(|co| {
                            std::mem::discriminant(co) == std::mem::discriminant(cn)
                                && co.id() == cn.id()
                        })
                    })
                {
                    for (ck, cn) in cur_keys.into_iter().zip(nch.iter()) {
                        self.sync_node_in_place(ck, cn, patched_revs, depth + 1, res)?;
                    }
                } else {
                    for ck in cur_keys {
                        self.detach_subtree(ck, res);
                    }
                    let mut rebuilt = Vec::with_capacity(nch.len());
                    for cn in nch {
                        let ck = self
                            .attach_subtree(
                                cn,
                                ParentSlot::TabPanel {
                                    tabs_key: key,
                                    tab_idx: tidx,
                                },
                                depth + 1,
                                false,
                                res,
                            )
                            .ok()?;
                        rebuilt.push(ck);
                    }
                    self.tab_children.insert((key, tidx), rebuilt);
                    res.dirty_tab_panels.insert((key, tidx));
                }
            }
        }

        Some(())
    }

    /// Looks up a tab item metadata slice without cloning children.
    pub fn tab_item(&self, tabs_key: NodeKey, idx: usize) -> Option<&UiTabItem> {
        match self.nodes.get(&tabs_key) {
            Some(UiNode::Tabs { tabs, .. }) => tabs.get(idx),
            _ => None,
        }
    }
}
