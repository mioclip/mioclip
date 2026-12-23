//! The full matching pipeline that decides whether an action appears, and with
//! what text.
//!
//! ```text
//! full selection
//!   → app filter          (required apps / excluded apps)
//!   → requirements        (conjunctive; url/isurl/email/path also narrow)
//!   → regex               (applied to the NARROWED text, not the original)
//!   → matched text        (the regex match, else the narrowed text)
//! ```
//!
//! The regex running against already-narrowed text is the part that is easy to
//! get wrong and hard to notice: a pattern anchored with `^`/`$` behaves
//! completely differently depending on which side of the narrowing it sees.

use fancy_regex::Regex;

use crate::requirement::{Context, Requirements};

/// Why a config's regex could not be used.
#[derive(Debug, thiserror::Error)]
pub enum MatcherError {
    #[error("invalid regex {pattern:?}: {source}")]
    Regex {
        pattern: String,
        #[source]
        source: Box<fancy_regex::Error>,
    },
}

/// What an action receives when it matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// The selection after requirement narrowing.
    pub narrowed: String,
    /// The text the action acts on: the regex match if there was a regex,
    /// otherwise the narrowed text.
    pub matched: String,
    /// Capture groups from the regex, index 0 being the whole match. Empty when
    /// no regex was configured.
    pub captures: Vec<String>,
}

/// Compiled matching rules for one action.
#[derive(Debug, Default, Clone)]
pub struct Matcher {
    requirements: Requirements,
    regex: Option<Regex>,
    required_apps: Vec<String>,
    extra_required_apps: Vec<String>,
    excluded_apps: Vec<String>,
    never: bool,
}

impl Matcher {
    pub fn new(requirements: Requirements) -> Self {
        Self {
            requirements,
            ..Default::default()
        }
    }

    /// A matcher that never matches any input.
    pub fn never() -> Self {
        Self {
            never: true,
            ..Default::default()
        }
    }

    /// Compile the matching fields carried by one typed action.
    ///
    /// Keeping this conversion here means every caller — built-ins, imported
    /// packages and future dynamic actions — uses exactly the same pipeline.
    pub fn from_action(action: &crate::model::Action) -> Result<Self, MatcherError> {
        let mut matcher = Self::new(action.requirements.clone())
            .with_required_apps(action.required_apps.clone())
            .with_excluded_apps(action.excluded_apps.clone());
        if let Some(pattern) = &action.regex {
            matcher = matcher.with_regex(pattern)?;
        }
        Ok(matcher)
    }

    /// Attach a regex.
    ///
    /// PopClip's string patterns are ICU; we compile them with `fancy-regex`,
    /// which covers the same ground for everything the shipped extensions
    /// actually use — including lookbehind — but is not byte-for-byte ICU. A
    /// pattern that fails here is reported rather than silently dropped, since
    /// an action with no regex matches far more than intended.
    pub fn with_regex(mut self, pattern: &str) -> Result<Self, MatcherError> {
        let regex = Regex::new(pattern).map_err(|source| MatcherError::Regex {
            pattern: pattern.to_string(),
            source: Box::new(source),
        })?;
        self.regex = Some(regex);
        Ok(self)
    }

    pub fn with_required_apps(mut self, apps: Vec<String>) -> Self {
        self.required_apps = apps;
        self
    }

    pub fn with_excluded_apps(mut self, apps: Vec<String>) -> Self {
        self.excluded_apps = apps;
        self
    }

    /// Intersects user-configured allowed apps with any manifest `required apps`.
    pub fn add_user_required_apps(&mut self, apps: Vec<String>) {
        if self.extra_required_apps.is_empty() {
            self.extra_required_apps = apps;
        } else {
            self.extra_required_apps
                .retain(|existing| apps.iter().any(|cand| cand.eq_ignore_ascii_case(existing)));
        }
    }

    /// Unions user-configured excluded apps with any manifest `excluded apps`.
    pub fn add_user_excluded_apps(&mut self, apps: Vec<String>) {
        for app in apps {
            if !self
                .excluded_apps
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&app))
            {
                self.excluded_apps.push(app);
            }
        }
    }

    /// Decide whether the action appears, and what text it gets.
    pub fn evaluate(&self, full_text: &str, process: &str, ctx: &Context) -> Option<Match> {
        if self.never || !self.app_allows(process) {
            return None;
        }

        let narrowed = self.requirements.evaluate(full_text, ctx)?;

        let Some(regex) = &self.regex else {
            return Some(Match {
                matched: narrowed.clone(),
                narrowed,
                captures: Vec::new(),
            });
        };

        // A regex error at match time (catastrophic backtracking, mostly) hides
        // the action rather than propagating: one bad extension should not take
        // down the bar.
        let caps = match regex.captures(&narrowed) {
            Ok(Some(caps)) => caps,
            Ok(None) => return None,
            Err(e) => {
                tracing::warn!("regex failed against selection: {e}");
                return None;
            }
        };

        let matched = caps.get(0).map(|m| m.as_str().to_string())?;
        let captures = caps
            .iter()
            .map(|c| c.map(|m| m.as_str().to_string()).unwrap_or_default())
            .collect();

        Some(Match {
            narrowed,
            matched,
            captures,
        })
    }

    pub fn app_allows(&self, process: &str) -> bool {
        if !self.required_apps.is_empty() && !matches_app(process, &self.required_apps) {
            return false;
        }
        if !self.extra_required_apps.is_empty() && !matches_app(process, &self.extra_required_apps)
        {
            return false;
        }
        !matches_app(process, &self.excluded_apps)
    }

    /// Returns true if this matcher accepts arbitrary selected text without regex
    /// or specialized data type filters (like Url, Email, Path).
    pub fn is_unconditional_text(&self) -> bool {
        !self.never && self.regex.is_none() && self.requirements.is_unconditional_text()
    }

    /// Checks only `option-*` requirements against `options`.
    pub fn options_allow(&self, options: &std::collections::HashMap<String, String>) -> bool {
        !self.never && self.requirements.options_allow(options)
    }

    /// Returns true when this matcher can appear in deferred mode (text unread,
    /// while process name, options, `can_paste`, and `can_cut` are known).
    pub fn matches_deferred(&self, process: &str, ctx: &Context) -> bool {
        !self.never
            && self.regex.is_none()
            && self.app_allows(process)
            && self.requirements.matches_deferred(ctx)
    }
}

/// Match a process name against a config's app list.
///
/// Compares case-insensitively, and with `.exe` optional, so a config may name
/// either `code.exe` or `code`. Deliberately exact rather than substring: these
/// lists gate whether an action runs at all, and a substring rule would let
/// `code` match `vscode.exe`.
fn matches_app(process: &str, list: &[String]) -> bool {
    if list.is_empty() {
        return false;
    }
    let process = process.to_ascii_lowercase();
    let stem = process.strip_suffix(".exe").unwrap_or(&process);

    list.iter().any(|entry| {
        let entry = entry.trim().to_ascii_lowercase();
        let entry_stem = entry.strip_suffix(".exe").unwrap_or(&entry);
        entry_stem == stem
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::requirement::Requirements;

    fn reqs(values: &[&str]) -> Requirements {
        Requirements::parse(values).0
    }

    fn ctx() -> Context<'static> {
        Context::default()
    }

    #[test]
    fn without_a_regex_the_action_gets_the_narrowed_text() {
        let m = Matcher::new(Requirements::default_text());
        let got = m.evaluate("hello world", "notepad.exe", &ctx()).unwrap();
        assert_eq!(got.narrowed, "hello world");
        assert_eq!(got.matched, "hello world");
        assert!(got.captures.is_empty());
    }

    /// The pipeline's defining behaviour: the regex sees the *narrowed* text.
    /// Anchored to the whole string, this only passes if narrowing ran first.
    #[test]
    fn regex_applies_after_requirement_narrowing() {
        let m = Matcher::new(reqs(&["url"]))
            .with_regex(r"^https://(.+)$")
            .unwrap();

        let got = m
            .evaluate("去看看 apple.com 吧", "chrome.exe", &ctx())
            .unwrap();
        assert_eq!(got.narrowed, "https://apple.com");
        assert_eq!(got.matched, "https://apple.com");
        assert_eq!(got.captures[1], "apple.com");
    }

    #[test]
    fn matched_text_is_the_regex_match_not_the_whole_selection() {
        let m = Matcher::new(Requirements::default_text())
            .with_regex(r"\d{4}-\d{2}-\d{2}")
            .unwrap();

        let got = m
            .evaluate("due on 2026-08-04 sharp", "x.exe", &ctx())
            .unwrap();
        assert_eq!(got.narrowed, "due on 2026-08-04 sharp");
        assert_eq!(got.matched, "2026-08-04");
    }

    #[test]
    fn no_regex_match_hides_the_action() {
        let m = Matcher::new(Requirements::default_text())
            .with_regex(r"^\d+$")
            .unwrap();
        assert!(m.evaluate("not a number", "x.exe", &ctx()).is_none());
    }

    #[test]
    fn failed_requirements_hide_the_action_before_the_regex_runs() {
        let m = Matcher::new(reqs(&["url"])).with_regex(r".*").unwrap();
        assert!(m.evaluate("no link here", "x.exe", &ctx()).is_none());
    }

    /// Lookbehind is ICU syntax that the plain `regex` crate rejects; one real
    /// PopClip extension relies on it.
    #[test]
    fn supports_lookbehind() {
        let m = Matcher::new(Requirements::default_text())
            .with_regex(r"(?<=://)[^/]+")
            .unwrap();
        let got = m
            .evaluate("https://example.com/path", "x.exe", &ctx())
            .unwrap();
        assert_eq!(got.matched, "example.com");
    }

    #[test]
    fn invalid_regex_is_reported_not_swallowed() {
        let err = Matcher::new(Requirements::default_text()).with_regex(r"(unclosed");
        assert!(err.is_err());
    }

    #[test]
    fn required_apps_gates_by_process() {
        let m =
            Matcher::new(Requirements::default_text()).with_required_apps(vec!["code.exe".into()]);
        assert!(m.evaluate("x", "code.exe", &ctx()).is_some());
        assert!(m.evaluate("x", "notepad.exe", &ctx()).is_none());
    }

    #[test]
    fn excluded_apps_blocks_by_process() {
        let m =
            Matcher::new(Requirements::default_text()).with_excluded_apps(vec!["excel.exe".into()]);
        assert!(m.evaluate("x", "excel.exe", &ctx()).is_none());
        assert!(m.evaluate("x", "notepad.exe", &ctx()).is_some());
    }

    #[test]
    fn app_matching_ignores_case_and_optional_exe() {
        let m = Matcher::new(Requirements::default_text()).with_required_apps(vec!["Code".into()]);
        assert!(m.evaluate("x", "code.exe", &ctx()).is_some());
        assert!(m.evaluate("x", "CODE.EXE", &ctx()).is_some());
    }

    /// Substring matching here would let `code` gate on `vscode.exe`, silently
    /// enabling actions in the wrong app.
    #[test]
    fn app_matching_is_not_substring_based() {
        let m = Matcher::new(Requirements::default_text()).with_required_apps(vec!["code".into()]);
        assert!(m.evaluate("x", "vscode.exe", &ctx()).is_none());
    }

    #[test]
    fn matching_empty_text_distinguishes_paste_from_text_actions() {
        let paste_matcher = Matcher::new(reqs(&["paste"]));
        assert!(paste_matcher.evaluate("", "notepad.exe", &ctx()).is_some());
        assert!(
            paste_matcher
                .evaluate("   ", "notepad.exe", &ctx())
                .is_some()
        );
        assert!(
            paste_matcher
                .evaluate("\n\t ", "notepad.exe", &ctx())
                .is_some()
        );

        let text_matcher = Matcher::new(Requirements::default_text());
        assert!(text_matcher.evaluate("", "notepad.exe", &ctx()).is_none());
        assert!(
            text_matcher
                .evaluate("   ", "notepad.exe", &ctx())
                .is_none()
        );

        let copy_matcher = Matcher::new(reqs(&["copy"]));
        assert!(copy_matcher.evaluate("", "notepad.exe", &ctx()).is_none());

        let url_matcher = Matcher::new(reqs(&["url"]));
        assert!(url_matcher.evaluate("", "notepad.exe", &ctx()).is_none());
    }

    #[test]
    fn user_app_filters_intersect_required_and_union_excluded() {
        let mut m = Matcher::new(Requirements::default_text())
            .with_required_apps(vec!["code.exe".into(), "cursor.exe".into()]);
        m.add_user_required_apps(vec!["code.exe".into(), "notepad.exe".into()]);
        assert!(m.app_allows("code.exe"));
        assert!(!m.app_allows("cursor.exe"));
        assert!(!m.app_allows("notepad.exe"));

        let mut ex =
            Matcher::new(Requirements::default_text()).with_excluded_apps(vec!["excel.exe".into()]);
        ex.add_user_excluded_apps(vec!["notepad.exe".into(), "excel.exe".into()]);
        assert!(!ex.app_allows("excel.exe"));
        assert!(!ex.app_allows("notepad.exe"));
        assert!(ex.app_allows("code.exe"));
    }
}
