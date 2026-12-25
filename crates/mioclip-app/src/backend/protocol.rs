//! Windows `mioclip://` URL scheme registration and startup deep-link collection.

use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegSetValueExW,
};
#[cfg(windows)]
use windows::core::{HSTRING, PCWSTR, w};

#[cfg(windows)]
const PROTOCOL_ROOT: PCWSTR = w!(r"Software\Classes\mioclip");
#[cfg(windows)]
const COMMAND_KEY: PCWSTR = w!(r"Software\Classes\mioclip\shell\open\command");

#[cfg(windows)]
struct RegKey(HKEY);

#[cfg(windows)]
impl RegKey {
    fn create(path: PCWSTR) -> Option<Self> {
        let mut key = HKEY::default();
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path,
                Some(0),
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE,
                None,
                &mut key,
                None,
            )
        };
        status.is_ok().then_some(Self(key))
    }

    fn set_str(&self, name: PCWSTR, val: &str) {
        let hstr = HSTRING::from(val);
        let bytes: &[u8] =
            unsafe { std::slice::from_raw_parts(hstr.as_ptr() as *const u8, (hstr.len() + 1) * 2) };
        let _ = unsafe { RegSetValueExW(self.0, name, None, REG_SZ, Some(bytes)) };
    }
}

#[cfg(windows)]
impl Drop for RegKey {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Registers `HKCU\Software\Classes\mioclip` only when running as packaged `MioClip.exe`.
pub fn register_if_packaged() {
    #[cfg(windows)]
    {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let is_packaged = exe
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("mioclip"));
        if !is_packaged {
            return;
        }

        let exe_path = exe.display().to_string();
        let Some(root_key) = RegKey::create(PROTOCOL_ROOT) else {
            return;
        };
        root_key.set_str(PCWSTR::null(), "URL:MioClip Protocol");
        root_key.set_str(w!("URL Protocol"), "");

        if let Some(cmd_key) = RegKey::create(COMMAND_KEY) {
            let open_cmd = format!("\"{exe_path}\" \"%1\"");
            cmd_key.set_str(PCWSTR::null(), &open_cmd);
        }
    }
}

/// Drains `mioclip://` URLs or package/rule file paths passed via startup CLI arguments once.
pub fn take_initial_links() -> Vec<String> {
    static TAKEN: AtomicBool = AtomicBool::new(false);
    if TAKEN.swap(true, Ordering::AcqRel) {
        return Vec::new();
    }
    std::env::args()
        .skip(1)
        .filter_map(|arg| {
            let trimmed = arg.trim().trim_matches('"').to_string();
            if trimmed.starts_with("mioclip://") {
                return Some(trimmed);
            }
            let lower = trimmed.to_ascii_lowercase();
            let supported_ext = lower.rsplit_once('.').is_some_and(|(_, ext)| {
                matches!(ext, "mioclipextz" | "popclipextz" | "miocliprules" | "json")
            });
            supported_ext.then_some(trimmed)
        })
        .collect()
}
