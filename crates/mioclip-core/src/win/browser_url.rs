use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use windows::Win32::Foundation::HWND;

use super::{root_window_class_name, window_class_name, window_title};

/// Checks whether `hwnd` / `process_name` looks like a web browser via generic engine classes or suffix.
pub fn is_browser_window(hwnd: HWND, process_name: &str) -> bool {
    let p = process_name.to_ascii_lowercase();
    let stem = p.strip_suffix(".exe").unwrap_or(&p);
    if stem.ends_with("browser") {
        return true;
    }
    let check_class = |c: &str| c.starts_with("chrome_widgetwin_") || c == "mozillawindowclass";
    window_class_name(hwnd).is_some_and(|c| check_class(&c))
        || root_window_class_name(hwnd).is_some_and(|c| check_class(&c))
}

const BROWSER_URL_CACHE_MAX_SIZE: usize = 16;
const BROWSER_URL_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(10);

struct BrowserUrlCacheEntry {
    url: Option<String>,
    window_title: String,
    timestamp: std::time::Instant,
}

static BROWSER_URL_CACHE: LazyLock<Mutex<HashMap<isize, BrowserUrlCacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Tries to read the active address bar URL from a browser window via UI Automation.
pub fn active_browser_url(hwnd: HWND, process_name: &str) -> Option<String> {
    active_browser_url_with(hwnd, process_name, &[], false)
}

/// Queries the active browser URL, using optional rule-supplied `address_bar_ids`.
#[allow(clippy::collapsible_if)]
pub fn active_browser_url_with(
    hwnd: HWND,
    process_name: &str,
    address_bar_ids: &[String],
    skip_browser_gate: bool,
) -> Option<String> {
    let root_hwnd = unsafe {
        let ancestor = windows::Win32::UI::WindowsAndMessaging::GetAncestor(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
        );
        if ancestor.0.is_null() { hwnd } else { ancestor }
    };

    if !skip_browser_gate && !is_browser_window(root_hwnd, process_name) {
        return None;
    }

    let hwnd_key = root_hwnd.0 as isize;
    let query_start = std::time::Instant::now();
    let current_title = window_title(root_hwnd);

    // 1. Check per-window title + TTL cache (0ms instant return if page title hasn't changed)
    {
        let cache = BROWSER_URL_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cache.get(&hwnd_key) {
            if entry.window_title == current_title
                && query_start.duration_since(entry.timestamp) < BROWSER_URL_CACHE_TTL
            {
                return entry.url.clone();
            }
        }
    }

    // 2. Query via UIA
    let url = active_browser_url_uncached(root_hwnd, address_bar_ids);

    // 3. Store in cache (guarded against concurrent older writes) & keep bounded to MAX_SIZE
    {
        let mut cache = BROWSER_URL_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let should_insert = match cache.get(&hwnd_key) {
            Some(existing) => existing.timestamp <= query_start,
            None => true,
        };
        if should_insert {
            cache.insert(
                hwnd_key,
                BrowserUrlCacheEntry {
                    url: url.clone(),
                    window_title: current_title,
                    timestamp: query_start,
                },
            );
        }

        if cache.len() > BROWSER_URL_CACHE_MAX_SIZE {
            if let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, e)| e.timestamp)
                .map(|(&k, _)| k)
            {
                cache.remove(&oldest_key);
            }
        }
    }
    url
}

/// Queries the active URL from the browser's address bar via UI Automation.
///
/// Employs a multi-stage search strategy:
/// 1. Awakens dormant Chromium accessibility providers via `AccessibleObjectFromWindow`.
/// 2. FastPath 0: Searches only within top-level `ToolBar` controls (bypassing full document DOM in < 1ms).
/// 3. FastPath 1: Uses targeted browser AutomationIds (`addressEditBox`, `urlbar-input`, `view_1020`).
/// 4. FastPath 2: Uses standard localized name lookups (e.g. "Address and search bar", "地址和搜索栏").
/// 5. Path 3: Checks the currently focused element.
fn active_browser_url_uncached(root_hwnd: HWND, address_bar_ids: &[String]) -> Option<String> {
    // Wake up Chromium accessibility provider if dormant
    use windows::core::Interface;
    let mut _acc: Option<windows::Win32::UI::Accessibility::IAccessible> = None;
    const OBJID_CLIENT: u32 = 0xFFFFFFFC; // -4i32 as u32
    let _ = unsafe {
        windows::Win32::UI::Accessibility::AccessibleObjectFromWindow(
            root_hwnd,
            OBJID_CLIENT,
            &windows::Win32::UI::Accessibility::IAccessible::IID,
            &mut _acc as *mut _ as *mut _,
        )
    };

    let uia = match uiautomation::UIAutomation::new()
        .or_else(|_| uiautomation::UIAutomation::new_direct())
    {
        Ok(u) => u,
        Err(e) => {
            tracing::debug!(error = ?e, "active_browser_url_uncached: UIAutomation init failed");
            return None;
        }
    };

    let root = match uia
        .element_from_handle(uiautomation::types::Handle::from(root_hwnd.0 as isize))
    {
        Ok(r) => r,
        Err(e) => {
            tracing::debug!(error = ?e, "active_browser_url_uncached: element_from_handle failed");
            return None;
        }
    };

    fn clean_url_candidate(val: &str) -> Option<String> {
        let v = val
            .trim()
            .trim_matches(['"', '\'', '<', '>', '(', ')', '[', ']', '`']);
        if v.is_empty() {
            return None;
        }
        if let Some((scheme, _)) = v.split_once(':')
            && matches!(
                scheme,
                "http" | "https" | "file" | "about" | "chrome" | "edge" | "brave"
            )
        {
            return Some(v.to_string());
        }
        let host_part = v.split(['/', ':', '?', '#']).next().unwrap_or(v);
        if matches!(host_part, "localhost" | "127.0.0.1") {
            return Some(format!("http://{v}"));
        }
        // Validate domain format with IANA TLD & File extension disambiguation
        if host_part.contains('.')
            && !v.contains(' ')
            && !host_part.chars().all(|c| c.is_ascii_digit() || c == '.')
            && host_part.chars().any(|c| c.is_ascii_alphabetic())
        {
            let labels: Vec<&str> = host_part.split('.').collect();
            if let Some(&last_label) = labels.last() {
                let tld = last_label.to_ascii_lowercase();
                if crate::tld::is_iana_tld(&tld) {
                    let has_path = v.contains('/') || v.contains('?') || v.contains('#');
                    if !crate::tld::is_file_or_code_extension(&tld) || has_path {
                        return Some(format!("https://{v}"));
                    }
                }
            }
        }
        None
    }

    fn extract_url_from_text(text: &str) -> Option<String> {
        let trimmed = text.trim();
        if let Some(url) = clean_url_candidate(trimmed) {
            return Some(url);
        }
        for part in trimmed.split_whitespace() {
            if let Some(url) = clean_url_candidate(part) {
                return Some(url);
            }
        }
        None
    }

    fn is_address_bar_element(ele: &uiautomation::UIElement) -> bool {
        if let Ok(id) = ele.get_automation_id() {
            let id_lower = id.to_ascii_lowercase();
            match id_lower.as_str() {
                "addresseditbox" | "urlbar-input" | "view_1020" => return true,
                s if s.contains("omnibox") || s.contains("address") || s.contains("urlbar") => {
                    return true;
                }
                _ => {}
            }
        }
        if let Ok(name) = ele.get_name() {
            let name_lower = name.to_ascii_lowercase();
            if name_lower.contains("address and search")
                || name_lower.contains("地址和搜索")
                || name_lower.contains("地址与搜索")
                || name_lower.contains("地址栏")
                || name_lower.contains("search or enter address")
                || name_lower.contains("输入网址")
                || name_lower.contains("address bar")
            {
                return true;
            }
        }
        false
    }

    fn extract_url_from_element(ele: &uiautomation::UIElement) -> Option<String> {
        // 1. Check Value properties (where address bar URLs are stored)
        if let Ok(url_variant) = ele.get_property_value(uiautomation::types::UIProperty::ValueValue)
            && let Ok(url) = url_variant.get_string()
            && let Some(clean) = extract_url_from_text(&url)
        {
            return Some(clean);
        }
        if let Ok(val_pattern) = ele.get_pattern::<uiautomation::patterns::UIValuePattern>()
            && let Ok(val) = val_pattern.get_value()
            && let Some(clean) = extract_url_from_text(&val)
        {
            return Some(clean);
        }
        if let Ok(legacy) = ele.get_pattern::<uiautomation::patterns::UILegacyIAccessiblePattern>()
            && let Ok(val) = legacy.get_value()
            && let Some(clean) = extract_url_from_text(&val)
        {
            return Some(clean);
        }
        if let Ok(url_variant) =
            ele.get_property_value(uiautomation::types::UIProperty::LegacyIAccessibleValue)
            && let Ok(url) = url_variant.get_string()
            && let Some(clean) = extract_url_from_text(&url)
        {
            return Some(clean);
        }

        // 2. Only check Name/HelpText if the element is explicitly identified as an Address Bar
        if is_address_bar_element(ele) {
            if let Ok(name) = ele.get_name()
                && let Some(clean) = extract_url_from_text(&name)
            {
                return Some(clean);
            }
            if let Ok(url_variant) =
                ele.get_property_value(uiautomation::types::UIProperty::HelpText)
                && let Ok(url) = url_variant.get_string()
                && let Some(clean) = extract_url_from_text(&url)
            {
                return Some(clean);
            }
        }

        None
    }

    // Fast path 0: Search within Top-Level ToolBar / Controls (Bypasses the entire Web Document DOM in < 1ms!)
    if let Ok(tb_cond) = uia.create_property_condition(
        uiautomation::types::UIProperty::ControlType,
        (uiautomation::types::ControlType::ToolBar as i32).into(),
        None,
    ) {
        let toolbars_res = root
            .find_all(uiautomation::types::TreeScope::Children, &tb_cond)
            .and_then(|tbs| {
                if tbs.is_empty() {
                    root.find_all(uiautomation::types::TreeScope::Descendants, &tb_cond)
                } else {
                    Ok(tbs)
                }
            });

        if let Ok(toolbars) = toolbars_res
            && let Ok(edit_cond) = uia.create_property_condition(
                uiautomation::types::UIProperty::ControlType,
                (uiautomation::types::ControlType::Edit as i32).into(),
                None,
            )
        {
            let mut candidate_url = None;
            for tb in &toolbars {
                if let Ok(edits) =
                    tb.find_all(uiautomation::types::TreeScope::Descendants, &edit_cond)
                {
                    for edit in &edits {
                        if is_address_bar_element(edit) {
                            if let Some(url) = extract_url_from_element(edit) {
                                return Some(url);
                            }
                        } else if candidate_url.is_none() {
                            candidate_url = extract_url_from_element(edit);
                        }
                    }
                }
            }
            if let Some(url) = candidate_url {
                return Some(url);
            }
        }
    }

    // Fast path 1: Rule-supplied or generic Address Bar AutomationIds
    const DEFAULT_ADDRESS_BAR_IDS: &[&str] = &["view_1020", "addressEditBox", "urlbar-input"];
    let targeted_ids: Vec<&str> = if address_bar_ids.is_empty() {
        DEFAULT_ADDRESS_BAR_IDS.to_vec()
    } else {
        address_bar_ids.iter().map(String::as_str).collect()
    };

    for auto_id in targeted_ids {
        if let Ok(cond) = uia.create_property_condition(
            uiautomation::types::UIProperty::AutomationId,
            auto_id.into(),
            None,
        ) && let Ok(ele) = root.find_first(uiautomation::types::TreeScope::Descendants, &cond)
            && let Some(url) = extract_url_from_element(&ele)
        {
            return Some(url);
        }
    }

    // Fast path 2: Check known address bar names directly (Google Chrome / Brave / Opera)
    const ADDRESS_BAR_NAMES: &[&str] = &[
        "Address and search bar",
        "地址和搜索栏",
        "地址栏和搜索栏",
        "Search or enter address",
        "输入网址或搜索",
    ];
    for &name in ADDRESS_BAR_NAMES {
        if let Ok(cond) =
            uia.create_property_condition(uiautomation::types::UIProperty::Name, name.into(), None)
            && let Ok(ele) = root.find_first(uiautomation::types::TreeScope::Descendants, &cond)
            && let Some(url) = extract_url_from_element(&ele)
        {
            return Some(url);
        }
    }

    // Path 3: Check focused element if user is currently in address bar
    if let Ok(focused) = uia.get_focused_element()
        && let Some(url) = extract_url_from_element(&focused)
    {
        return Some(url);
    }

    None
}
