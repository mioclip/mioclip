//! Detecting and normalising the entities `requirements` can narrow text to.
//!
//! These carry the side effects that make PopClip's matching model work:
//! selecting `go to apple.com` with the `url` requirement hands the action
//! `https://apple.com`, not the original sentence.

use std::sync::LazyLock;

use fancy_regex::Regex;

/// Candidate token pattern for extracting potential URLs, including generic custom schemes (e.g. `myapp://`, `vscode://`, `obsidian://`).
static CANDIDATE_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b[a-z][a-z0-9+.-]{1,31}://[^\s<>\x22\x27\x60]+|\b(?:magnet:\?|mailto:)[^\s<>\x22\x27\x60]+|\b(?:www\.)[^\s<>\x22\x27\x60]+|\blocalhost(?::\d{1,5})?(?:[/?#][^\s<>\x22\x27\x60]*)?|(?:\b[a-z0-9](?:[a-z0-9\-]*[a-z0-9])?\.)+[a-z0-9\-]+(?::\d{1,5})?(?:/[^\s<>\x22\x27\x60]*)?",
    )
    .expect("URL candidate pattern is valid")
});

/// Pragmatic email shape. Not RFC 5322 — that grammar admits addresses no one
/// writes and would match far more of a sentence than intended.
static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[a-z0-9._%+\-]+@[a-z0-9.\-]+\.[a-z]{2,}\b").expect("email pattern is valid")
});

/// Trims surrounding punctuation from candidate URLs in prose.
fn clean_url_candidate(s: &str) -> &str {
    let trimmed = s
        .trim()
        .trim_matches(['"', '\'', '<', '>', '`', '“', '”', '‘', '’']);
    let mut end = trimmed.len();
    let bytes = trimmed.as_bytes();

    while end > 0 {
        let b = bytes[end - 1];
        if matches!(
            b,
            b'.' | b',' | b';' | b':' | b'!' | b'?' | b')' | b']' | b'}' | b'>' | b'"' | b'\''
        ) {
            // If it's a closing paren, check if the string contains a matching '('
            if b == b')' && trimmed[..end - 1].contains('(') {
                break;
            }
            end -= 1;
        } else {
            break;
        }
    }

    &trimmed[..end]
}

fn is_valid_scheme(s: &str) -> bool {
    if s.is_empty() || s.len() > 32 {
        return false;
    }
    let bytes = s.as_bytes();
    if !bytes[0].is_ascii_alphabetic() {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'+' || b == b'.' || b == b'-')
}

fn is_valid_domain_label(l: &str) -> bool {
    if l.is_empty() || l.len() > 63 {
        return false;
    }
    let bytes = l.as_bytes();
    if bytes[0] == b'-' || bytes[bytes.len() - 1] == b'-' {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'-')
}

fn is_valid_ipv4_url(s: &str) -> bool {
    let host = s.split(['/', '?', '#', ':']).next().unwrap_or("");
    let octets: Vec<&str> = host.split('.').collect();
    if octets.len() != 4 {
        return false;
    }
    octets.iter().all(|o| o.parse::<u8>().is_ok())
}

/// Precise check on whether a candidate string is a genuine URL (including custom App URL Schemes).
pub fn is_valid_url(raw: &str) -> bool {
    let s = clean_url_candidate(raw);
    if s.is_empty() {
        return false;
    }

    let lower = s.to_ascii_lowercase();

    // 1. Generic URL Schemes: <scheme>://... (e.g. https://, myapp://, vscode://, obsidian://)
    if let Some(colon_slash) = lower.find("://") {
        let scheme = &lower[..colon_slash];
        if is_valid_scheme(scheme) {
            let after_scheme = &lower[colon_slash + 3..];
            return !after_scheme.trim().is_empty();
        }
    }

    // Schemes without '://'
    if lower.starts_with("magnet:?") || lower.starts_with("mailto:") {
        return true;
    }

    // 2. Localhost
    if lower.split(['/', ':', '?', '#']).next().unwrap_or("") == "localhost" {
        return true;
    }

    // 3. IPv4 address (e.g. 127.0.0.1:8000 or 192.168.1.1/admin)
    if is_valid_ipv4_url(&lower) {
        return true;
    }

    // 4. www. prefix
    if lower.starts_with("www.") {
        let host = lower.split(['/', '?', '#', ':']).next().unwrap_or("");
        let labels: Vec<&str> = host.split('.').collect();
        if labels.len() >= 3 && labels.iter().all(|l| is_valid_domain_label(l)) {
            return true;
        }
    }

    // 5. Bare domain: <host>[/<path>]
    let (host, has_path) = match s.find(['/', '?', '#']) {
        Some(idx) => (&s[..idx], idx < s.len() - 1),
        None => (s, false),
    };

    let host_clean = host.split(':').next().unwrap_or(host);
    let labels: Vec<&str> = host_clean.split('.').collect();
    if labels.len() < 2 {
        return false;
    }

    // Check all labels
    if !labels.iter().all(|l| is_valid_domain_label(l)) {
        return false;
    }

    // Check TLD (O(log N) binary search over 1400+ IANA root zone TLDs)
    let tld = labels.last().unwrap().to_ascii_lowercase();
    if !crate::tld::is_iana_tld(&tld) {
        return false;
    }

    // Check if TLD is a known file extension or code identifier (O(log N))
    if crate::tld::is_file_or_code_extension(&tld) && !has_path {
        // Without an explicit path, bare `file.rs` or `user.name` is rejected
        return false;
    }

    true
}

/// All web URLs in the text, in order.
pub fn find_urls(text: &str) -> Vec<&str> {
    CANDIDATE_REGEX
        .find_iter(text)
        .filter_map(|m| m.ok())
        .map(|m| clean_url_candidate(m.as_str()))
        .filter(|&c| is_valid_url(c))
        .collect()
}

/// All email addresses in the text, in order.
pub fn find_emails(text: &str) -> Vec<&str> {
    EMAIL
        .find_iter(text)
        .filter_map(|m| m.ok())
        .map(|m| m.as_str())
        .collect()
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// Checks whether the target already has an explicit scheme (e.g. `https://`, `mailto:`, `tel:`, `vscode://`)
/// or represents a local/UNC path (e.g. `C:\...`, `C:/...`, `\\server\share`, `/Users/...`).
pub(crate) fn has_scheme_or_path(target: &str) -> bool {
    if target.starts_with('/') || target.starts_with('\\') || target.starts_with("//") {
        return true;
    }

    // Windows drive letters: "C:\", "C:/", or "C:"
    let bytes = target.as_bytes();
    if bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || matches!(bytes[2], b'\\' | b'/'))
    {
        return true;
    }

    // Hierarchical schemes (e.g. https://, vscode://, myapp://)
    if let Some(pos) = target.find("://") {
        let scheme = &target[..pos];
        if is_valid_scheme(scheme) {
            return true;
        }
    }

    // Common non-hierarchical schemes
    starts_with_ci(target, "mailto:")
        || starts_with_ci(target, "magnet:")
        || starts_with_ci(target, "tel:")
        || starts_with_ci(target, "urn:")
        || starts_with_ci(target, "geo:")
}

/// Give a pre-validated URL an explicit scheme if missing.
///
/// Fast path for requirement checks where `is_valid_url` has already been run.
pub fn normalize_validated_url(url: &str) -> String {
    let trimmed = url.trim();
    debug_assert!(is_valid_url(trimmed), "caller must pre-validate: {url:?}");
    if has_scheme_or_path(trimmed) {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

/// Normalize an arbitrary target string for launching via system shell:
/// - If it already has a scheme, UNC path, or drive path, leaves it untouched.
/// - If it contains whitespace, leaves it untouched.
/// - If it is a valid web/local URL (e.g. `github.com`, `localhost:8080`, `127.0.0.1:3000`), prepends `https://`.
/// - Otherwise leaves it untouched for the shell to handle (e.g. `readme.md`, `notepad.exe`).
pub fn normalize_url(target: &str) -> String {
    let trimmed = target.trim();
    if has_scheme_or_path(trimmed) || trimmed.contains(char::is_whitespace) {
        return trimmed.to_string();
    }
    if is_valid_url(trimmed) {
        return format!("https://{trimmed}");
    }
    trimmed.to_string()
}

/// Whether the whole text is one URL and nothing else.
pub fn is_only_url(text: &str) -> bool {
    let cleaned = clean_url_candidate(text);
    if cleaned.is_empty() {
        return false;
    }
    is_valid_url(cleaned) && text.trim().len() == cleaned.len()
}

/// Expand a path the way a shell would, without touching the filesystem.
///
/// Handles `%VAR%`, `${VAR}`, `$VAR`, and a leading `~` — plus `.`/`..` segments.
/// Purely lexical, so it is testable and gives the same answer for paths that do not exist.
pub fn expand_path(raw: &str) -> String {
    let trimmed = raw.trim_matches('"');

    let expanded_pct = expand_env_vars(trimmed);
    let mut expanded = expand_dollar_vars(&expanded_pct);

    if expanded == "~" || expanded.starts_with("~/") || expanded.starts_with("~\\") {
        #[cfg(windows)]
        let home = std::env::var("USERPROFILE")
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var("HOME").ok().filter(|v| !v.is_empty()));
        #[cfg(not(windows))]
        let home = std::env::var("HOME")
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var("USERPROFILE").ok().filter(|v| !v.is_empty()));
        if let Some(home) = home {
            let rest = expanded[1..].trim_start_matches(['/', '\\']);
            expanded = if rest.is_empty() {
                home
            } else {
                format!("{home}{}{rest}", std::path::MAIN_SEPARATOR)
            };
        }
    }

    collapse_dot_segments(&expanded)
}

fn is_valid_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Replace `${NAME}` and `$NAME` with the environment variable's value.
/// Undefined placeholders are preserved verbatim.
fn expand_dollar_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'{' {
                if let Some(rel_end) = input[i + 2..].find('}') {
                    let var_name = &input[i + 2..i + 2 + rel_end];
                    if is_valid_var_name(var_name)
                        && let Ok(val) = std::env::var(var_name)
                        && !val.is_empty()
                    {
                        out.push_str(&val);
                        i += 2 + rel_end + 1;
                        continue;
                    }
                }
            } else if bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_' {
                let start = i + 1;
                let mut end = start + 1;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                {
                    end += 1;
                }
                let var_name = &input[start..end];
                if let Ok(val) = std::env::var(var_name)
                    && !val.is_empty()
                {
                    out.push_str(&val);
                    i = end;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Replace `%NAME%` with the environment variable's value.
///
/// An undefined variable is left verbatim rather than blanked: turning
/// `%TYPO%\file` into `\file` would silently point at the drive root.
fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(value) if !name.is_empty() => out.push_str(&value),
                    _ => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                return out;
            }
        }
    }

    out.push_str(rest);
    out
}

/// Resolve `.` and `..` segments lexically, preserving the path's prefix.
fn collapse_dot_segments(path: &str) -> String {
    let sep = if path.contains('\\') { '\\' } else { '/' };

    // UNC and drive prefixes must survive intact; only the part after them is
    // subject to `..` collapsing.
    let (prefix, body) = if let Some(rest) = path.strip_prefix(r"\\") {
        (r"\\", rest)
    } else if path.len() >= 2 && path.as_bytes()[1] == b':' {
        path.split_at(2)
    } else {
        ("", path)
    };

    let leading_sep = body.starts_with(['/', '\\']);
    let mut parts: Vec<&str> = Vec::new();
    for segment in body.split(['/', '\\']) {
        match segment {
            "" | "." => continue,
            ".." => {
                // A `..` that would escape the prefix is dropped, matching how
                // the filesystem treats `C:\..`.
                if parts.pop().is_none() && prefix.is_empty() && !leading_sep {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }

    let sep_str = sep.to_string();
    let joined = parts.join(&sep_str);

    // The separator is reinstated only where the original body had one. A UNC
    // prefix already carries its own, and `C:relative\path` legitimately has
    // none — adding one there would silently change which directory it means.
    match (prefix, leading_sep) {
        ("", false) => joined,
        ("", true) => format!("{sep_str}{joined}"),
        (p, false) => format!("{p}{joined}"),
        (p, true) => format!("{p}{sep_str}{joined}"),
    }
}

fn is_candidate_path(expanded: &str) -> bool {
    if expanded.is_empty()
        || expanded.len() > 1024
        || expanded.contains(['\r', '\n', '\0'])
        || expanded.contains("://")
    {
        return false;
    }

    #[cfg(windows)]
    {
        if expanded.contains(['<', '>', '"', '|', '?', '*']) {
            return false;
        }
        let bytes = expanded.as_bytes();
        let has_drive_prefix =
            bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
        if let Some(colon_pos) = expanded.find(':')
            && (!has_drive_prefix || colon_pos != 1 || expanded[2..].contains(':'))
        {
            return false;
        }
        expanded.contains('\\') || expanded.contains('/') || has_drive_prefix
    }

    #[cfg(not(windows))]
    {
        expanded.contains('/')
    }
}

/// Whether the text names a file or directory that exists right now.
///
/// Existence is part of the requirement, not a nicety: PopClip's `path`
/// requirement is documented as "must exist on the local file system", which is
/// what stops every sentence containing a backslash from looking like a path.
pub fn path_exists(expanded: &str) -> bool {
    is_candidate_path(expanded) && std::path::Path::new(expanded).exists()
}

/// Whether the expanded path names an existing regular file.
pub fn path_is_file(expanded: &str) -> bool {
    is_candidate_path(expanded) && std::path::Path::new(expanded).is_file()
}

/// Whether the expanded path names an existing directory.
pub fn path_is_dir(expanded: &str) -> bool {
    is_candidate_path(expanded) && std::path::Path::new(expanded).is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_bare_hosts_in_prose() {
        assert_eq!(find_urls("go to apple.com"), vec!["apple.com"]);
        assert_eq!(find_urls("visit unifan.top today"), vec!["unifan.top"]);
        assert_eq!(
            find_urls("tools: deepseek.ai and cursor.com"),
            vec!["deepseek.ai", "cursor.com"]
        );
        assert_eq!(
            find_urls("site at https://unifan.top/about"),
            vec!["https://unifan.top/about"]
        );
    }

    #[test]
    fn finds_full_urls_with_paths_and_queries() {
        assert_eq!(
            find_urls("see https://example.com/a/b?c=d#e for details"),
            vec!["https://example.com/a/b?c=d#e"]
        );
    }

    #[test]
    fn finds_custom_app_url_schemes() {
        assert_eq!(
            find_urls("Open vscode://vscode.git/clone?url=https://github.com/mioclip/mioclip now"),
            vec!["vscode://vscode.git/clone?url=https://github.com/mioclip/mioclip"]
        );
        assert_eq!(
            find_urls("Link: obsidian://open?vault=work&file=todo"),
            vec!["obsidian://open?vault=work&file=todo"]
        );
        assert_eq!(
            find_urls("Check myapp://open?item=123 for detail"),
            vec!["myapp://open?item=123"]
        );
        assert_eq!(
            find_urls("Install with mioclip://install-extension?url=http://example.com"),
            vec!["mioclip://install-extension?url=http://example.com"]
        );
        assert_eq!(
            find_urls("Game: steam://rungameid/730"),
            vec!["steam://rungameid/730"]
        );
    }

    #[test]
    fn normalizes_custom_schemes_properly() {
        assert_eq!(normalize_url("myapp://open?item=1"), "myapp://open?item=1");
        assert_eq!(
            normalize_url("vscode://file/c:/foo"),
            "vscode://file/c:/foo"
        );
        assert_eq!(normalize_url("apple.com"), "https://apple.com");
    }

    #[test]
    fn finds_several_urls() {
        assert_eq!(
            find_urls("apple.com and https://rust-lang.org"),
            vec!["apple.com", "https://rust-lang.org"]
        );
        assert_eq!(
            find_urls("test on localhost:8080/api and localhost?page=1#home"),
            vec!["localhost:8080/api", "localhost?page=1#home"]
        );
    }

    #[test]
    fn ignores_sentence_punctuation() {
        assert!(find_urls("e.g. this is a sentence.").is_empty());
        assert!(find_urls("no urls here at all").is_empty());
        assert!(find_urls("i.e. another example").is_empty());
    }

    #[test]
    fn filters_out_code_files_and_identifiers() {
        assert!(find_urls("Look at main.rs and index.html").is_empty());
        assert!(find_urls("Run npm install in Node.js project").is_empty());
        assert!(find_urls("In user.name please type something").is_empty());
        assert!(find_urls("let x = item.length;").is_empty());
        assert!(find_urls("console.log(response.data);").is_empty());
        assert!(find_urls("version 1.2.3 released").is_empty());
        assert!(find_urls("foo.bar is a placeholder").is_empty());
    }

    #[test]
    fn accepts_explicit_schemes_even_for_code_extensions() {
        assert_eq!(find_urls("https://main.rs"), vec!["https://main.rs"]);
        assert_eq!(find_urls("https://vuejs.org"), vec!["https://vuejs.org"]);
        assert_eq!(find_urls("rust.rs/doc"), vec!["rust.rs/doc"]);
    }

    #[test]
    fn accepts_a_port() {
        assert_eq!(
            find_urls("http://localhost.dev:8080/x"),
            vec!["http://localhost.dev:8080/x"]
        );
        assert_eq!(
            find_urls("http://localhost:3000"),
            vec!["http://localhost:3000"]
        );
    }

    #[test]
    fn adds_https_to_a_bare_host() {
        assert_eq!(normalize_url("apple.com"), "https://apple.com");
    }

    #[test]
    fn leaves_an_existing_scheme_alone() {
        assert_eq!(normalize_url("http://a.com"), "http://a.com");
        assert_eq!(normalize_url("HTTPS://a.com"), "HTTPS://a.com");
    }

    #[test]
    fn recognises_text_that_is_only_a_url() {
        assert!(is_only_url("https://apple.com"));
        assert!(is_only_url("  apple.com  "));
        assert!(is_only_url("www.baidu.com"));
        assert!(is_only_url("unifan.top"));
        assert!(is_only_url("rust-lang.org/learn"));
        assert!(is_only_url("vscode://file/path"));
        assert!(is_only_url("myapp://test"));
        assert!(!is_only_url("main.rs"));
        assert!(!is_only_url("Node.js"));
        assert!(!is_only_url("user.name"));
        assert!(!is_only_url("go to apple.com"));
        assert!(!is_only_url("apple.com and more"));
        assert!(!is_only_url(""));
    }

    #[test]
    fn finds_emails() {
        assert_eq!(
            find_emails("write to a.b@example.com now"),
            vec!["a.b@example.com"]
        );
        assert_eq!(find_emails("x@y.co, z@w.org"), vec!["x@y.co", "z@w.org"]);
        assert!(find_emails("no address here").is_empty());
    }

    #[test]
    fn collapses_dot_segments_keeping_the_drive() {
        assert_eq!(expand_path(r"C:\a\b\..\c"), r"C:\a\c");
        assert_eq!(expand_path(r"C:\a\.\b"), r"C:\a\b");
    }

    #[test]
    fn keeps_unc_prefix() {
        assert_eq!(expand_path(r"\\server\share\a\..\b"), r"\\server\share\b");
    }

    /// `C:\..` has nowhere to go up to, and the filesystem treats it as the
    /// root rather than an error.
    #[test]
    fn dot_dot_cannot_escape_the_drive() {
        assert_eq!(expand_path(r"C:\..\..\x"), r"C:\x");
    }

    /// A drive-relative path means "the current directory on that drive",
    /// which is not the same place as the drive root.
    #[test]
    fn drive_relative_paths_keep_their_shape() {
        assert_eq!(expand_path(r"C:a "), r"C:a ");
    }

    #[test]
    fn collapsing_to_nothing_leaves_the_drive_root() {
        assert_eq!(expand_path(r"C:\.."), r"C:\");
    }

    #[test]
    fn strips_surrounding_quotes() {
        assert_eq!(expand_path("\"C:\\a\\b\""), r"C:\a\b");
    }

    #[test]
    fn expands_a_defined_env_var() {
        // SAFETY: single-threaded test process; no other thread reads the env.
        unsafe { std::env::set_var("MIOCLIP_TEST_DIR", r"C:\testroot") };
        assert_eq!(
            expand_path(r"%MIOCLIP_TEST_DIR%\file.txt"),
            r"C:\testroot\file.txt"
        );
    }

    /// Blanking an unknown variable would turn `%TYPO%\file` into `\file`,
    /// which points at the drive root — worse than leaving it unresolved.
    #[test]
    fn leaves_an_unknown_env_var_verbatim() {
        assert_eq!(
            expand_path(r"%MIOCLIP_NOT_SET_ANYWHERE%\file"),
            r"%MIOCLIP_NOT_SET_ANYWHERE%\file"
        );
    }

    #[test]
    fn unpaired_percent_is_not_an_expansion() {
        assert_eq!(expand_path(r"50%\off"), r"50%\off");
    }

    #[test]
    fn existence_check_is_real() {
        let temp = std::env::temp_dir();
        assert!(path_exists(temp.to_str().unwrap()));
        assert!(path_is_dir(temp.to_str().unwrap()));
        assert!(!path_is_file(temp.to_str().unwrap()));
        assert!(!path_exists(r"C:\this\does\not\exist\anywhere\at\all"));
        assert!(!path_exists(""));
        assert!(!path_exists("line1\nline2"));
    }

    #[test]
    fn expands_tilde_cross_platform_only_for_home_prefix() {
        let home = std::env::var("USERPROFILE")
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var("HOME").ok().filter(|v| !v.is_empty()))
            .expect("USERPROFILE or HOME should be set");
        assert_eq!(expand_path("~"), home);
        let expected_sub = format!("{home}{0}.agents{0}skills", std::path::MAIN_SEPARATOR);
        assert_eq!(
            expand_path("~/.agents/skills").replace('/', std::path::MAIN_SEPARATOR_STR),
            expected_sub
        );
        assert_eq!(expand_path("~foo/bar"), "~foo/bar");
    }

    #[test]
    fn path_is_file_distinguishes_files_and_dirs() {
        let dir = std::env::temp_dir().join(format!("mioclip_detect_file_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("sample.txt");
        std::fs::write(&file, b"ok").unwrap();
        assert!(path_is_file(file.to_str().unwrap()));
        assert!(!path_is_dir(file.to_str().unwrap()));
        assert!(path_is_dir(dir.to_str().unwrap()));
        assert!(!path_is_file(dir.to_str().unwrap()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_normalize_url_variations() {
        assert_eq!(normalize_url("https://github.com"), "https://github.com");
        assert_eq!(normalize_url("http://example.com"), "http://example.com");
        assert_eq!(normalize_url("github.com"), "https://github.com");
        assert_eq!(normalize_url("www.baidu.com"), "https://www.baidu.com");
        assert_eq!(normalize_url("localhost:8080"), "https://localhost:8080");
        assert_eq!(
            normalize_url("127.0.0.1:3000/api"),
            "https://127.0.0.1:3000/api"
        );
        assert_eq!(normalize_url("tel:+123.456"), "tel:+123.456");
        assert_eq!(
            normalize_url("mailto:user@domain.com"),
            "mailto:user@domain.com"
        );
        assert_eq!(
            normalize_url("vscode://file/c:/foo"),
            "vscode://file/c:/foo"
        );
        assert_eq!(
            normalize_url("obsidian://open?vault=work"),
            "obsidian://open?vault=work"
        );

        // Windows local, UNC, and POSIX absolute paths
        assert_eq!(normalize_url(r"C:\Users\a\b.txt"), r"C:\Users\a\b.txt");
        assert_eq!(normalize_url("C:/Users/a/b.txt"), "C:/Users/a/b.txt");
        assert_eq!(
            normalize_url(r"\\server\share\doc.pdf"),
            r"\\server\share\doc.pdf"
        );
        assert_eq!(
            normalize_url("/Users/demo/site.com/file.html"),
            "/Users/demo/site.com/file.html"
        );
        assert_eq!(normalize_url("/tmp/preview.html"), "/tmp/preview.html");

        // Plain words or non-URLs
        assert_eq!(normalize_url("readme.md"), "readme.md");
        assert_eq!(normalize_url("notepad.exe"), "notepad.exe");
        assert_eq!(normalize_url("e.g. foo.bar"), "e.g. foo.bar");
        assert_eq!(normalize_url("  "), "");
    }

    #[test]
    fn normalize_does_not_split_multibyte_characters() {
        assert_eq!(normalize_url("中文中文"), "中文中文");
        assert_eq!(normalize_url("😀😀"), "😀😀");
        assert_eq!(normalize_validated_url("a.co/中文"), "https://a.co/中文");
        assert_eq!(normalize_validated_url("x.io/中文"), "https://x.io/中文");
        assert_eq!(normalize_validated_url("t.cn/文章"), "https://t.cn/文章");
    }

    #[test]
    fn test_normalize_validated_url_basics() {
        assert_eq!(normalize_validated_url("github.com"), "https://github.com");
        assert_eq!(
            normalize_validated_url("https://github.com"),
            "https://github.com"
        );
        assert_eq!(normalize_validated_url("http://a.com"), "http://a.com");
        assert_eq!(
            normalize_validated_url("localhost:8080"),
            "https://localhost:8080"
        );
        assert_eq!(normalize_validated_url("vscode://clone"), "vscode://clone");
    }

    #[test]
    fn expand_path_supports_posix_and_windows_env_vars() {
        let var = format!("MIOCLIP_EXT_TEST_VAR_{}", std::process::id());
        // SAFETY: unique process-scoped test env var.
        unsafe { std::env::set_var(&var, "/opt/demo") };
        assert_eq!(expand_path(&format!("${var}/sub")), "/opt/demo/sub");
        assert_eq!(expand_path(&format!("${{{var}}}/sub")), "/opt/demo/sub");
        assert_eq!(expand_path(&format!("%{var}%/sub")), "/opt/demo/sub");
        assert_eq!(
            expand_path("$MIOCLIP_NO_SUCH_VAR_123/file"),
            "$MIOCLIP_NO_SUCH_VAR_123/file"
        );
        unsafe { std::env::remove_var(&var) };
    }

    #[test]
    fn is_candidate_path_filters_obvious_non_paths() {
        assert!(!is_candidate_path(""));
        assert!(!is_candidate_path("plain prose text"));
        assert!(!is_candidate_path("2026-12-26T10:35:25Z DEBUG foo"));
        assert!(!is_candidate_path("https://example.com/a/b"));
        assert!(!is_candidate_path("line1\nline2"));
        assert!(!is_candidate_path("bad\0path"));
        assert!(!is_candidate_path(&"a/".repeat(600)));

        #[cfg(windows)]
        {
            assert!(is_candidate_path(r"C:\Users\demo\file.txt"));
            assert!(is_candidate_path(r"\\server\share\doc.txt"));
            assert!(is_candidate_path("relative/sub/file.rs"));
            assert!(is_candidate_path("C:"));
            assert!(!is_candidate_path(r"C:\bad<name>.txt"));
            assert!(!is_candidate_path(r"C:\bad:stream"));
        }
        #[cfg(not(windows))]
        {
            assert!(is_candidate_path("/usr/local/bin"));
            assert!(is_candidate_path("relative/sub/file.rs"));
        }
    }
}
