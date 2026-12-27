//! Windows DPAPI (current user) protection for the GitHub token, stored as
//! "dpapi:" + base64 like Oxide Mail's passwords. Unlike there, a value that
//! cannot be protected is refused: a token is never written in plain text.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

const PREFIX: &str = "dpapi:";

pub fn protect(plain: &str) -> Option<String> {
    dpapi::call(plain.as_bytes(), true).map(|blob| format!("{PREFIX}{}", STANDARD.encode(blob)))
}

pub fn unprotect(stored: &str) -> Option<String> {
    let blob = STANDARD.decode(stored.strip_prefix(PREFIX)?).ok()?;
    String::from_utf8(dpapi::call(&blob, false)?).ok()
}

#[cfg(windows)]
mod dpapi {
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData};

    pub fn call(data: &[u8], protect: bool) -> Option<Vec<u8>> {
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
}

#[cfg(not(windows))]
mod dpapi {
    pub fn call(_: &[u8], _: bool) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_garbage() {
        let enc = protect("test-token").unwrap();
        assert!(enc.starts_with(PREFIX) && !enc.contains("test-token"));
        assert_eq!(unprotect(&enc).as_deref(), Some("test-token"));
        assert_eq!(unprotect("test-token"), None);
        assert_eq!(unprotect("dpapi:AAAA"), None);
        assert_eq!(protect(""), None);
    }
}
