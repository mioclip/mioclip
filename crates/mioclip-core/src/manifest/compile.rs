use crate::rules::{AppCaptureMode, AppRule};

use super::schema::*;

/// Effective runtime behavior resolved for the current foreground/target window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveWindowProfile {
    pub mode: Option<AppCaptureMode>,
    pub uia_skip: bool,
    pub editable: EditablePolicy,
    pub editable_cursors: Vec<CursorKind>,
    pub client_area_only: bool,
    pub client_insets: WindowInsets,
    pub suppress_non_ibeam: bool,
    pub cursor_exempt: bool,
    pub disable_triggers: Vec<RuleTriggerKind>,
    pub staged_write_ms: Option<u32>,
    pub auto_copy_ms: Option<u32>,
    pub allow_ctrl_c: bool,
    pub allow_deferred: bool,
    pub copy_shortcut: CopyShortcut,
    pub paste_shortcut: PasteShortcut,
    pub paste_settle_ms: Option<u32>,
    pub is_browser: bool,
    pub prefer_place: BarPlacePolicy,
    pub address_bar_ids: Vec<String>,
    pub title_suffixes: Vec<String>,
}

impl Default for EffectiveWindowProfile {
    fn default() -> Self {
        Self {
            mode: None,
            uia_skip: false,
            editable: EditablePolicy::Default,
            editable_cursors: Vec::new(),
            client_area_only: false,
            client_insets: WindowInsets::default(),
            suppress_non_ibeam: false,
            cursor_exempt: false,
            disable_triggers: Vec::new(),
            staged_write_ms: None,
            auto_copy_ms: None,
            allow_ctrl_c: true,
            allow_deferred: true,
            copy_shortcut: CopyShortcut::CtrlC,
            paste_shortcut: PasteShortcut::CtrlV,
            paste_settle_ms: None,
            is_browser: false,
            prefer_place: BarPlacePolicy::Auto,
            address_bar_ids: Vec::new(),
            title_suffixes: Vec::new(),
        }
    }
}

impl EffectiveWindowProfile {
    pub fn is_trigger_disabled(&self, kind: crate::hook::gesture::TriggerKind) -> bool {
        self.disable_triggers
            .iter()
            .any(|rule_kind| rule_kind.matches_trigger(kind))
    }

    pub fn action_policy(&self) -> ProcessActionPolicy {
        ProcessActionPolicy {
            staged_write_ms: self.staged_write_ms,
            allow_ctrl_c: self.allow_ctrl_c,
            copy_shortcut: self.copy_shortcut,
            paste_shortcut: self.paste_shortcut,
            paste_settle_ms: self.paste_settle_ms,
        }
    }
}

#[derive(Debug, Clone)]
struct CompiledAppEntry {
    priority: i32,
    matcher: RuleMatcher,
    mode: Option<AppCaptureMode>,
    adapter: Option<AdapterSpec>,
}

/// Unified compiled ruleset merging user manual rules with active subscribed manifests.
#[derive(Debug, Clone, Default)]
pub struct CompiledRules {
    local_apps: Vec<AppRule>,
    subscribed_rules: Vec<CompiledAppEntry>,
    website_patterns: Vec<String>,
    active_rule_count: usize,
}

impl CompiledRules {
    pub fn from_local(local_apps: &[AppRule], local_sites: &[String]) -> Self {
        Self::compile(local_apps, local_sites, &[])
    }

    pub fn compile(
        local_apps: &[AppRule],
        local_sites: &[String],
        subscribed: &[ResolvedRuleItem],
    ) -> Self {
        let mut subscribed_rules = Vec::new();
        let mut website_patterns: Vec<String> = local_sites
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let mut active_subscribed = 0usize;

        for item in subscribed {
            if !item.is_active() {
                continue;
            }
            active_subscribed += 1;
            match item.kind {
                RuleKind::Website => {
                    for p in &item.patterns {
                        let clean = p.trim();
                        if !clean.is_empty() {
                            website_patterns.push(clean.to_string());
                        }
                    }
                }
                RuleKind::App | RuleKind::Adapter => {
                    if let Some(matcher) = &item.matcher {
                        subscribed_rules.push(CompiledAppEntry {
                            priority: item.priority,
                            matcher: matcher.clone(),
                            mode: item.mode,
                            adapter: item.adapter.clone(),
                        });
                    }
                }
                RuleKind::Unknown => {}
            }
        }

        // Highest explicit priority wins first while preserving manifest order for ties.
        subscribed_rules.sort_by_key(|a| std::cmp::Reverse(a.priority));

        Self {
            local_apps: local_apps.to_vec(),
            subscribed_rules,
            website_patterns,
            active_rule_count: local_apps.len() + local_sites.len() + active_subscribed,
        }
    }

    pub fn website_patterns(&self) -> &[String] {
        &self.website_patterns
    }

    pub fn active_rule_count(&self) -> usize {
        self.active_rule_count
    }

    /// Resolves capture mode for a process (manual user app rules take priority over subscriptions).
    pub fn resolve_process_mode(&self, process: &str) -> Option<AppCaptureMode> {
        if let Some(mode) = crate::rules::match_app_rule(process, &self.local_apps) {
            return Some(mode);
        }
        let snap = WindowSnapshot::from_process(process);
        self.subscribed_rules
            .iter()
            .find(|r| r.mode.is_some() && r.matcher.matches(&snap))
            .and_then(|r| r.mode)
    }

    pub fn is_process_disabled(&self, process: &str) -> bool {
        self.resolve_process_mode(process) == Some(AppCaptureMode::Disabled)
    }

    /// Resolves clipboard staging delay, copy allowance, and copy/paste shortcuts for a window.
    pub fn action_policy_for_window(&self, snap: &WindowSnapshot) -> ProcessActionPolicy {
        self.resolve_capture_profile(snap, None, None, None, None)
            .action_policy()
    }

    /// Resolves clipboard & keystroke policy for a process basename when no HWND snapshot is needed.
    pub fn action_policy_for_process(&self, process: &str) -> ProcessActionPolicy {
        let snap = WindowSnapshot::from_process(process);
        self.action_policy_for_window(&snap)
    }

    /// Resolves clipboard staging delay and `Ctrl+C` allowance for deferred/button fetches.
    pub fn clipboard_policy_for_process(&self, process: &str) -> (Option<u32>, bool) {
        let policy = self.action_policy_for_process(process);
        (policy.staged_write_ms, policy.allow_ctrl_c)
    }

    pub fn browser_adapter_for(&self, snap: &WindowSnapshot) -> Option<(Vec<String>, Vec<String>)> {
        let mut matched = false;
        let mut address_bar_ids = Vec::new();
        let mut title_suffixes = Vec::new();
        for entry in &self.subscribed_rules {
            if let Some(spec) = &entry.adapter
                && spec.is_browser
                && entry.matcher.matches(snap)
            {
                matched = true;
                address_bar_ids.extend(spec.address_bar_ids.iter().cloned());
                title_suffixes.extend(spec.title_suffixes.iter().cloned());
            }
        }
        matched.then_some((address_bar_ids, title_suffixes))
    }

    /// Resolves the full capture & editability profile across foreground, trigger, point, start, and end windows.
    pub fn resolve_capture_profile(
        &self,
        fg: &WindowSnapshot,
        trigger: Option<&WindowSnapshot>,
        point: Option<&WindowSnapshot>,
        start: Option<&WindowSnapshot>,
        end: Option<&WindowSnapshot>,
    ) -> EffectiveWindowProfile {
        let mut profile = EffectiveWindowProfile {
            mode: crate::rules::match_app_rule(&fg.process, &self.local_apps),
            ..Default::default()
        };

        let mut uia_decided = false;
        let mut suppress_non_ibeam_opt: Option<bool> = None;
        let mut cursor_exempt_opt: Option<bool> = None;
        let mut client_area_only_opt: Option<bool> = None;
        let mut allow_deferred_opt: Option<bool> = None;
        let mut copy_policy_decided = false;
        let mut copy_shortcut_opt: Option<CopyShortcut> = None;
        let mut paste_shortcut_opt: Option<PasteShortcut> = None;
        let mut insets_decided = false;

        for entry in &self.subscribed_rules {
            let fg_match = entry.matcher.matches(fg);

            if let Some(spec) = &entry.adapter {
                // Non-IBeam suppression spans foreground/trigger/start/end so dragging out of file lists works.
                if let Some(suppress) = spec.suppress_non_ibeam
                    && suppress_non_ibeam_opt.is_none()
                    && (fg_match
                        || trigger.is_some_and(|s| entry.matcher.matches(s))
                        || start.is_some_and(|s| entry.matcher.matches(s))
                        || end.is_some_and(|s| entry.matcher.matches(s)))
                {
                    suppress_non_ibeam_opt = Some(suppress);
                }

                // Read-only `never` override applies if ANY hovered/foreground/trigger window matches
                // (e.g. a floating image preview child or modal popup).
                if spec.editable == EditablePolicy::Never
                    && (fg_match
                        || trigger.is_some_and(|s| entry.matcher.matches(s))
                        || point.is_some_and(|s| entry.matcher.matches(s)))
                {
                    profile.editable = EditablePolicy::Never;
                }
            }

            if !fg_match {
                continue;
            }

            if profile.mode.is_none()
                && let Some(m) = entry.mode
            {
                profile.mode = Some(m);
            }

            let Some(spec) = &entry.adapter else {
                continue;
            };

            if !uia_decided && spec.uia != UiaPolicy::Default {
                profile.uia_skip = spec.uia == UiaPolicy::Skip;
                uia_decided = true;
            }
            if cursor_exempt_opt.is_none() {
                cursor_exempt_opt = spec.cursor_exempt;
            }
            if client_area_only_opt.is_none() {
                client_area_only_opt = spec.client_area_only;
            }
            if allow_deferred_opt.is_none() {
                allow_deferred_opt = spec.allow_deferred;
            }
            if !copy_policy_decided && (spec.allow_ctrl_c.is_some() || spec.copy_shortcut.is_some())
            {
                copy_policy_decided = true;
                if spec.allow_ctrl_c == Some(false)
                    || spec.copy_shortcut == Some(CopyShortcut::None)
                {
                    profile.allow_ctrl_c = false;
                    copy_shortcut_opt = Some(CopyShortcut::None);
                } else {
                    profile.allow_ctrl_c = true;
                    copy_shortcut_opt = Some(spec.copy_shortcut.unwrap_or(CopyShortcut::CtrlC));
                }
            }
            if paste_shortcut_opt.is_none() {
                paste_shortcut_opt = spec.paste_shortcut;
            }
            if profile.paste_settle_ms.is_none() {
                profile.paste_settle_ms = spec.paste_settle_ms;
            }
            if !insets_decided && let Some(insets) = spec.client_insets {
                profile.client_insets = insets;
                insets_decided = true;
            }
            for trigger_kind in &spec.disable_triggers {
                if *trigger_kind != RuleTriggerKind::Unknown
                    && !profile.disable_triggers.contains(trigger_kind)
                {
                    profile.disable_triggers.push(*trigger_kind);
                }
            }
            if spec.is_browser {
                profile.is_browser = true;
                profile
                    .address_bar_ids
                    .extend(spec.address_bar_ids.iter().cloned());
                profile
                    .title_suffixes
                    .extend(spec.title_suffixes.iter().cloned());
            }
            if profile.staged_write_ms.is_none() {
                profile.staged_write_ms = spec.staged_write_ms;
            }
            if profile.auto_copy_ms.is_none() {
                profile.auto_copy_ms = spec.auto_copy_ms;
            }
            if profile.prefer_place == BarPlacePolicy::Auto
                && spec.prefer_place != BarPlacePolicy::Auto
            {
                profile.prefer_place = spec.prefer_place;
            }
            if profile.editable == EditablePolicy::Default
                && spec.editable != EditablePolicy::Default
            {
                profile.editable = spec.editable;
                if spec.editable == EditablePolicy::ClientCursors {
                    profile.editable_cursors = spec.editable_cursors.clone();
                }
            }
        }

        profile.suppress_non_ibeam = suppress_non_ibeam_opt.unwrap_or(false);
        profile.cursor_exempt = cursor_exempt_opt.unwrap_or(false);
        profile.client_area_only = client_area_only_opt.unwrap_or(false);
        profile.allow_deferred = allow_deferred_opt.unwrap_or(true);
        if let Some(shortcut) = copy_shortcut_opt {
            profile.copy_shortcut = shortcut;
        }
        if let Some(shortcut) = paste_shortcut_opt {
            profile.paste_shortcut = shortcut;
        }

        profile
    }
}
