//! Cross-platform environment/tilde path expansion and application installation detection.

use std::path::{Path, PathBuf};

fn lookup_env(name: &str) -> Option<String> {
    if let Ok(v) = std::env::var(name)
        && !v.is_empty()
    {
        return Some(v);
    }
    #[cfg(windows)]
    {
        std::env::vars()
            .find(|(k, v)| k.eq_ignore_ascii_case(name) && !v.is_empty())
            .map(|(_, v)| v)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn home_dir() -> Option<String> {
    #[cfg(windows)]
    {
        lookup_env("USERPROFILE").or_else(|| lookup_env("HOME"))
    }
    #[cfg(not(windows))]
    {
        lookup_env("HOME").or_else(|| lookup_env("USERPROFILE"))
    }
}

fn expand_tilde(input: &str) -> String {
    if input == "~" {
        return home_dir().unwrap_or_else(|| input.to_string());
    }
    if let Some(rest) = input
        .strip_prefix("~/")
        .or_else(|| input.strip_prefix("~\\"))
        && let Some(home) = home_dir()
    {
        let sep = if input.starts_with("~\\") { '\\' } else { '/' };
        let home_trimmed = home.trim_end_matches(['/', '\\']);
        if rest.is_empty() {
            return home_trimmed.to_string();
        }
        return format!("{home_trimmed}{sep}{rest}");
    }
    input.to_string()
}

fn expand_percent_vars(template: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var_name = &after[..end];
            if !var_name.is_empty()
                && !var_name.contains(['\\', '/', ' '])
                && let Some(val) = lookup_env(var_name)
            {
                out.push_str(&val);
                rest = &after[end + 1..];
                continue;
            }
            out.push('%');
            rest = after;
        } else {
            out.push('%');
            rest = after;
            break;
        }
    }
    out.push_str(rest);
    out
}

fn expand_dollar_vars(template: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'{' {
                if let Some(rel_end) = template[i + 2..].find('}') {
                    let var_name = &template[i + 2..i + 2 + rel_end];
                    if is_valid_var_name(var_name)
                        && let Some(val) = lookup_env(var_name)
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
                let var_name = &template[start..end];
                if let Some(val) = lookup_env(var_name) {
                    out.push_str(&val);
                    i = end;
                    continue;
                }
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_valid_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Expands leading `~`, `%VAR%`, `${VAR}`, and `$VAR` placeholders using process
/// environment variables. Unknown placeholders are preserved verbatim.
pub fn expand_env_vars(template: &str) -> String {
    let tilde = expand_tilde(template);
    let pct = expand_percent_vars(&tilde);
    expand_dollar_vars(&pct)
}

#[cfg(windows)]
fn existing_file(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    Path::new(trimmed).is_file().then(|| trimmed.to_string())
}

fn existing_app_or_file(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = Path::new(trimmed);
    if path.is_file() {
        return Some(trimmed.to_string());
    }
    if path.is_dir() && trimmed.to_ascii_lowercase().ends_with(".app") {
        return Some(trimmed.to_string());
    }
    None
}

/// Searches `dirs` for `exe`, trying optional extensions when `exe` lacks one.
pub fn find_executable_in_dirs(exe: &str, dirs: &[PathBuf], exts: &[&str]) -> Option<String> {
    let exe = exe.trim();
    if exe.is_empty() {
        return None;
    }
    let has_ext = Path::new(exe).extension().is_some();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        let direct = dir.join(exe);
        if direct.is_file() {
            return Some(direct.to_string_lossy().into_owned());
        }
        if !has_ext {
            for ext in exts {
                let candidate = dir.join(format!("{exe}{ext}"));
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
        }
    }
    None
}

/// Searches the system `PATH` for `exe`.
pub fn find_in_system_path(exe: &str) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
    #[cfg(windows)]
    {
        let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into());
        let exts: Vec<String> = pathext
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let ext_refs: Vec<&str> = exts.iter().map(String::as_str).collect();
        find_executable_in_dirs(exe, &dirs, &ext_refs)
    }
    #[cfg(not(windows))]
    {
        find_executable_in_dirs(exe, &dirs, &[])
    }
}

/// Looks for matching macOS `.app` bundles under `roots`.
/// When `executable` is provided, checks `<bundle>/Contents/MacOS/<executable>` first;
/// otherwise returns the `.app` bundle path.
pub fn find_macos_app_in_roots(
    app_names: &[String],
    executable: Option<&str>,
    roots: &[PathBuf],
) -> Option<String> {
    let patterns: Vec<String> = app_names
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if patterns.is_empty() {
        return None;
    }
    let exe = executable.map(str::trim).filter(|s| !s.is_empty());

    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(stem) = name
                .strip_suffix(".app")
                .or_else(|| name.strip_suffix(".APP"))
                .or_else(|| {
                    name.len()
                        .checked_sub(4)
                        .filter(|&idx| {
                            name.is_char_boundary(idx) && name[idx..].eq_ignore_ascii_case(".app")
                        })
                        .map(|idx| &name[..idx])
                })
            else {
                continue;
            };
            let stem_lower = stem.to_ascii_lowercase();
            if !patterns
                .iter()
                .any(|p| stem_lower == *p || stem_lower.contains(p))
            {
                continue;
            }
            if let Some(exe_name) = exe {
                let inner = path.join("Contents").join("MacOS").join(exe_name);
                if inner.is_file() {
                    return Some(inner.to_string_lossy().into_owned());
                }
            }
            return Some(path.to_string_lossy().into_owned());
        }
    }
    None
}

/// Extracts the executable path/command from a freedesktop `.desktop` file's `Exec=` line.
/// Handles quoted paths and strips field codes (`%u`, `%U`, `%f`, `%F`, etc.).
pub fn parse_desktop_exec(desktop_content: &str) -> Option<String> {
    for line in desktop_content.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Exec=") else {
            continue;
        };
        let rest = rest.trim();
        if rest.is_empty() {
            continue;
        }
        let exec = if let Some(quoted) = rest.strip_prefix('"') {
            quoted.split('"').next().unwrap_or_default().trim()
        } else {
            rest.split_whitespace().next().unwrap_or_default().trim()
        };
        if exec.is_empty() || exec.starts_with('%') {
            continue;
        }
        return Some(exec.to_string());
    }
    None
}

/// Searches freedesktop application directories for `.desktop` files matching `app_names`
/// (by filename or `Name=` entry) and resolves their `Exec=` target.
pub fn find_linux_desktop_app_in_dirs(app_names: &[String], dirs: &[PathBuf]) -> Option<String> {
    let patterns: Vec<String> = app_names
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if patterns.is_empty() {
        return None;
    }
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            let stem_lower = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            let display_name = content
                .lines()
                .find_map(|l| l.trim().strip_prefix("Name="))
                .unwrap_or_default()
                .to_ascii_lowercase();
            let matched = patterns
                .iter()
                .any(|p| stem_lower.contains(p) || display_name.contains(p));
            if !matched {
                continue;
            }
            if let Some(exec) = parse_desktop_exec(&content) {
                let exec_path = Path::new(&exec);
                if exec_path.is_absolute() {
                    if exec_path.is_file() {
                        return Some(exec);
                    }
                } else if let Some(found) = find_in_system_path(&exec) {
                    return Some(found);
                }
            }
        }
    }
    None
}

#[cfg(windows)]
mod win_reg {
    use super::*;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ,
        REG_VALUE_TYPE, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::core::{PCWSTR, PWSTR};

    struct RegKey(HKEY);

    impl Drop for RegKey {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                // SAFETY: handle opened successfully via RegOpenKeyExW.
                let _ = unsafe { RegCloseKey(self.0) };
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn clean_display_icon(raw: &str) -> Option<String> {
        let mut s = raw.trim();
        if let Some(quoted) = s.strip_prefix('"')
            && let Some(end) = quoted.find('"')
        {
            s = &quoted[..end];
        } else if let Some((path_part, idx_part)) = s.rsplit_once(',')
            && idx_part
                .trim()
                .chars()
                .all(|c| c.is_ascii_digit() || c == '-')
        {
            s = path_part.trim();
        }
        if !s.to_ascii_lowercase().ends_with(".exe") {
            return None;
        }
        existing_file(s)
    }

    fn open_reg_key(root: HKEY, subkey: &str) -> Option<RegKey> {
        let wide = to_wide(subkey);
        let mut handle = HKEY::default();
        let status =
            unsafe { RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), Some(0), KEY_READ, &mut handle) };
        (status.0 == 0).then_some(RegKey(handle))
    }

    fn query_reg_string(key: &RegKey, value_name: Option<&str>) -> Option<String> {
        let wide_name = value_name.map(to_wide);
        let name_ptr = wide_name
            .as_ref()
            .map_or_else(PCWSTR::null, |v| PCWSTR(v.as_ptr()));
        let mut ty = REG_VALUE_TYPE::default();
        let mut byte_len: u32 = 0;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                name_ptr,
                None,
                Some(&mut ty),
                None,
                Some(&mut byte_len),
            )
        };
        if status.0 != 0 || byte_len == 0 || (ty != REG_SZ && ty != REG_EXPAND_SZ) {
            return None;
        }
        let word_len = (byte_len as usize).div_ceil(2);
        let mut buf = vec![0u16; word_len];
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                name_ptr,
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr().cast()),
                Some(&mut byte_len),
            )
        };
        if status.0 != 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let raw = String::from_utf16_lossy(&buf[..len]);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        Some(if ty == REG_EXPAND_SZ {
            expand_env_vars(trimmed)
        } else {
            trimmed.to_string()
        })
    }

    pub fn detect_via_app_paths(executable: &str) -> Option<String> {
        let subkey =
            format!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{executable}");
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            if let Some(key) = open_reg_key(root, &subkey)
                && let Some(val) = query_reg_string(&key, None)
                && let Some(path) = existing_file(&val)
            {
                return Some(path);
            }
        }
        None
    }

    fn matches_app_name(text: &str, patterns_lower: &[String]) -> bool {
        let lower = text.to_ascii_lowercase();
        patterns_lower.iter().any(|p| lower.contains(p))
    }

    pub fn detect_via_uninstall(app_names: &[String], executable: Option<&str>) -> Option<String> {
        let patterns_lower: Vec<String> = app_names
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        if patterns_lower.is_empty() {
            return None;
        }

        let roots = [
            (
                HKEY_CURRENT_USER,
                "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            ),
            (
                HKEY_LOCAL_MACHINE,
                "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            ),
            (
                HKEY_LOCAL_MACHINE,
                "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            ),
        ];

        for (root, base_path) in roots {
            let Some(base_key) = open_reg_key(root, base_path) else {
                continue;
            };
            let mut idx: u32 = 0;
            let mut name_buf = [0u16; 260];
            loop {
                let mut name_len = name_buf.len() as u32;
                let status = unsafe {
                    RegEnumKeyExW(
                        base_key.0,
                        idx,
                        Some(PWSTR(name_buf.as_mut_ptr())),
                        &mut name_len,
                        None,
                        None,
                        None,
                        None,
                    )
                };
                if status.0 != 0 {
                    break;
                }
                idx += 1;

                let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                let Some(sub_key) = open_reg_key(base_key.0, &sub_name) else {
                    continue;
                };
                let display_name =
                    query_reg_string(&sub_key, Some("DisplayName")).unwrap_or_default();
                if !matches_app_name(&display_name, &patterns_lower)
                    && !matches_app_name(&sub_name, &patterns_lower)
                {
                    continue;
                }

                if let Some(exe) = executable
                    && let Some(loc) = query_reg_string(&sub_key, Some("InstallLocation"))
                {
                    let candidate = Path::new(loc.trim().trim_matches('"')).join(exe);
                    if candidate.is_file() {
                        return Some(candidate.to_string_lossy().into_owned());
                    }
                }
                if let Some(icon) = query_reg_string(&sub_key, Some("DisplayIcon"))
                    && let Some(path) = clean_display_icon(&icon)
                {
                    return Some(path);
                }
            }
        }
        None
    }
}

/// Detects an installed executable or macOS `.app` bundle declaratively across
/// environment variables, OS-native application registries/directories, `PATH`,
/// and expanded candidate paths.
pub fn detect_installed_executable(
    env_vars: &[String],
    app_names: &[String],
    executable: Option<&str>,
    candidates: &[String],
) -> Option<String> {
    for var in env_vars {
        if let Some(val) = lookup_env(var) {
            let expanded = expand_env_vars(&val);
            if let Some(path) = existing_app_or_file(&expanded) {
                return Some(path);
            }
        }
    }

    let exe_trimmed = executable.map(str::trim).filter(|s| !s.is_empty());

    #[cfg(windows)]
    {
        if let Some(exe) = exe_trimmed
            && let Some(path) = win_reg::detect_via_app_paths(exe)
        {
            return Some(path);
        }
        if let Some(path) = win_reg::detect_via_uninstall(app_names, exe_trimmed) {
            return Some(path);
        }
        if let Some(exe) = exe_trimmed
            && let Some(path) = find_in_system_path(exe)
        {
            return Some(path);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let mut roots = vec![PathBuf::from("/Applications")];
        if let Some(home) = home_dir() {
            roots.push(PathBuf::from(home).join("Applications"));
        }
        roots.push(PathBuf::from("/System/Applications"));
        if let Some(path) = find_macos_app_in_roots(app_names, exe_trimmed, &roots) {
            return Some(path);
        }
        if let Some(exe) = exe_trimmed {
            if let Some(path) = find_in_system_path(exe) {
                return Some(path);
            }
            let extra = [
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ];
            if let Some(path) = find_executable_in_dirs(exe, &extra, &[]) {
                return Some(path);
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(exe) = exe_trimmed {
            if let Some(path) = find_in_system_path(exe) {
                return Some(path);
            }
            let mut extra = Vec::new();
            if let Some(home) = home_dir() {
                extra.push(PathBuf::from(home).join(".local/bin"));
            }
            extra.push(PathBuf::from("/usr/local/bin"));
            extra.push(PathBuf::from("/usr/bin"));
            extra.push(PathBuf::from("/snap/bin"));
            if let Some(path) = find_executable_in_dirs(exe, &extra, &[]) {
                return Some(path);
            }
        }
        let mut app_dirs = Vec::new();
        if let Some(home) = home_dir() {
            app_dirs.push(PathBuf::from(home).join(".local/share/applications"));
        }
        if let Some(xdg) = lookup_env("XDG_DATA_DIRS") {
            for base in std::env::split_paths(&xdg) {
                app_dirs.push(base.join("applications"));
            }
        }
        app_dirs.push(PathBuf::from("/usr/share/applications"));
        if let Some(path) = find_linux_desktop_app_in_dirs(app_names, &app_dirs) {
            return Some(path);
        }
    }

    for candidate in candidates {
        let expanded = expand_env_vars(candidate);
        if let Some(path) = existing_app_or_file(&expanded) {
            return Some(path);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_percent_dollar_braced_and_tilde() {
        let var_name = format!("MIOCLIP_DETECT_TEST_{}", std::process::id());
        // SAFETY: unique process-scoped test env var name.
        unsafe { std::env::set_var(&var_name, r"C:\Tools\Demo") };

        assert_eq!(
            expand_env_vars(&format!(r"%{var_name}%\App.exe;%UNKNOWN_MIOCLIP_VAR%\Keep")),
            r"C:\Tools\Demo\App.exe;%UNKNOWN_MIOCLIP_VAR%\Keep"
        );
        assert_eq!(
            expand_env_vars(&format!("${{{var_name}}}/App.exe")),
            r"C:\Tools\Demo/App.exe"
        );
        assert_eq!(
            expand_env_vars(&format!("${var_name}/App.exe:$UNKNOWN_MIOCLIP_VAR/Keep")),
            r"C:\Tools\Demo/App.exe:$UNKNOWN_MIOCLIP_VAR/Keep"
        );
        let lower_input = format!("%{}%\\App.exe", var_name.to_ascii_lowercase());
        #[cfg(windows)]
        assert_eq!(expand_env_vars(&lower_input), r"C:\Tools\Demo\App.exe");
        #[cfg(not(windows))]
        let _ = lower_input;

        if let Some(home) = home_dir() {
            let trimmed = home.trim_end_matches(['/', '\\']);
            assert_eq!(expand_env_vars("~"), home);
            assert_eq!(expand_env_vars("~/bin/app"), format!("{trimmed}/bin/app"));
        }

        unsafe { std::env::remove_var(&var_name) };
    }

    #[test]
    fn finds_executables_macos_bundles_and_linux_desktop_entries() {
        let root = std::env::temp_dir().join(format!("mioclip_xdetect_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin_dir = root.join("bin");
        let apps_dir = root.join("apps");
        let desktop_dir = root.join("applications");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::create_dir_all(&apps_dir).unwrap();
        std::fs::create_dir_all(&desktop_dir).unwrap();

        let cli = bin_dir.join("demo-tool.exe");
        std::fs::write(&cli, b"bin").unwrap();
        assert_eq!(
            find_executable_in_dirs("demo-tool", std::slice::from_ref(&bin_dir), &[".exe"]),
            Some(cli.to_string_lossy().into_owned())
        );

        let bundle = apps_dir.join("MyNote.app");
        let macos_bin = bundle.join("Contents").join("MacOS").join("MyNote");
        std::fs::create_dir_all(macos_bin.parent().unwrap()).unwrap();
        std::fs::write(&macos_bin, b"macho").unwrap();
        assert_eq!(
            find_macos_app_in_roots(
                &["mynote".into()],
                Some("MyNote"),
                std::slice::from_ref(&apps_dir)
            ),
            Some(macos_bin.to_string_lossy().into_owned())
        );
        assert_eq!(
            find_macos_app_in_roots(&["mynote".into()], None, std::slice::from_ref(&apps_dir)),
            Some(bundle.to_string_lossy().into_owned())
        );

        assert_eq!(
            parse_desktop_exec("[Desktop Entry]\nName=Demo\nExec=\"/opt/demo app/bin\" %U\n"),
            Some("/opt/demo app/bin".into())
        );
        let desktop_file = desktop_dir.join("demo.desktop");
        let exec_target = cli.to_string_lossy().into_owned();
        std::fs::write(
            &desktop_file,
            format!("[Desktop Entry]\nName=Demo Editor\nExec=\"{exec_target}\" %F\n"),
        )
        .unwrap();
        assert_eq!(
            find_linux_desktop_app_in_dirs(&["demo editor".into()], &[desktop_dir]),
            Some(exec_target)
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_executable_from_env_or_candidate_paths() {
        let dir = std::env::temp_dir().join(format!("mioclip_detect_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let exe = dir.join("SampleApp.exe");
        std::fs::write(&exe, b"stub").unwrap();
        let exe_str = exe.to_string_lossy().into_owned();

        let found_candidate = detect_installed_executable(
            &["MIOCLIP_NONEXISTENT_ENV".into()],
            &[],
            None,
            &[r"C:\nonexistent\missing.exe".into(), exe_str.clone()],
        );
        assert_eq!(found_candidate.as_deref(), Some(exe_str.as_str()));

        let var_name = format!("MIOCLIP_EXE_TEST_{}", std::process::id());
        unsafe { std::env::set_var(&var_name, &exe_str) };
        let found_env =
            detect_installed_executable(std::slice::from_ref(&var_name), &[], None, &[]);
        assert_eq!(found_env.as_deref(), Some(exe_str.as_str()));
        unsafe { std::env::remove_var(&var_name) };

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn macos_app_scanner_handles_multibyte_non_app_dirs() {
        let root = std::env::temp_dir().join(format!("mioclip_macos_scan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("腾讯会议")).unwrap();
        std::fs::create_dir_all(root.join("中文")).unwrap();
        let target = root.join("微信.App");
        std::fs::create_dir_all(&target).unwrap();

        let found = find_macos_app_in_roots(&["微信".into()], None, std::slice::from_ref(&root));
        assert_eq!(found, Some(target.to_string_lossy().into_owned()));

        let _ = std::fs::remove_dir_all(&root);
    }
}
