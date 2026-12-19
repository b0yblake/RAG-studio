//! Protecting the device's tokens at rest with DPAPI (`CryptProtectData`),
//! bound to the current Windows account. The binding id is the extra
//! entropy, so a blob copied under another binding's name does not open.
//! Only the Windows account that wrote a blob can read it back; the plain
//! tokens never touch the disk.

/// Every DPAPI blob starts with version 1 and the provider GUID
/// `df9d8cd0-1501-11d1-8c7a-00c04fc297eb`.
pub const DPAPI_HEADER: [u8; 20] = [
    0x01, 0x00, 0x00, 0x00, 0xd0, 0x8c, 0x9d, 0xdf, 0x01, 0x15, 0xd1, 0x11, 0x8c, 0x7a, 0x00, 0xc0,
    0x4f, 0xc2, 0x97, 0xeb,
];

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    fn blob(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB, String> {
        Ok(CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(bytes.len()).map_err(|_| "secret too large".to_owned())?,
            // DPAPI only reads input blobs.
            pbData: bytes.as_ptr().cast_mut(),
        })
    }

    /// Copies DPAPI's output and frees it (zeroing it first).
    fn take(out: &CRYPT_INTEGER_BLOB) -> Vec<u8> {
        if out.pbData.is_null() {
            return Vec::new();
        }
        let len = usize::try_from(out.cbData).unwrap_or(0);
        // SAFETY: DPAPI returned `cbData` bytes at `pbData`, allocated with
        // LocalAlloc; they are copied, wiped and freed exactly once here.
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, len).to_vec();
            std::ptr::write_bytes(out.pbData, 0, len);
            LocalFree(out.pbData.cast());
            bytes
        }
    }

    pub fn protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let input = blob(plain)?;
        let extra = blob(entropy)?;
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: the input blobs point at live slices for the duration of
        // the call; `out` receives a LocalAlloc buffer that `take` frees.
        let ok = unsafe {
            CryptProtectData(
                &input,
                std::ptr::null(),
                &extra,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(format!(
                "DPAPI could not protect the credential ({})",
                std::io::Error::last_os_error()
            ));
        }
        Ok(take(&out))
    }

    pub fn unprotect(sealed: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        let input = blob(sealed)?;
        let extra = blob(entropy)?;
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: as in `protect`; no description is requested.
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                &extra,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(format!(
                "DPAPI could not open the stored credential: another Windows account, another binding or a damaged file ({})",
                std::io::Error::last_os_error()
            ));
        }
        Ok(take(&out))
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn protect(_plain: &[u8], _entropy: &[u8]) -> Result<Vec<u8>, String> {
        Err("credentials are protected with DPAPI, available on Windows only".into())
    }

    pub fn unprotect(_sealed: &[u8], _entropy: &[u8]) -> Result<Vec<u8>, String> {
        Err("credentials are protected with DPAPI, available on Windows only".into())
    }
}

/// Seals `plain` for the current Windows account; `entropy` must be given
/// again to open it.
pub fn protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
    imp::protect(plain, entropy)
}

pub fn unprotect(sealed: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
    imp::unprotect(sealed, entropy)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_secret_opens_only_with_its_entropy_and_never_shows_in_clear() {
        let secret = b"rgd_a_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let sealed = protect(secret, b"binding-1").expect("protect");
        assert!(sealed.starts_with(&DPAPI_HEADER), "not a DPAPI blob");
        assert!(
            !sealed.windows(6).any(|w| w == b"rgd_a_"),
            "the token prefix is visible"
        );
        assert!(!sealed.windows(16).any(|w| w == &secret[6..22]));
        assert_eq!(unprotect(&sealed, b"binding-1").expect("unprotect"), secret);
        assert!(unprotect(&sealed, b"binding-2").is_err(), "wrong entropy");
        let mut damaged = sealed.clone();
        if let Some(last) = damaged.last_mut() {
            *last ^= 0xff;
        }
        assert!(unprotect(&damaged, b"binding-1").is_err(), "damaged blob");
    }
}
