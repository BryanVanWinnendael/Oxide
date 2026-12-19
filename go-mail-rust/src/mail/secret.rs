//! Password protection for the config file, compatible with the Go app:
//! Windows DPAPI (current user) blobs stored as "dpapi:" + base64. Values
//! without the prefix are legacy plain-text passwords and pass through.
//! Nothing is written to any system store.

use base64::Engine;

const PREFIX: &str = "dpapi:";

/// Encrypts a password for saving; falls back to the plain value when
/// DPAPI is unavailable, as Go did.
pub fn encrypt_secret(plain: &str) -> String {
    if plain.is_empty() {
        return String::new();
    }
    match dpapi::protect(plain.as_bytes()) {
        Some(blob) => format!("{PREFIX}{}", base64::engine::general_purpose::STANDARD.encode(blob)),
        None => plain.to_string(),
    }
}

/// Decrypts a saved password; "" when it cannot be decrypted.
pub fn decrypt_secret(stored: &str) -> String {
    let Some(b64) = stored.strip_prefix(PREFIX) else {
        return stored.to_string();
    };
    let Ok(blob) = base64::engine::general_purpose::STANDARD.decode(b64) else {
        return String::new();
    };
    if blob.is_empty() {
        return String::new();
    }
    dpapi::unprotect(&blob)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

#[cfg(windows)]
mod dpapi {
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData,
    };

    fn call(data: &[u8], protect: bool) -> Option<Vec<u8>> {
        if data.is_empty() {
            return None;
        }
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: ptr::null_mut() };
        // SAFETY: input points at live bytes for the call; on success the
        // system allocates out.pbData, which is copied and then freed.
        unsafe {
            let ok = if protect {
                CryptProtectData(&input, ptr::null(), ptr::null(), ptr::null(), ptr::null(), 0, &mut out)
            } else {
                CryptUnprotectData(&input, ptr::null_mut(), ptr::null(), ptr::null(), ptr::null(), 0, &mut out)
            };
            if ok == 0 || out.pbData.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData as _);
            Some(v)
        }
    }

    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        call(data, true)
    }

    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        call(data, false)
    }
}

#[cfg(not(windows))]
mod dpapi {
    pub fn protect(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub fn unprotect(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_and_empty() {
        assert_eq!(encrypt_secret(""), "");
        assert_eq!(decrypt_secret(""), "");
        assert_eq!(decrypt_secret("plain-pass"), "plain-pass");
        assert_eq!(decrypt_secret("dpapi:!!notbase64"), "");
        assert_eq!(decrypt_secret("dpapi:AAAA"), "");
    }

    /// DPAPI only transforms bytes in memory; it stores nothing.
    #[cfg(windows)]
    #[test]
    fn dpapi_round_trip() {
        let enc = encrypt_secret("hünter2 pass");
        assert!(enc.starts_with("dpapi:"), "{enc}");
        assert_eq!(decrypt_secret(&enc), "hünter2 pass");
    }
}
