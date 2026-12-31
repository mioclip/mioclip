//! Cross-platform secret protection at rest.
//!
//! - **Windows**: DPAPI (`CryptProtectData`), stored as `dpapi:<base64>`.
//! - **macOS**: Keychain via `/usr/bin/security`, stored as `keychain:<account>`.
//! - **Linux**: Secret Service via `secret-tool`, stored as `secret-service:<account>`
//!   (with `0o600` file-permission fallback when no keyring daemon is available).
//!
//! Strings without a recognized prefix are passed through transparently as plaintext.

#[cfg(target_os = "windows")]
use base64::Engine as _;

pub const DPAPI_PREFIX: &str = "dpapi:";
pub const DPAPI_SCOPED_PREFIX: &str = "dpapi-scoped:";
pub const KEYCHAIN_PREFIX: &str = "keychain:";
pub const SECRET_SERVICE_PREFIX: &str = "secret-service:";

#[cfg(any(target_os = "macos", target_os = "linux"))]
const KEYRING_SERVICE: &str = "com.unifan.mioclip";

/// Returns `true` when `stored` is empty or already protected by a supported backend prefix.
pub fn is_protected(stored: &str) -> bool {
    stored.is_empty()
        || stored.starts_with(DPAPI_PREFIX)
        || stored.starts_with(DPAPI_SCOPED_PREFIX)
        || stored.starts_with(KEYCHAIN_PREFIX)
        || stored.starts_with(SECRET_SERVICE_PREFIX)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn sanitize_scope(scope: &str) -> String {
    let sanitized: String = scope
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        "default".to_string()
    } else {
        sanitized
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn key_id_for(account: &str, plain: &str) -> String {
    let trimmed = account.trim();
    if !trimmed.is_empty() {
        return trimmed
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in plain.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("anon-{hash:016x}")
}

/// Protects a secret value using the current platform's native secret store.
pub fn protect_secret(plain: &str) -> String {
    protect_named_secret("", plain)
}

/// Protects a secret value bound to a logical `account` name (used by macOS Keychain
/// and Linux Secret Service). Empty or already-protected values are returned unchanged.
pub fn protect_named_secret(account: &str, plain: &str) -> String {
    if is_protected(plain) {
        return plain.to_string();
    }
    #[cfg(target_os = "windows")]
    {
        match win_dpapi::protect(plain.as_bytes(), None) {
            Ok(cipher) => {
                let encoded = base64::engine::general_purpose::STANDARD.encode(cipher);
                format!("{DPAPI_PREFIX}{encoded}")
            }
            Err(e) => {
                tracing::warn!(account, error = %e, "DPAPI protection failed, keeping plaintext");
                plain.to_string()
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        use base64::Engine as _;
        let key_id = key_id_for(account, plain);
        let encoded = format!(
            "b64:{}",
            base64::engine::general_purpose::STANDARD.encode(plain.as_bytes())
        );
        match mac_keychain::store(&key_id, &encoded) {
            Ok(()) => format!("{KEYCHAIN_PREFIX}{key_id}"),
            Err(e) => {
                tracing::warn!(account, error = %e, "Keychain protection failed, keeping plaintext");
                plain.to_string()
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let key_id = key_id_for(account, plain);
        match linux_secret_service::store(&key_id, plain) {
            Ok(()) => format!("{SECRET_SERVICE_PREFIX}{key_id}"),
            Err(e) => {
                tracing::debug!(account, error = %e, "Secret Service unavailable, keeping plaintext");
                plain.to_string()
            }
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = account;
        plain.to_string()
    }
}

/// Decrypts or retrieves a protected secret. Plaintext strings without a recognized
/// backend prefix are passed through untouched.
pub fn unprotect_secret(stored: &str) -> String {
    if stored.is_empty() {
        return String::new();
    }
    if let Some(_encoded) = stored.strip_prefix(DPAPI_PREFIX) {
        #[cfg(target_os = "windows")]
        {
            let cipher = match base64::engine::general_purpose::STANDARD.decode(_encoded.trim()) {
                Ok(bytes) => bytes,
                Err(e) => {
                    tracing::warn!("invalid base64 in DPAPI secret: {e}");
                    return String::new();
                }
            };
            match win_dpapi::unprotect(&cipher, None) {
                Ok(plain) => match String::from_utf8(plain) {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::warn!("decrypted secret is not valid UTF-8: {e}");
                        String::new()
                    }
                },
                Err(e) => {
                    tracing::warn!("DPAPI decryption failed: {e}");
                    String::new()
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            stored.to_string()
        }
    } else if let Some(_key_id) = stored.strip_prefix(KEYCHAIN_PREFIX) {
        #[cfg(target_os = "macos")]
        {
            use base64::Engine as _;
            match mac_keychain::load(_key_id.trim()) {
                Ok(raw) => {
                    if let Some(b64) = raw.strip_prefix("b64:") {
                        match base64::engine::general_purpose::STANDARD.decode(b64.trim()) {
                            Ok(bytes) => String::from_utf8(bytes).unwrap_or_default(),
                            Err(e) => {
                                tracing::warn!("invalid base64 in Keychain secret {_key_id}: {e}");
                                String::new()
                            }
                        }
                    } else {
                        raw
                    }
                }
                Err(e) => {
                    tracing::warn!("Keychain lookup failed for {_key_id}: {e}");
                    String::new()
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            stored.to_string()
        }
    } else if let Some(_key_id) = stored.strip_prefix(SECRET_SERVICE_PREFIX) {
        #[cfg(target_os = "linux")]
        {
            match linux_secret_service::load(_key_id.trim()) {
                Ok(val) => val,
                Err(e) => {
                    tracing::warn!("Secret Service lookup failed for {_key_id}: {e}");
                    String::new()
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            stored.to_string()
        }
    } else {
        stored.to_string()
    }
}

/// Protects a secret value bound to an isolation `scope` (e.g. extension ID).
///
/// - **Windows**: DPAPI with `p_optional_entropy = scope`, stored as `dpapi-scoped:<base64>`.
///   Ciphertext encrypted under scope A cannot be decrypted under scope B.
/// - **macOS / Linux**: Keychain / Secret Service account namespaced with `scope`.
///
/// Unlike [`protect_named_secret`], this does not short-circuit on `is_protected(plain)`
/// so arbitrary JSON payloads are always encrypted under `scope`. Falls back directly to
/// plaintext when OS-backed encryption is unavailable, logging a `WARN` diagnostic with the
/// failure reason on Windows/macOS and staying silent on Linux.
pub fn protect_scoped_secret(scope: &str, account: &str, plain: &str) -> Result<String, String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    #[cfg(target_os = "windows")]
    {
        match win_dpapi::protect(plain.as_bytes(), Some(scope.as_bytes())) {
            Ok(cipher) => {
                let encoded = base64::engine::general_purpose::STANDARD.encode(cipher);
                Ok(format!("{DPAPI_SCOPED_PREFIX}{encoded}"))
            }
            Err(e) => {
                tracing::warn!(scope, account, error = %e, "scoped DPAPI protection failed, falling back to plaintext");
                Ok(plain.to_string())
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        use base64::Engine as _;
        let key_id = format!("{}:{}", sanitize_scope(scope), key_id_for(account, plain));
        let encoded = format!(
            "b64:{}",
            base64::engine::general_purpose::STANDARD.encode(plain.as_bytes())
        );
        match mac_keychain::store(&key_id, &encoded) {
            Ok(()) => Ok(format!("{KEYCHAIN_PREFIX}{key_id}")),
            Err(e) => {
                tracing::warn!(scope, account, error = %e, "scoped Keychain protection failed, falling back to plaintext");
                Ok(plain.to_string())
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let key_id = format!("{}:{}", sanitize_scope(scope), key_id_for(account, plain));
        match linux_secret_service::store(&key_id, plain) {
            Ok(()) => Ok(format!("{SECRET_SERVICE_PREFIX}{key_id}")),
            Err(e) => {
                tracing::debug!(scope, account, error = %e, "Linux Secret Service unavailable, storing scoped secret as plaintext");
                Ok(plain.to_string())
            }
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        tracing::debug!(
            scope,
            account,
            "OS-backed secret storage unavailable on this platform, storing scoped secret as plaintext"
        );
        Ok(plain.to_string())
    }
}

/// Decrypts a secret produced by [`protect_scoped_secret`], enforcing that it belongs
/// to `scope`. Returns `None` on scope mismatch or decryption failure.
pub fn unprotect_scoped_secret(scope: &str, stored: &str) -> Option<String> {
    if stored.is_empty() {
        return Some(String::new());
    }
    if let Some(_encoded) = stored.strip_prefix(DPAPI_SCOPED_PREFIX) {
        #[cfg(target_os = "windows")]
        {
            let cipher = match base64::engine::general_purpose::STANDARD.decode(_encoded.trim()) {
                Ok(bytes) => bytes,
                Err(e) => {
                    tracing::warn!(scope, error = %e, "invalid base64 in scoped DPAPI secret");
                    return None;
                }
            };
            let plain = match win_dpapi::unprotect(&cipher, Some(scope.as_bytes())) {
                Ok(bytes) => bytes,
                Err(e) => {
                    tracing::warn!(scope, error = %e, "scoped DPAPI decryption failed");
                    return None;
                }
            };
            match String::from_utf8(plain) {
                Ok(s) => Some(s),
                Err(e) => {
                    tracing::warn!(scope, error = %e, "scoped DPAPI secret is not valid UTF-8");
                    None
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = scope;
            None
        }
    } else if let Some(_key_id) = stored.strip_prefix(KEYCHAIN_PREFIX) {
        #[cfg(target_os = "macos")]
        {
            use base64::Engine as _;
            let expected_prefix = format!("{}:", sanitize_scope(scope));
            let trimmed = _key_id.trim();
            if !trimmed.starts_with(&expected_prefix) {
                tracing::warn!(scope, "scoped Keychain secret prefix mismatch");
                return None;
            }
            let raw = match mac_keychain::load(trimmed) {
                Ok(val) => val,
                Err(e) => {
                    tracing::warn!(scope, error = %e, "scoped Keychain lookup failed");
                    return None;
                }
            };
            if let Some(b64) = raw.strip_prefix("b64:") {
                let bytes = match base64::engine::general_purpose::STANDARD.decode(b64.trim()) {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        tracing::warn!(scope, error = %e, "invalid base64 in scoped Keychain secret");
                        return None;
                    }
                };
                match String::from_utf8(bytes) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        tracing::warn!(scope, error = %e, "scoped Keychain secret is not valid UTF-8");
                        None
                    }
                }
            } else {
                Some(raw)
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = scope;
            None
        }
    } else if let Some(_key_id) = stored.strip_prefix(SECRET_SERVICE_PREFIX) {
        #[cfg(target_os = "linux")]
        {
            let expected_prefix = format!("{}:", sanitize_scope(scope));
            let trimmed = _key_id.trim();
            if !trimmed.starts_with(&expected_prefix) {
                tracing::warn!(scope, "scoped Secret Service secret prefix mismatch");
                return None;
            }
            match linux_secret_service::load(trimmed) {
                Ok(val) => Some(val),
                Err(e) => {
                    tracing::warn!(scope, error = %e, "scoped Secret Service lookup failed");
                    None
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = scope;
            None
        }
    } else {
        let _ = scope;
        Some(stored.to_string())
    }
}

/// Deletes an OS keyring entry created by [`protect_scoped_secret`] when present.
///
/// On Windows, scoped DPAPI ciphertext lives inside the caller's JSON file so this
/// is a no-op returning `Ok(())`.
pub fn delete_scoped_secret(scope: &str, stored: &str) -> Result<(), String> {
    if stored.is_empty() {
        return Ok(());
    }
    if let Some(_key_id) = stored.strip_prefix(KEYCHAIN_PREFIX) {
        #[cfg(target_os = "macos")]
        {
            let expected_prefix = format!("{}:", sanitize_scope(scope));
            let trimmed = _key_id.trim();
            if !trimmed.starts_with(&expected_prefix) {
                return Ok(());
            }
            return mac_keychain::delete(trimmed);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = scope;
            return Ok(());
        }
    }
    if let Some(_key_id) = stored.strip_prefix(SECRET_SERVICE_PREFIX) {
        #[cfg(target_os = "linux")]
        {
            let expected_prefix = format!("{}:", sanitize_scope(scope));
            let trimmed = _key_id.trim();
            if !trimmed.starts_with(&expected_prefix) {
                return Ok(());
            }
            return linux_secret_service::delete(trimmed);
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = scope;
            return Ok(());
        }
    }
    let _ = scope;
    Ok(())
}

#[cfg(target_os = "windows")]
mod win_dpapi {
    use std::ptr;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut std::ffi::c_void,
            p_prompt_struct: *mut std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut std::ffi::c_void,
            p_prompt_struct: *mut std::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn LocalFree(h_mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;

        fn GetLastError() -> u32;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[cfg(test)]
    thread_local! {
        static FORCE_PROTECT_ERR: std::cell::RefCell<Option<String>> =
            const { std::cell::RefCell::new(None) };
    }

    #[cfg(test)]
    pub fn with_forced_protect_error<R>(err: &str, f: impl FnOnce() -> R) -> R {
        struct Guard(Option<String>);
        impl Drop for Guard {
            fn drop(&mut self) {
                FORCE_PROTECT_ERR.with(|slot| *slot.borrow_mut() = self.0.take());
            }
        }
        let prev = FORCE_PROTECT_ERR.with(|slot| slot.replace(Some(err.to_owned())));
        let _guard = Guard(prev);
        f()
    }

    fn format_dpapi_error(op: &str, code: u32) -> String {
        let os_err = std::io::Error::from_raw_os_error(code as i32);
        format!("{op} failed (code=0x{code:08x}: {os_err})")
    }

    pub fn protect(data: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, String> {
        #[cfg(test)]
        if let Some(err) = FORCE_PROTECT_ERR.with(|slot| slot.borrow().clone()) {
            return Err(err);
        }
        let in_blob = DataBlob {
            cb_data: data.len() as u32,
            pb_data: data.as_ptr() as *mut u8,
        };
        let entropy_blob = entropy.filter(|e| !e.is_empty()).map(|e| DataBlob {
            cb_data: e.len() as u32,
            pb_data: e.as_ptr() as *mut u8,
        });
        let entropy_ptr = entropy_blob
            .as_ref()
            .map_or(ptr::null(), |b| b as *const DataBlob);
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        // SAFETY: DataBlob pointers are valid for the synchronous call; output buffer is freed via LocalFree.
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                ptr::null(),
                entropy_ptr,
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            // SAFETY: GetLastError reads the calling thread's last-error code.
            let code = unsafe { GetLastError() };
            return Err(format_dpapi_error("CryptProtectData", code));
        }
        // SAFETY: out_blob.pb_data points to cb_data valid bytes allocated by crypt32.
        let result = unsafe {
            let slice = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize);
            let vec = slice.to_vec();
            LocalFree(out_blob.pb_data as *mut _);
            vec
        };
        Ok(result)
    }

    pub fn unprotect(data: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, String> {
        let in_blob = DataBlob {
            cb_data: data.len() as u32,
            pb_data: data.as_ptr() as *mut u8,
        };
        let entropy_blob = entropy.filter(|e| !e.is_empty()).map(|e| DataBlob {
            cb_data: e.len() as u32,
            pb_data: e.as_ptr() as *mut u8,
        });
        let entropy_ptr = entropy_blob
            .as_ref()
            .map_or(ptr::null(), |b| b as *const DataBlob);
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        // SAFETY: DataBlob pointers are valid for the synchronous call; output buffer is freed via LocalFree.
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                entropy_ptr,
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            // SAFETY: GetLastError reads the calling thread's last-error code.
            let code = unsafe { GetLastError() };
            return Err(format_dpapi_error("CryptUnprotectData", code));
        }
        // SAFETY: out_blob.pb_data points to cb_data valid bytes allocated by crypt32.
        let result = unsafe {
            let slice = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize);
            let vec = slice.to_vec();
            LocalFree(out_blob.pb_data as *mut _);
            vec
        };
        Ok(result)
    }
}

#[cfg(target_os = "macos")]
mod mac_keychain {
    use super::KEYRING_SERVICE;
    use std::process::Command;

    pub fn store(account: &str, plain: &str) -> Result<(), String> {
        let output = Command::new("/usr/bin/security")
            .args([
                "add-generic-password",
                "-U",
                "-s",
                KEYRING_SERVICE,
                "-a",
                account,
                "-w",
                plain,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        }
    }

    pub fn load(account: &str) -> Result<String, String> {
        let output = Command::new("/usr/bin/security")
            .args([
                "find-generic-password",
                "-s",
                KEYRING_SERVICE,
                "-a",
                account,
                "-w",
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_string())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        }
    }

    pub fn delete(account: &str) -> Result<(), String> {
        let output = Command::new("/usr/bin/security")
            .args([
                "delete-generic-password",
                "-s",
                KEYRING_SERVICE,
                "-a",
                account,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        // Exit code 44 is errSecItemNotFound on macOS.
        if output.status.success() || output.status.code() == Some(44) {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if stderr.to_ascii_lowercase().contains("could not be found") {
                Ok(())
            } else {
                Err(stderr)
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_secret_service {
    use super::KEYRING_SERVICE;
    use std::io::Write;
    use std::process::{Command, Stdio};

    pub fn store(account: &str, plain: &str) -> Result<(), String> {
        let mut child = Command::new("secret-tool")
            .args([
                "store",
                "--label=MioClip Secret",
                "service",
                KEYRING_SERVICE,
                "account",
                account,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(plain.as_bytes())
                .map_err(|e| e.to_string())?;
        }
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        }
    }

    pub fn load(account: &str) -> Result<String, String> {
        let output = Command::new("secret-tool")
            .args(["lookup", "service", KEYRING_SERVICE, "account", account])
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_string())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        }
    }

    pub fn delete(account: &str) -> Result<(), String> {
        let output = Command::new("secret-tool")
            .args(["clear", "service", KEYRING_SERVICE, "account", account])
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_plaintext_passthrough() {
        assert_eq!(protect_secret(""), "");
        assert_eq!(unprotect_secret(""), "");
        assert_eq!(unprotect_secret("legacy-plain"), "legacy-plain");
        assert!(is_protected(""));
        assert!(is_protected("dpapi:abc"));
        assert!(is_protected("keychain:k"));
        assert!(is_protected("secret-service:s"));
        assert!(!is_protected("plain"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn dpapi_round_trip_and_idempotence() {
        let enc = protect_named_secret("ext:demo:api_key", "s3cr3t-应用密码");
        assert!(enc.starts_with(DPAPI_PREFIX));
        assert_eq!(protect_secret(&enc), enc);
        assert_eq!(unprotect_secret(&enc), "s3cr3t-应用密码");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn scoped_secret_round_trip_and_cross_scope_isolation() {
        let enc = protect_scoped_secret("ext.a", "k", "top-secret").unwrap();
        assert!(enc.starts_with(DPAPI_SCOPED_PREFIX));
        assert!(!enc.contains("top-secret"));
        assert!(is_protected(&enc));
        assert_eq!(
            unprotect_scoped_secret("ext.a", &enc),
            Some("top-secret".to_string())
        );
        assert_eq!(unprotect_scoped_secret("ext.b", &enc), None);
        assert_eq!(
            unprotect_scoped_secret("ext.a", "raw-plaintext"),
            Some("raw-plaintext".to_string())
        );
    }

    #[test]
    fn plaintext_scoped_passthrough() {
        assert!(!is_protected("raw-plaintext"));
        assert_eq!(
            unprotect_scoped_secret("ext.a", "raw-plaintext"),
            Some("raw-plaintext".to_string())
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn simulate_dpapi_failure_fallback_and_diag_logging() {
        use tracing_subscriber::layer::SubscriberExt as _;

        #[derive(Default)]
        struct TestVisitor {
            message: Option<String>,
            fields: Vec<String>,
        }

        impl tracing::field::Visit for TestVisitor {
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                if field.name() == "message" {
                    self.message = Some(value.to_owned());
                } else {
                    self.fields.push(format!("{}={value}", field.name()));
                }
            }

            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.message = Some(format!("{value:?}"));
                } else {
                    self.fields.push(format!("{}={value:?}", field.name()));
                }
            }
        }

        struct TestDiagLayer;
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for TestDiagLayer {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _ctx: tracing_subscriber::layer::Context<'_, S>,
            ) {
                if *event.metadata().level() != tracing::Level::WARN {
                    return;
                }
                let mut v = TestVisitor::default();
                event.record(&mut v);
                let msg = match (v.message, v.fields.is_empty()) {
                    (Some(m), true) => m,
                    (Some(m), false) => format!("{m} ({})", v.fields.join(", ")),
                    (None, false) => v.fields.join(", "),
                    (None, true) => String::new(),
                };
                if !msg.is_empty() {
                    crate::diag_log::log_entry("WARN", "secret", &msg);
                }
            }
        }

        let _guard = crate::diag_log::tests::GLOBAL_LOG_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mioclip_sim_secret_{nanos}"));
        let log_path = dir.join("diagnostic.log");
        crate::diag_log::init_for_path(log_path.clone());
        crate::diag_log::set_verbose(false);

        let subscriber = tracing_subscriber::registry().with(TestDiagLayer);
        let plain_json = r#"{"keys":{"p_default":"sk-secret-999"}}"#;
        tracing::subscriber::with_default(subscriber, || {
            let (saved_scoped, saved_named) = win_dpapi::with_forced_protect_error(
                "CryptProtectData failed (code=0x8009000b)",
                || {
                    let s = protect_scoped_secret(
                        "ext:com.mioclip.extension.ai-rewrite",
                        "ai_rewrite_secrets_v2",
                        plain_json,
                    )
                    .unwrap();
                    let n = protect_named_secret(
                        "com.mioclip.extension.ai-rewrite.apiKey",
                        "sk-secret-999",
                    );
                    (s, n)
                },
            );
            assert_eq!(saved_scoped, plain_json);
            assert_eq!(saved_named, "sk-secret-999");

            let read_plain =
                unprotect_scoped_secret("ext:com.mioclip.extension.ai-rewrite", &saved_scoped);
            assert_eq!(read_plain, Some(saved_scoped));

            let bad_cipher = unprotect_scoped_secret(
                "ext:com.mioclip.extension.ai-rewrite",
                "dpapi-scoped:AAAA",
            );
            assert!(bad_cipher.is_none());
        });

        crate::diag_log::flush_log_file(&log_path);
        let content = std::fs::read_to_string(&log_path).unwrap();
        println!("=== SIMULATED diagnostic.log ===\n{content}================================");

        assert!(content.contains("scoped DPAPI protection failed, falling back to plaintext"));
        assert!(content.contains("DPAPI protection failed, keeping plaintext"));
        assert!(content.contains("CryptProtectData failed (code=0x8009000b)"));
        assert!(!content.contains("using unprotected plaintext scoped secret"));
        assert!(content.contains("scoped DPAPI decryption failed"));
        assert!(content.contains("CryptUnprotectData failed"));
        assert!(!content.contains("sk-secret-999"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
