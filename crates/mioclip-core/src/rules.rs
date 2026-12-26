//! Rules engine for App & Website exclusions (Blacklist, Whitelist exceptions, Domain Wildcards).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

const MAX_REGEX_CACHE: usize = 256;

static REGEX_CACHE: LazyLock<Mutex<HashMap<String, Option<Arc<regex::Regex>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn get_or_compile_regex(pattern: &str) -> Option<Arc<regex::Regex>> {
    let mut cache = REGEX_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(re) = cache.get(pattern) {
        return re.clone();
    }
    let compiled = regex::Regex::new(pattern).ok().map(Arc::new);
    if cache.len() >= MAX_REGEX_CACHE {
        cache.clear();
    }
    cache.insert(pattern.to_string(), compiled.clone());
    compiled
}

/// Case-insensitive search in a string collection without extra allocations.
#[inline]
pub fn contains_ignore_case(list: &[String], value: &str) -> bool {
    let v_clean = value.trim();
    list.iter()
        .any(|item| item.trim().eq_ignore_ascii_case(v_clean))
}

/// The capture strategy mode for a specific application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppCaptureMode {
    /// Pure UIA / Non-invasive mode (No synthetic copy keys injected, deferred fallback).
    /// Perfect for Excel, Word, PowerPoint and apps with native popups.
    #[default]
    PureUia,
    /// Completely disabled / silent in this application.
    Disabled,
    /// Aggressive copy fallback (Sends Ctrl+C / Ctrl+Insert on selection for legacy apps).
    Aggressive,
}

impl AppCaptureMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::PureUia => "pure_uia",
            Self::Aggressive => "aggressive",
        }
    }
}

impl std::str::FromStr for AppCaptureMode {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "disabled" | "disable" | "exclude" | "excluded" => Self::Disabled,
            "pure_uia" | "pureuia" | "deferred" | "no_keystroke" => Self::PureUia,
            "aggressive" | "fallback" | "clipboard" => Self::Aggressive,
            _ => Self::PureUia,
        })
    }
}

/// An application rule specifying a process matching pattern and its capture strategy.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AppRule {
    pub pattern: String,
    #[serde(default)]
    pub mode: AppCaptureMode,
}

impl AppRule {
    pub fn new(pattern: impl Into<String>, mode: AppCaptureMode) -> Self {
        Self {
            pattern: pattern.into(),
            mode,
        }
    }

    pub fn disabled(pattern: impl Into<String>) -> Self {
        Self::new(pattern, AppCaptureMode::Disabled)
    }

    pub fn pure_uia(pattern: impl Into<String>) -> Self {
        Self::new(pattern, AppCaptureMode::PureUia)
    }

    pub fn aggressive(pattern: impl Into<String>) -> Self {
        Self::new(pattern, AppCaptureMode::Aggressive)
    }
}

/// Match a process name against application rules and return the matching capture mode,
/// or `None` if no rule matches.
pub fn match_app_rule(process_name: &str, rules: &[AppRule]) -> Option<AppCaptureMode> {
    if process_name.is_empty() || rules.is_empty() {
        return None;
    }

    let proc_clean = process_name.trim();
    let proc_stem = proc_clean.strip_suffix(".exe").unwrap_or(proc_clean);

    for rule in rules {
        let r = rule.pattern.trim();
        if r.is_empty() {
            continue;
        }

        let r_stem = r.strip_suffix(".exe").unwrap_or(r);

        if r.contains('*') || r.contains('?') {
            if glob_match(r, proc_clean) || glob_match(r, proc_stem) {
                return Some(rule.mode);
            }
        } else if proc_clean.eq_ignore_ascii_case(r)
            || proc_stem.eq_ignore_ascii_case(r_stem)
            || proc_clean.eq_ignore_ascii_case(&format!("{r_stem}.exe"))
        {
            return Some(rule.mode);
        }
    }

    None
}

/// Checks if a process executable name matches any disabled application rule.
pub fn matches_excluded_app(process_name: &str, rules: &[String]) -> bool {
    if process_name.is_empty() || rules.is_empty() {
        return false;
    }

    let proc_clean = process_name.trim();
    let proc_stem = proc_clean.strip_suffix(".exe").unwrap_or(proc_clean);

    for rule in rules {
        let r = rule.trim();
        if r.is_empty() {
            continue;
        }

        let r_stem = r.strip_suffix(".exe").unwrap_or(r);

        // Wildcard match (e.g. *game*, steam*)
        if r.contains('*') || r.contains('?') {
            if glob_match(r, proc_clean) || glob_match(r, proc_stem) {
                return true;
            }
        } else {
            // Exact match (case-insensitive, tolerating with or without .exe)
            if proc_clean.eq_ignore_ascii_case(r)
                || proc_stem.eq_ignore_ascii_case(r_stem)
                || proc_clean.eq_ignore_ascii_case(&format!("{r_stem}.exe"))
            {
                return true;
            }
        }
    }

    false
}

/// Checks if a URL or Domain matches the excluded website rules.
pub fn is_url_excluded(raw_url: &str, rules: &[String]) -> bool {
    let url_trimmed = raw_url.trim();
    if url_trimmed.is_empty() || rules.is_empty() {
        return false;
    }

    let (target_host, full_no_scheme) = parse_url_components(url_trimmed);

    // 1. First pass: Whitelist Exceptions (`!` prefix)
    for rule in rules {
        let r = rule.trim();
        if let Some(exception_rule) = r.strip_prefix('!') {
            let exp = exception_rule.trim();
            if !exp.is_empty()
                && match_single_url_rule(exp, target_host, full_no_scheme, url_trimmed)
            {
                return false;
            }
        }
    }

    // 2. Second pass: Blacklist Rules
    for rule in rules {
        let r = rule.trim();
        if r.is_empty() || r.starts_with('!') {
            continue;
        }

        if match_single_url_rule(r, target_host, full_no_scheme, url_trimmed) {
            return true;
        }
    }

    false
}

/// Universally strips the trailing browser application name from standard window titles.
///
/// Across Windows/macOS/Linux, all Chromium, Gecko, and WebKit browsers format their window
/// title as `<Page Title> <Separator> <Browser Name>` (e.g. `Gemini - Google Chrome`,
/// `Docs — Mozilla Firefox`, `Project – AnyCustomBrowser`).
pub fn clean_browser_window_title(window_title: &str) -> &str {
    clean_browser_window_title_with(window_title, &[])
}

/// Strips browser title suffixes using rule-provided suffixes first, then standard separators.
pub fn clean_browser_window_title_with<'a>(
    window_title: &'a str,
    extra_suffixes: &[String],
) -> &'a str {
    let mut title = window_title.trim();

    for suffix in extra_suffixes {
        let s = suffix.trim();
        if s.is_empty() {
            continue;
        }
        let prefixed = format!(" - {s}");
        if let Some(stripped) = title.strip_suffix(&prefixed) {
            title = stripped.trim();
        }
        let em_prefixed = format!(" — {s}");
        if let Some(stripped) = title.strip_suffix(&em_prefixed) {
            title = stripped.trim();
        }
        let en_prefixed = format!(" – {s}");
        if let Some(stripped) = title.strip_suffix(&en_prefixed) {
            title = stripped.trim();
        }
    }

    // Generic Chromium/Gecko standard English suffixes
    const STANDARD_SUFFIXES: &[&str] = &[
        " - Google Chrome",
        " - Google Chrome (Incognito)",
        " - Google Chrome (无痕模式)",
        " - Microsoft\u{200B} Edge",
        " - Microsoft Edge",
        " - InPrivate",
        " — Mozilla Firefox",
        " - Mozilla Firefox",
    ];
    for &suffix in STANDARD_SUFFIXES {
        if let Some(stripped) = title.strip_suffix(suffix) {
            title = stripped.trim();
        }
    }

    // Strip browser profile labels (e.g. " - 个人", " - 工作", " - Personal", " - Work", " - Profile 1")
    const PROFILE_SUFFIXES: &[&str] = &[
        " - 个人",
        " - 工作",
        " - 默认",
        " - Personal",
        " - Work",
        " - Default",
        " - Profile 1",
        " - Profile 2",
        " - Profile 3",
    ];
    for &suffix in PROFILE_SUFFIXES {
        if let Some(stripped) = title.strip_suffix(suffix) {
            title = stripped.trim();
        }
    }

    // Strip multi-tab suffixes (e.g. " 和另外 21 个页面", " and 21 more pages")
    if let Some(idx) = title.rfind(" 和另外 ") {
        title = title[..idx].trim();
    } else if let Some(idx) = title.rfind(" and ") {
        let rest = &title[idx + 5..];
        if rest.contains("more pages")
            || rest.contains("other tabs")
            || rest.contains("other pages")
        {
            title = title[..idx].trim();
        }
    }

    // Standard browser separators in window titles: hyphen " - ", em dash " — ", en dash " – "
    const SEPARATORS: &[&str] = &[" - ", " — ", " – "];

    for &sep in SEPARATORS {
        if let Some((page_title, app_name)) = title.rsplit_once(sep) {
            let app_lower = app_name.trim().to_ascii_lowercase();
            let is_browser = app_lower.contains("chrome")
                || app_lower.contains("edge")
                || app_lower.contains("firefox")
                || app_lower.contains("browser")
                || app_name.contains("浏览器")
                || app_lower.contains("opera")
                || app_lower.contains("brave")
                || app_lower.contains("vivaldi")
                || app_lower == "arc"
                || app_lower.starts_with("arc ")
                || app_lower.ends_with(" arc");
            if is_browser {
                let clean_page = page_title.trim();
                if !clean_page.is_empty() {
                    return clean_page;
                }
            }
        }
    }

    title
}

/// Checks if an active browser page is excluded, consulting the detected URL
/// first, and falling back to matching against the browser window title.
pub fn is_browser_page_excluded(url: Option<&str>, window_title: &str, rules: &[String]) -> bool {
    is_browser_page_excluded_with(url, window_title, rules, &[])
}

/// Same as [`is_browser_page_excluded`], stripping `extra_suffixes` from rule adapters first.
pub fn is_browser_page_excluded_with(
    url: Option<&str>,
    window_title: &str,
    rules: &[String],
    extra_suffixes: &[String],
) -> bool {
    if rules.is_empty() {
        return false;
    }

    // 1. If we have a URL from the browser, it is the most accurate source
    if let Some(u) = url {
        let u_clean = u.trim();
        if !u_clean.is_empty() {
            return is_url_excluded(u_clean, rules);
        }
    }

    // 2. Fallback: match rules against the cleaned browser window title
    let title_clean = clean_browser_window_title_with(window_title, extra_suffixes);
    if title_clean.is_empty() {
        return false;
    }

    // Check whitelist exceptions first
    for rule in rules {
        let r = rule.trim();
        if let Some(exception_rule) = r.strip_prefix('!') {
            let exp = exception_rule.trim();
            if match_rule_against_title(exp, title_clean) {
                return false;
            }
        }
    }

    // Check blacklist rules against title
    for rule in rules {
        let r = rule.trim();
        if r.is_empty() || r.starts_with('!') {
            continue;
        }
        if match_rule_against_title(r, title_clean) {
            return true;
        }
    }

    false
}

fn match_rule_against_title(rule: &str, title_clean: &str) -> bool {
    let r = rule.trim();
    if r.is_empty() {
        return false;
    }

    // Regex rule
    if let Some(pattern) = r.strip_prefix("regex:") {
        if let Some(re) = get_or_compile_regex(pattern.trim()) {
            return re.is_match(title_clean);
        }
        return false;
    }

    let r_no_scheme = if let Some(idx) = r.find("://") {
        &r[idx + 3..]
    } else {
        r
    };

    let domain_part = r_no_scheme
        .trim_start_matches("*.")
        .trim_start_matches('.')
        .split('/')
        .next()
        .unwrap_or(r_no_scheme);

    // 1. Direct domain match in title (e.g. "figma.com", "github.com", "google.com")
    if title_contains_ignore_ascii_case(title_clean, domain_part) {
        return true;
    }

    // 2. Exact match for popular search engine homepage/results titles
    // For google.com:
    // - Home page title is "Google"
    // - Search result title ends with " - Google 搜索", " - Google Search", " - Google 検索", " - Google 搜尋"
    let is_search_engine_match = (domain_part.eq_ignore_ascii_case("google.com")
        && (title_clean.eq_ignore_ascii_case("google")
            || title_contains_ignore_ascii_case(title_clean, "Google 搜索")
            || title_contains_ignore_ascii_case(title_clean, "Google Search")
            || title_contains_ignore_ascii_case(title_clean, "Google 検索")
            || title_contains_ignore_ascii_case(title_clean, "Google 搜尋")))
        || (domain_part.eq_ignore_ascii_case("baidu.com")
            && (title_clean.contains("百度一下") || title_clean.contains("百度搜索")))
        || (domain_part.eq_ignore_ascii_case("bing.com")
            && (title_clean.eq_ignore_ascii_case("bing")
                || title_contains_ignore_ascii_case(title_clean, "Bing 搜索")
                || title_clean.ends_with(" - Bing")));

    if is_search_engine_match {
        return true;
    }

    // 3. Site brand matching in page title (e.g. "GitHub" in "mioclip · GitHub", "Figma" in "Design File – Figma")
    // Note: Brand matching on cleaned page title is enabled for all sites except google.com
    // (which is handled specifically above to prevent false positives on Gemini/Docs/Gmail).
    let brand = domain_part.split('.').next().unwrap_or(domain_part);
    if brand.len() >= 3
        && !domain_part.eq_ignore_ascii_case("google.com")
        && title_contains_ignore_ascii_case(title_clean, brand)
    {
        return true;
    }

    // 4. Wildcard rule (e.g. "*github*", "*notion*", "*figma*")
    if r_no_scheme.contains('*') || r_no_scheme.contains('?') {
        let pattern = if r_no_scheme.starts_with("*.") {
            // e.g. `*.github.com` -> check `*github.com*`
            format!("*{}*", domain_part)
        } else {
            r_no_scheme.to_string()
        };
        if glob_match(&pattern, title_clean) {
            return true;
        }
    }

    false
}

#[inline]
fn title_contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.len() < needle.len() {
        return false;
    }
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

/// Zero-allocation URL component parser returning borrowed string slices `(host, full_without_scheme)`.
#[inline]
fn parse_url_components(raw: &str) -> (&str, &str) {
    let clean = raw.trim();

    // Strip scheme
    let without_scheme = if let Some(idx) = clean.find("://") {
        &clean[idx + 3..]
    } else {
        clean
    };

    // Split host and path
    let host_part = if let Some(slash_idx) = without_scheme.find('/') {
        &without_scheme[..slash_idx]
    } else {
        without_scheme
    };

    // Strip port if present
    let host = if let Some(colon_idx) = host_part.find(':') {
        &host_part[..colon_idx]
    } else {
        host_part
    };

    (host, without_scheme)
}

fn match_single_url_rule(
    rule: &str,
    target_host: &str,
    full_no_scheme: &str,
    raw_url: &str,
) -> bool {
    let r = rule.trim();
    if r.is_empty() {
        return false;
    }

    // Regex rule (cached compilation)
    if let Some(pattern) = r.strip_prefix("regex:") {
        if let Some(re) = get_or_compile_regex(pattern.trim()) {
            return re.is_match(raw_url) || re.is_match(full_no_scheme);
        }
        return false;
    }

    // Path-based rule (e.g. figma.com/design/* or github.com/*/edit/*)
    let r_no_scheme = if let Some(idx) = r.find("://") {
        &r[idx + 3..]
    } else {
        r
    };

    if r_no_scheme.contains('/') && !r_no_scheme.ends_with('/') {
        let pattern = r_no_scheme.trim_end_matches('/');
        return glob_match(pattern, full_no_scheme) || glob_match(pattern, raw_url);
    }

    // Domain-level rule (e.g. figma.com, *.figma.com, .figma.com)
    let domain_rule = r_no_scheme.trim_end_matches('/');

    // Wildcard subdomain: *.example.com or .example.com
    if let Some(root_domain) = domain_rule
        .strip_prefix("*.")
        .or_else(|| domain_rule.strip_prefix('.'))
    {
        let root = root_domain.trim();
        return target_host.eq_ignore_ascii_case(root)
            || target_host
                .strip_prefix("www.")
                .is_some_and(|h| h.eq_ignore_ascii_case(root))
            || target_host.ends_with(&format!(".{root}"))
            || target_host.ends_with(&format!(".{}", root.to_ascii_lowercase()));
    }

    // Generic wildcard: *notion.so* or *vscode.dev*
    if domain_rule.contains('*') || domain_rule.contains('?') {
        return glob_match(domain_rule, target_host) || glob_match(domain_rule, full_no_scheme);
    }

    // Exact domain match (e.g. figma.com)
    if target_host.eq_ignore_ascii_case(domain_rule) {
        return true;
    }

    if let Some(bare) = domain_rule.strip_prefix("www.") {
        if target_host.eq_ignore_ascii_case(bare) {
            return true;
        }
    } else if let Some(target_bare) = target_host.strip_prefix("www.")
        && target_bare.eq_ignore_ascii_case(domain_rule)
    {
        return true;
    }

    false
}

/// High-performance wildcard glob matcher supporting `*` and `?` (ASCII zero-alloc fast path, Unicode-safe fallback).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    if pattern.is_ascii() && text.is_ascii() {
        let p = pattern.as_bytes();
        let t = text.as_bytes();

        let mut p_idx = 0;
        let mut t_idx = 0;
        let mut star_idx = None;
        let mut match_idx = 0;

        while t_idx < t.len() {
            if p_idx < p.len() && (p[p_idx] == b'?' || p[p_idx].eq_ignore_ascii_case(&t[t_idx])) {
                p_idx += 1;
                t_idx += 1;
            } else if p_idx < p.len() && p[p_idx] == b'*' {
                star_idx = Some(p_idx);
                match_idx = t_idx;
                p_idx += 1;
            } else if let Some(star) = star_idx {
                p_idx = star + 1;
                match_idx += 1;
                t_idx = match_idx;
            } else {
                return false;
            }
        }

        while p_idx < p.len() && p[p_idx] == b'*' {
            p_idx += 1;
        }

        p_idx == p.len()
    } else {
        // Unicode character-aware matching
        let p: Vec<char> = pattern.chars().flat_map(|c| c.to_lowercase()).collect();
        let t: Vec<char> = text.chars().flat_map(|c| c.to_lowercase()).collect();

        let mut p_idx = 0;
        let mut t_idx = 0;
        let mut star_idx = None;
        let mut match_idx = 0;

        while t_idx < t.len() {
            if p_idx < p.len() && (p[p_idx] == '?' || p[p_idx] == t[t_idx]) {
                p_idx += 1;
                t_idx += 1;
            } else if p_idx < p.len() && p[p_idx] == '*' {
                star_idx = Some(p_idx);
                match_idx = t_idx;
                p_idx += 1;
            } else if let Some(star) = star_idx {
                p_idx = star + 1;
                match_idx += 1;
                t_idx = match_idx;
            } else {
                return false;
            }
        }

        while p_idx < p.len() && p[p_idx] == '*' {
            p_idx += 1;
        }

        p_idx == p.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_matching() {
        let rules = vec![
            "photoshop.exe".to_string(),
            "code".to_string(),
            "*game*".to_string(),
        ];

        assert!(matches_excluded_app("Photoshop.exe", &rules));
        assert!(matches_excluded_app("photoshop", &rules));
        assert!(matches_excluded_app("Code.exe", &rules));
        assert!(matches_excluded_app("code", &rules));
        assert!(matches_excluded_app("MyGame_x64.exe", &rules));
        assert!(!matches_excluded_app("chrome.exe", &rules));
        assert!(!matches_excluded_app("notepad.exe", &rules));
    }

    #[test]
    fn test_exact_domain_does_not_block_subdomains() {
        // User's specific scenario: figma.com must NOT block docs.figma.com
        let rules = vec!["figma.com".to_string()];

        assert!(is_url_excluded("https://figma.com", &rules));
        assert!(is_url_excluded("https://figma.com/design/123", &rules));
        assert!(is_url_excluded("http://www.figma.com", &rules));
        assert!(is_url_excluded("figma.com", &rules));

        // Subdomains must NOT be blocked!
        assert!(!is_url_excluded("https://docs.figma.com", &rules));
        assert!(!is_url_excluded("https://docs.figma.com/guide/1", &rules));
        assert!(!is_url_excluded("https://help.figma.com", &rules));
        assert!(!is_url_excluded("https://forum.figma.com", &rules));
    }

    #[test]
    fn test_wildcard_subdomain_blocks_all() {
        let rules = vec!["*.figma.com".to_string()];

        assert!(is_url_excluded("https://figma.com", &rules));
        assert!(is_url_excluded("https://www.figma.com", &rules));
        assert!(is_url_excluded("https://docs.figma.com", &rules));
        assert!(is_url_excluded("https://app.sub.figma.com/page", &rules));
        assert!(!is_url_excluded("https://other-site.com", &rules));
    }

    #[test]
    fn test_whitelist_exception_overrides() {
        // Block all figma subdomains EXCEPT docs.figma.com
        let rules = vec!["*.figma.com".to_string(), "!docs.figma.com".to_string()];

        assert!(is_url_excluded("https://figma.com", &rules));
        assert!(is_url_excluded("https://app.figma.com", &rules));
        assert!(!is_url_excluded("https://docs.figma.com", &rules));
        assert!(!is_url_excluded("https://docs.figma.com/api", &rules));
    }

    #[test]
    fn test_path_matching() {
        let rules = vec![
            "github.com/*/edit/*".to_string(),
            "figma.com/design/*".to_string(),
        ];

        assert!(is_url_excluded(
            "https://github.com/mioclip/mioclip/edit/main",
            &rules
        ));
        assert!(!is_url_excluded(
            "https://github.com/mioclip/mioclip/issues",
            &rules
        ));
        assert!(!is_url_excluded(
            "https://github.com/mioclip/mioclip",
            &rules
        ));

        assert!(is_url_excluded("https://figma.com/design/xyz123", &rules));
        assert!(!is_url_excluded("https://figma.com/community", &rules));
    }

    #[test]
    fn test_browser_page_excluded() {
        let rules = vec![
            "*.github.com".to_string(),
            "!*docs.figma*".to_string(),
            "figma.com".to_string(),
        ];

        // 1. Matched via explicit URL
        assert!(is_browser_page_excluded(
            Some("https://github.com/mioclip/mioclip"),
            "mioclip repository",
            &rules
        ));

        // 2. Matched via browser window title fallback (e.g. when UIA URL is None)
        assert!(is_browser_page_excluded(
            None,
            "mioclip · GitHub - Google Chrome",
            &rules
        ));
        assert!(is_browser_page_excluded(
            None,
            "Build software better · GitHub - Microsoft Edge",
            &rules
        ));
        assert!(is_browser_page_excluded(
            None,
            "Design File – Figma - Google Chrome",
            &rules
        ));

        // 3. Whitelist exception in title
        assert!(!is_browser_page_excluded(
            None,
            "Design – docs.figma.com - Google Chrome",
            &rules
        ));

        // 4. Exact domain rule github.com matches title
        let github_rule = vec!["github.com".to_string()];
        assert!(is_browser_page_excluded(
            None,
            "mioclip/mioclip · GitHub - Google Chrome",
            &github_rule
        ));

        // 5. Unrelated page
        assert!(!is_browser_page_excluded(
            None,
            "Stack Overflow - Where Developers Learn",
            &rules
        ));
    }

    #[test]
    fn test_empty_and_whitespace_rules() {
        let rules = vec!["".to_string(), "   ".to_string(), "figma.com".to_string()];
        assert!(is_url_excluded("https://figma.com", &rules));
        assert!(!is_url_excluded("https://docs.figma.com", &rules));
    }

    #[test]
    fn test_case_insensitive_matching() {
        let rules = vec!["FiGmA.CoM".to_string()];
        assert!(is_url_excluded("https://figma.com", &rules));
        assert!(is_url_excluded("https://FIGMA.COM", &rules));
    }

    #[test]
    fn test_unicode_glob_matching() {
        assert!(glob_match("文*档", "文件夹文档"));
        assert!(glob_match("*.中文字体", "微软雅黑.中文字体"));
        assert!(!glob_match("文*档", "文档库图片"));
    }

    #[test]
    fn test_google_com_rule_does_not_block_gemini_or_chrome_tabs() {
        let rules = vec!["google.com".to_string()];

        // 1. Direct URL check
        assert!(is_url_excluded("https://google.com", &rules));
        assert!(is_url_excluded(
            "https://www.google.com/search?q=test",
            &rules
        ));
        assert!(!is_url_excluded("https://gemini.google.com", &rules));
        assert!(!is_url_excluded("https://mail.google.com", &rules));

        // 2. Browser Window Title fallback checks (when URL is None)
        // Gemini in Google Chrome has window title "Google Gemini - Google Chrome" or "Gemini - Google Chrome"
        // It must NOT be excluded by the "google.com" rule!
        assert!(!is_browser_page_excluded(
            None,
            "Google Gemini - Google Chrome",
            &rules
        ));
        assert!(!is_browser_page_excluded(
            None,
            "Gemini - Google Chrome",
            &rules
        ));
        assert!(!is_browser_page_excluded(
            None,
            "Google - 维基百科 - Google Chrome",
            &rules
        ));

        // Other websites opened in Google Chrome must NOT be excluded by "google.com"!
        assert!(!is_browser_page_excluded(
            None,
            "Bilibili 哔哩哔哩 - Google Chrome",
            &rules
        ));
        assert!(!is_browser_page_excluded(
            None,
            "Rust Programming - Google Chrome",
            &rules
        ));

        // Actual google.com search pages (homepage or results)
        assert!(is_browser_page_excluded(
            None,
            "Google - Google Chrome",
            &rules
        ));
        assert!(is_browser_page_excluded(
            None,
            "rust - Google 搜索 - Google Chrome",
            &rules
        ));
        assert!(is_browser_page_excluded(
            None,
            "rust - Google Search - Google Chrome",
            &rules
        ));
        assert!(is_browser_page_excluded(
            None,
            "google.com - Google Chrome",
            &rules
        ));

        // 3. If the user intentionally added wildcard "*.google.com", THEN subdomains are blocked
        let wildcard_rules = vec!["*.google.com".to_string()];
        assert!(is_url_excluded(
            "https://gemini.google.com",
            &wildcard_rules
        ));
        assert!(is_url_excluded("https://mail.google.com", &wildcard_rules));
    }

    #[test]
    fn test_dot_domain_and_whitelist_rules() {
        // 1. Leading dot style: `.google.com`
        let dot_rules = vec![".google.com".to_string()];
        assert!(is_url_excluded("https://google.com", &dot_rules));
        assert!(is_url_excluded("https://gemini.google.com", &dot_rules));

        // 2. Standard wildcard and whitelist exception: `*.google.com` + `!gemini.google.com`
        let combined_rules = vec!["*.google.com".to_string(), "!gemini.google.com".to_string()];
        assert!(is_url_excluded("https://google.com", &combined_rules));
        assert!(is_url_excluded("https://mail.google.com", &combined_rules));
        assert!(!is_url_excluded(
            "https://gemini.google.com",
            &combined_rules
        ));

        // 3. Block all subdomains, but unblock root google.com
        let block_sub_only = vec!["*.google.com".to_string(), "!google.com".to_string()];
        assert!(!is_url_excluded("https://google.com", &block_sub_only));
        assert!(!is_url_excluded("https://www.google.com", &block_sub_only));
        assert!(is_url_excluded(
            "https://gemini.google.com",
            &block_sub_only
        ));
        assert!(is_url_excluded("https://mail.google.com", &block_sub_only));
    }

    #[test]
    fn test_clean_browser_window_title_universal() {
        assert_eq!(
            clean_browser_window_title("Gemini - Google Chrome"),
            "Gemini"
        );
        assert_eq!(
            clean_browser_window_title("Gemini — Mozilla Firefox"),
            "Gemini"
        );
        assert_eq!(
            clean_browser_window_title("Gemini – Microsoft Edge"),
            "Gemini"
        );
        assert_eq!(
            clean_browser_window_title_with("My Workspace - Thorium", &["Thorium".into()]),
            "My Workspace"
        );
        assert_eq!(
            clean_browser_window_title("Project Page - CustomCorpBrowser"),
            "Project Page"
        );
        assert_eq!(
            clean_browser_window_title("Title - Section - Arc"),
            "Title - Section"
        );
        assert_eq!(
            clean_browser_window_title("Plain Title Without Separator"),
            "Plain Title Without Separator"
        );
    }

    #[test]
    fn test_github_blob_url_exclusion_with_wildcard_rule() {
        let rules = vec!["*.github.com".to_string()];
        let blob_url = "https://github.com/mioclip/mioclip-extensions/blob/main/SKILL.md";

        // Direct URL check
        assert!(is_url_excluded(blob_url, &rules));

        // Browser page with detected URL
        assert!(is_browser_page_excluded(
            Some(blob_url),
            "mioclip-extensions/SKILL.md at main · mioclip/mioclip-extensions - Google Chrome",
            &rules
        ));

        // Browser page with window title containing GitHub brand
        assert!(is_browser_page_excluded(
            None,
            "mioclip-extensions/SKILL.md at main · mioclip/mioclip-extensions · GitHub - Google Chrome",
            &rules
        ));
    }

    #[test]
    fn test_app_rule_modes() {
        let rules = vec![
            AppRule::pure_uia("excel.exe"),
            AppRule::disabled("photoshop.exe"),
            AppRule::aggressive("legacy_tool.exe"),
            AppRule::disabled("*game*"),
        ];

        assert_eq!(
            match_app_rule("EXCEL.EXE", &rules),
            Some(AppCaptureMode::PureUia)
        );
        assert_eq!(
            match_app_rule("excel", &rules),
            Some(AppCaptureMode::PureUia)
        );
        assert_eq!(
            match_app_rule("photoshop", &rules),
            Some(AppCaptureMode::Disabled)
        );
        assert_eq!(
            match_app_rule("my_3d_game_engine.exe", &rules),
            Some(AppCaptureMode::Disabled)
        );
        assert_eq!(
            match_app_rule("legacy_tool", &rules),
            Some(AppCaptureMode::Aggressive)
        );
        assert_eq!(match_app_rule("chrome.exe", &rules), None);

        // FromStr parsing and fallback
        assert_eq!(
            "disabled".parse::<AppCaptureMode>().unwrap(),
            AppCaptureMode::Disabled
        );
        assert_eq!(
            "pure_uia".parse::<AppCaptureMode>().unwrap(),
            AppCaptureMode::PureUia
        );
        assert_eq!(
            "aggressive".parse::<AppCaptureMode>().unwrap(),
            AppCaptureMode::Aggressive
        );
        assert_eq!(
            "unknown_or_typo".parse::<AppCaptureMode>().unwrap(),
            AppCaptureMode::PureUia
        );
        assert_eq!(AppCaptureMode::default(), AppCaptureMode::PureUia);
    }
}
