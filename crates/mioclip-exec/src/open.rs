//! Handing a URL or local path to the system shell or default file manager.

use std::path::{Path, PathBuf};

#[cfg(windows)]
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
#[cfg(windows)]
use windows::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    SHOpenFolderAndSelectItems, ShellExecuteExW, ShellExecuteW,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL};
#[cfg(windows)]
use windows::core::{HSTRING, PCWSTR};

/// Ask the shell to open a target with whatever is registered for it.
///
/// `ShellExecuteW` covers http(s), custom schemes an app has registered
/// (`obsidian://`, `tot://` — a good share of the official corpus), `mailto:`,
/// and plain file paths. Bare domain URLs (e.g. `github.com`) are automatically
/// normalized with an `https://` scheme before launching.
#[cfg(windows)]
pub fn url(target: &str) -> Result<(), crate::ExecError> {
    let target = target.trim();
    if target.is_empty() {
        return Err(crate::ExecError::OpenFailed(String::new()));
    }

    let normalized = mioclip_ext::detect::normalize_url(target);

    let verb = HSTRING::from("open");
    let target_w = HSTRING::from(&normalized);

    // SAFETY: both strings outlive the call, and ShellExecuteW copies what it
    // needs. Passing no parent window is what a background tool should do.
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target_w.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };

    // The one Win32 call that reports success as a pointer-sized number above
    // 32. Below that it is an error code, and the same value would be a valid
    // instance handle from any other API — hence the odd-looking comparison.
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(crate::ExecError::OpenFailed(normalized))
    }
}

#[cfg(not(windows))]
pub fn url(target: &str) -> Result<(), crate::ExecError> {
    let target = target.trim();
    if target.is_empty() {
        return Err(crate::ExecError::OpenFailed(String::new()));
    }
    let normalized = mioclip_ext::detect::normalize_url(target);
    let arg = if normalized.starts_with('-') {
        safe_open_arg(Path::new(&normalized))
            .to_string_lossy()
            .into_owned()
    } else {
        normalized.clone()
    };
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";
    let mut child = std::process::Command::new(program)
        .arg(&arg)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| crate::ExecError::OpenFailed(normalized))?;
    let _ = std::thread::Builder::new()
        .name("reap-open-url".to_string())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(())
}

#[allow(dead_code)]
fn is_macos_package_bundle(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "app"
                    | "bundle"
                    | "pkg"
                    | "framework"
                    | "kext"
                    | "plugin"
                    | "prefpane"
                    | "xpc"
                    | "xcodeproj"
                    | "xcworkspace"
            )
        })
}

#[allow(dead_code)]
fn macos_reveal_uses_flag_r(path: &Path, is_file: bool) -> bool {
    is_file || is_macos_package_bundle(path)
}

#[allow(dead_code)]
fn safe_open_arg(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if path.is_relative() && raw.starts_with('-') {
        Path::new(".").join(path)
    } else {
        path.to_path_buf()
    }
}

fn clean_path_input(raw: &str) -> &str {
    raw.trim().trim_matches(['"', '\'', '`']).trim()
}

fn resolve_existing_path(raw: &str) -> Option<PathBuf> {
    let cleaned = clean_path_input(raw);
    if cleaned.is_empty() {
        return None;
    }
    let expanded = mioclip_ext::detect::expand_path(cleaned);
    let path = PathBuf::from(&expanded);
    (path.is_file() || path.is_dir()).then_some(path)
}

#[allow(dead_code)]
fn normalize_path_for_shell(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let trimmed = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.into_owned()
    };
    #[cfg(windows)]
    {
        PathBuf::from(trimmed.replace('/', r"\"))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(trimmed)
    }
}

#[allow(dead_code)]
fn extract_exe_from_shell_command(cmd: &str) -> Option<String> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        &rest[..end]
    } else {
        trimmed.split_whitespace().next()?
    };
    candidate
        .to_ascii_lowercase()
        .ends_with(".exe")
        .then(|| candidate.to_string())
}

#[cfg(windows)]
fn allow_foreground() {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

#[cfg(windows)]
struct RegKey(windows::Win32::System::Registry::HKEY);

#[cfg(windows)]
impl Drop for RegKey {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            unsafe {
                let _ = windows::Win32::System::Registry::RegCloseKey(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn read_reg_default_string(
    root: windows::Win32::System::Registry::HKEY,
    subkey: &str,
) -> Option<String> {
    use windows::Win32::System::Registry::{
        KEY_READ, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RegOpenKeyExW, RegQueryValueExW,
    };
    let wide: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let mut handle = windows::Win32::System::Registry::HKEY::default();
    let status =
        unsafe { RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), Some(0), KEY_READ, &mut handle) };
    if status.0 != 0 {
        return None;
    }
    let key = RegKey(handle);
    let mut ty = REG_VALUE_TYPE::default();
    let mut byte_len: u32 = 0;
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR::null(),
            None,
            Some(&mut ty),
            None,
            Some(&mut byte_len),
        )
    };
    if status.0 != 0 || byte_len == 0 || (ty != REG_SZ && ty != REG_EXPAND_SZ) {
        return None;
    }
    let mut buf = vec![0u16; (byte_len as usize).div_ceil(2)];
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR::null(),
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
        mioclip_core::win::expand_env_vars(trimmed)
    } else {
        trimmed.to_string()
    })
}

#[cfg(windows)]
fn default_folder_dopusrt() -> Option<PathBuf> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const FOLDER_SHELL: &str = r"Software\Classes\Folder\shell";
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let Some(verb) = read_reg_default_string(root, FOLDER_SHELL) else {
            continue;
        };
        let cmd_key = format!(r"{FOLDER_SHELL}\{verb}\command");
        let Some(cmd) = read_reg_default_string(root, &cmd_key)
            .or_else(|| read_reg_default_string(HKEY_LOCAL_MACHINE, &cmd_key))
        else {
            continue;
        };
        let Some(exe) = extract_exe_from_shell_command(&cmd) else {
            continue;
        };
        let path = PathBuf::from(&exe);
        let is_dopusrt = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("dopusrt.exe"));
        if is_dopusrt && path.is_file() {
            return Some(path);
        }
    }
    None
}

#[cfg(windows)]
struct ComStaGuard {
    initialized: bool,
}

#[cfg(windows)]
impl ComStaGuard {
    fn enter() -> Self {
        // ShellExecuteExW / SHOpenFolderAndSelectItems invoke COM shell extensions
        // (e.g. third-party file managers); STA + OLE1DDE disabled prevents deadlocks
        // and reentrancy on background threads.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self {
            initialized: hr.is_ok(),
        }
    }
}

#[cfg(windows)]
impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

#[cfg(windows)]
fn open_dir_blocking(path: &Path) {
    if let Err(err) = std::fs::create_dir_all(path) {
        tracing::warn!("创建目录失败: path={} err={err}", path.display());
    }
    let normalized = normalize_path_for_shell(path);
    if !normalized.exists() {
        tracing::warn!("无法打开不存在的目录: {}", normalized.display());
        return;
    }

    allow_foreground();
    let _com = ComStaGuard::enter();
    let path_w = HSTRING::from(normalized.as_os_str());
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR::null(),
        lpFile: PCWSTR(path_w.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    // SAFETY: `sei` fields point to `path_w` which stays alive across this synchronous call.
    let shell_ok = unsafe { ShellExecuteExW(&mut sei) }.is_ok() && sei.hInstApp.0 as isize > 32;
    if !shell_ok {
        tracing::warn!(
            "默认文件管理器打开目录失败，回退至 explorer.exe: path={} code={}",
            normalized.display(),
            sei.hInstApp.0 as isize
        );
        if let Err(err) = std::process::Command::new("explorer.exe")
            .arg(&normalized)
            .spawn()
        {
            tracing::warn!(
                "explorer.exe 打开目录失败: path={} err={err}",
                normalized.display()
            );
        }
    }
}

#[cfg(windows)]
fn open_path_blocking(path: &Path) {
    let normalized = normalize_path_for_shell(path);
    if !normalized.exists() {
        tracing::warn!("无法打开不存在的路径: {}", normalized.display());
        return;
    }
    allow_foreground();
    let _com = ComStaGuard::enter();
    let path_w = HSTRING::from(normalized.as_os_str());
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR::null(),
        lpFile: PCWSTR(path_w.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    let shell_ok = unsafe { ShellExecuteExW(&mut sei) }.is_ok() && sei.hInstApp.0 as isize > 32;
    if !shell_ok {
        tracing::warn!(
            "默认程序打开路径失败: path={} code={}",
            normalized.display(),
            sei.hInstApp.0 as isize
        );
    }
}

#[cfg(windows)]
fn reveal_in_default_manager_blocking(path: &Path) {
    if path.is_dir() {
        open_dir_blocking(path);
        return;
    }
    let normalized = normalize_path_for_shell(path);
    if !normalized.exists() {
        tracing::warn!("无法定位不存在的文件: {}", normalized.display());
        return;
    }
    let normalized_str = normalized.to_string_lossy().into_owned();
    allow_foreground();

    // Directory Opus exposes `dopusrt.exe /acmd Go "<file>" OPENCONTAINER NEWTAB=tofront,findexisting`
    // which opens/reuses a tab, highlights the file, and brings the lister to front without blocking.
    if let Some(dopusrt) = default_folder_dopusrt() {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let spawned = std::process::Command::new(&dopusrt)
            .args([
                "/acmd",
                "Go",
                &normalized_str,
                "OPENCONTAINER",
                "NEWTAB=tofront,findexisting",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match spawned {
            Ok(_) => return,
            Err(err) => {
                tracing::warn!(
                    "调用 Directory Opus 定位文件失败，回退至 Shell API: path={} err={err}",
                    normalized.display()
                );
            }
        }
    }

    // Standard Windows Shell reveal API (honors Explorer Replacement managers such as Files / DOpus).
    let _com = ComStaGuard::enter();
    let path_w = HSTRING::from(normalized.as_os_str());
    let pidl = unsafe { ILCreateFromPathW(PCWSTR(path_w.as_ptr())) };
    if !pidl.is_null() {
        let hr = unsafe { SHOpenFolderAndSelectItems(pidl, None, 0) };
        unsafe { ILFree(Some(pidl)) };
        if hr.is_ok() {
            return;
        }
        tracing::warn!(
            "SHOpenFolderAndSelectItems 失败，回退至 explorer.exe: path={} err={hr:?}",
            normalized.display()
        );
    }

    use std::os::windows::process::CommandExt;
    let fallback = std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{normalized_str}\""))
        .spawn();
    if let Err(err) = fallback {
        tracing::warn!(
            "explorer.exe /select 失败，回退至打开父目录: path={} err={err}",
            normalized.display()
        );
        if let Some(parent) = normalized.parent() {
            open_dir_blocking(parent);
        }
    }
}

#[cfg(not(windows))]
fn open_path_blocking(path: &Path) {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";
    let arg = safe_open_arg(path);
    match std::process::Command::new(program)
        .arg(&arg)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => {
            tracing::warn!(
                "打开路径退出异常: program={program} path={} status={status}",
                path.display()
            );
        }
        Err(err) => {
            tracing::warn!(
                "打开路径失败: program={program} path={} err={err}",
                path.display()
            );
        }
    }
}

#[cfg(target_os = "macos")]
fn reveal_in_default_manager_blocking(path: &Path) {
    let mut cmd = std::process::Command::new("open");
    if macos_reveal_uses_flag_r(path, path.is_file()) {
        cmd.arg("-R");
    }
    let arg = safe_open_arg(path);
    match cmd
        .arg(&arg)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => {
            tracing::warn!(
                "Finder 打开/定位路径退出异常: path={} status={status}",
                path.display()
            );
        }
        Err(err) => {
            tracing::warn!(
                "Finder 打开/定位路径失败: path={} err={err}",
                path.display()
            );
        }
    }
}

#[allow(dead_code)]
fn file_uri_from_path(path: &Path) -> String {
    use std::fmt::Write;
    let raw = path.to_string_lossy();
    let mut uri = String::with_capacity(7 + raw.len());
    uri.push_str("file://");
    for &b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            uri.push(b as char);
        } else {
            let _ = write!(uri, "%{b:02X}");
        }
    }
    uri
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn reveal_in_default_manager_blocking(path: &Path) {
    if path.is_dir() {
        open_path_blocking(path);
        return;
    }
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let file_uri = file_uri_from_path(&abs);
    // Prefer freedesktop FileManager1 so default Linux file managers highlight the item.
    let dbus_ok = std::process::Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--dest=org.freedesktop.FileManager1",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
            &format!("array:string:{file_uri}"),
            "string:",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !dbus_ok && let Some(parent) = abs.parent() {
        open_path_blocking(parent);
    }
}

/// Open a directory using the OS default file manager (respecting third-party managers
/// like Directory Opus, Total Commander, Files, etc. on Windows) on an isolated background thread
/// so slow or hung shell extensions never freeze the UI thread.
pub fn dir_in_default_manager(path: PathBuf) -> bool {
    std::thread::Builder::new()
        .name("open-file-manager".to_string())
        .spawn(move || {
            if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                #[cfg(windows)]
                open_dir_blocking(&path);
                #[cfg(not(windows))]
                open_path_blocking(&path);
            })) {
                tracing::error!("打开文件管理器后台线程异常: {:?}", err);
            }
        })
        .is_ok()
}

/// Open an existing local file or directory with the OS default application / file manager
/// on an isolated background thread so slow shell extensions never block the UI or QuickJS.
pub fn path_in_default_app(target: &str) -> bool {
    let Some(path) = resolve_existing_path(target) else {
        return false;
    };
    std::thread::Builder::new()
        .name("open-path".to_string())
        .spawn(move || {
            if let Err(err) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open_path_blocking(&path)))
            {
                tracing::error!("打开路径后台线程异常: {:?}", err);
            }
        })
        .is_ok()
}

/// Open a directory in the default file manager, or reveal & highlight a file in its
/// containing folder (respecting third-party managers such as Directory Opus) on an
/// isolated background thread to prevent UI or script freezes.
pub fn reveal_in_default_manager(target: &str) -> bool {
    let Some(path) = resolve_existing_path(target) else {
        return false;
    };
    std::thread::Builder::new()
        .name("reveal-in-folder".to_string())
        .spawn(move || {
            if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                reveal_in_default_manager_blocking(&path)
            })) {
                tracing::error!("定位文件后台线程异常: {:?}", err);
            }
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::normalize_path_for_shell;
    use super::{
        extract_exe_from_shell_command, file_uri_from_path, is_macos_package_bundle,
        macos_reveal_uses_flag_r, resolve_existing_path, safe_open_arg,
    };
    use std::path::Path;
    #[cfg(windows)]
    use std::path::PathBuf;

    #[cfg(windows)]
    #[test]
    fn test_normalize_path_for_shell() {
        assert_eq!(
            normalize_path_for_shell(Path::new(r"\\?\C:\Users\demo/.agents\skills")),
            PathBuf::from(r"C:\Users\demo\.agents\skills")
        );
        assert_eq!(
            normalize_path_for_shell(Path::new(r"\\?\UNC\server\share\ext")),
            PathBuf::from(r"\\server\share\ext")
        );
        assert_eq!(
            normalize_path_for_shell(Path::new("D:/foo/bar")),
            PathBuf::from(r"D:\foo\bar")
        );
    }

    #[test]
    fn test_extract_exe_from_shell_command() {
        assert_eq!(
            extract_exe_from_shell_command(
                r#""C:\Program Files\GPSoftware\Directory Opus\dopusrt.exe" /nodde /idlist,%I,%L"#
            )
            .as_deref(),
            Some(r"C:\Program Files\GPSoftware\Directory Opus\dopusrt.exe")
        );
        assert_eq!(
            extract_exe_from_shell_command(r"C:\Tools\fm.exe /open %1").as_deref(),
            Some(r"C:\Tools\fm.exe")
        );
        assert_eq!(extract_exe_from_shell_command("   "), None);
    }

    #[test]
    fn test_resolve_existing_path_handles_quotes_and_missing() {
        let dir = std::env::temp_dir().join(format!("mioclip_open_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let wrapped = format!("  `{}`  ", dir.display());
        assert_eq!(
            resolve_existing_path(&wrapped).as_deref(),
            Some(dir.as_path())
        );
        assert_eq!(
            resolve_existing_path(r"C:\this\does\not\exist\mioclip_open.txt"),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_file_uri_from_path_encodes_spaces_and_utf8() {
        assert_eq!(
            file_uri_from_path(Path::new("/home/user/my docs/中文.txt")),
            "file:///home/user/my%20docs/%E4%B8%AD%E6%96%87.txt"
        );
    }

    #[test]
    fn test_macos_bundle_reveal_and_safe_open_arg() {
        assert!(is_macos_package_bundle(Path::new(
            "/Applications/Safari.app"
        )));
        assert!(is_macos_package_bundle(Path::new("/tmp/Demo.APP")));
        assert!(is_macos_package_bundle(Path::new("/tmp/Installer.pkg")));
        assert!(!is_macos_package_bundle(Path::new("/tmp/folder")));

        assert!(macos_reveal_uses_flag_r(
            Path::new("/Applications/Safari.app"),
            false
        ));
        assert!(macos_reveal_uses_flag_r(Path::new("/tmp/notes.txt"), true));
        assert!(!macos_reveal_uses_flag_r(Path::new("/tmp/folder"), false));

        assert_eq!(
            safe_open_arg(Path::new("-flag.txt")),
            Path::new("./-flag.txt")
        );
        assert_eq!(
            safe_open_arg(Path::new("normal.txt")),
            Path::new("normal.txt")
        );
        assert_eq!(
            safe_open_arg(Path::new("/tmp/-flag.txt")),
            Path::new("/tmp/-flag.txt")
        );
    }
}
