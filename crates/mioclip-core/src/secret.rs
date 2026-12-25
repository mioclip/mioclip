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
        let _ = account;
        match win_dpapi::protect(plain.as_bytes(), None) {
            Ok(cipher) => {
                let encoded = base64::engine::general_purpose::STANDARD.encode(cipher);
                format!("{DPAPI_PREFIX}{encoded}")
            }
            Err(e) => {
                tracing::warn!("DPAPI protection failed, keeping plaintext: {e}");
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
                tracing::warn!("Keychain protection failed, keeping plaintext: {e}");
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
                tracing::warn!("Secret Service protection failed, keeping plaintext: {e}");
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
/// so arbitrary JSON payloads are always encrypted under `scope`. Fails closed instead of
/// falling back to plaintext when OS-backed encryption is unavailable.
pub fn protect_scoped_secret(scope: &str, account: &str, plain: &str) -> Result<String, String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    #[cfg(target_os = "windows")]
    {
        let _ = account;
        match win_dpapi::protect(plain.as_bytes(), Some(scope.as_bytes())) {
            Ok(cipher) => {
                let encoded = base64::engine::general_purpose::STANDARD.encode(cipher);
                Ok(format!("{DPAPI_SCOPED_PREFIX}{encoded}"))
            }
            Err(e) => Err(format!("scoped DPAPI protection failed: {e}")),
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
            Err(e) => Err(format!("scoped Keychain protection failed: {e}")),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let key_id = format!("{}:{}", sanitize_scope(scope), key_id_for(account, plain));
        match linux_secret_service::store(&key_id, plain) {
            Ok(()) => Ok(format!("{SECRET_SERVICE_PREFIX}{key_id}")),
            Err(e) => Err(format!("scoped Secret Service protection failed: {e}")),
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = (scope, account);
        Err("OS-backed secret storage is unavailable on this platform".to_string())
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
            let cipher = base64::engine::general_purpose::STANDARD
                .decode(_encoded.trim())
                .ok()?;
            let plain = win_dpapi::unprotect(&cipher, Some(scope.as_bytes())).ok()?;
            String::from_utf8(plain).ok()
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
                return None;
            }
            let raw = mac_keychain::load(trimmed).ok()?;
            if let Some(b64) = raw.strip_prefix("b64:") {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b64.trim())
                    .ok()?;
                String::from_utf8(bytes).ok()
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
                return None;
            }
            linux_secret_service::load(trimmed).ok()
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = scope;
            None
        }
    } else {
        // Reject unprefixed plaintext so tampered or legacy unencrypted values
        // can never masquerade as scoped encrypted secrets.
        let _ = scope;
        None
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
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    pub fn protect(data: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, String> {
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
            return Err("CryptProtectData failed".into());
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
            return Err("CryptUnprotectData failed".into());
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
        assert_eq!(unprotect_scoped_secret("ext.a", "raw-plaintext"), None);
    }
}
