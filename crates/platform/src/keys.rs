//! The user's API keys at rest: `<data folder>\keys\<name>.key`, protected with DPAPI (user
//! scope). Only this Windows user on this PC can read them. No plain-text fallback: where DPAPI
//! is missing, storing fails. Errors carry no detail, so a key cannot slip into a message.

use std::path::PathBuf;
use std::sync::Arc;

use crate::http::{Secret, wipe};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    /// No protection on this system: nothing was stored.
    Unavailable,
    /// The stored file cannot be opened (another user, another PC, damaged).
    Unreadable,
    Io,
    BadName,
}

pub trait Protector: Send + Sync {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, KeyError>;
    fn unprotect(&self, blob: &[u8]) -> Result<Vec<u8>, KeyError>;
}

/// DPAPI, user scope.
pub struct Dpapi;

#[cfg(windows)]
mod win {
    use super::KeyError;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};

    /// Ties a blob to this use: another program's plain CryptUnprotectData call does not open it.
    const ENTROPY: &[u8] = b"FastKiwi.InstaConvert.online-key.v1";

    fn blob(b: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 }
    }

    pub fn protect(plain: &[u8]) -> Result<Vec<u8>, KeyError> {
        let (input, entropy) = (blob(plain), blob(ENTROPY));
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        unsafe {
            if CryptProtectData(&input, std::ptr::null(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
                return Err(KeyError::Unavailable);
            }
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData as _);
            Ok(v)
        }
    }

    pub fn unprotect(sealed: &[u8]) -> Result<Vec<u8>, KeyError> {
        let (input, entropy) = (blob(sealed), blob(ENTROPY));
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        unsafe {
            if CryptUnprotectData(&input, std::ptr::null_mut(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
                return Err(KeyError::Unreadable);
            }
            let s = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
            let v = s.to_vec();
            super::wipe(s);
            LocalFree(out.pbData as _);
            Ok(v)
        }
    }
}

impl Protector for Dpapi {
    #[cfg(windows)]
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, KeyError> {
        win::protect(plain)
    }
    #[cfg(windows)]
    fn unprotect(&self, blob: &[u8]) -> Result<Vec<u8>, KeyError> {
        win::unprotect(blob)
    }
    #[cfg(not(windows))]
    fn protect(&self, _: &[u8]) -> Result<Vec<u8>, KeyError> {
        Err(KeyError::Unavailable)
    }
    #[cfg(not(windows))]
    fn unprotect(&self, _: &[u8]) -> Result<Vec<u8>, KeyError> {
        Err(KeyError::Unavailable)
    }
}

pub struct Store {
    dir: PathBuf,
    protector: Arc<dyn Protector>,
}

impl Store {
    pub fn open(dir: PathBuf) -> Self {
        Self { dir, protector: Arc::new(Dpapi) }
    }
    /// Another protector (only tests on a system without DPAPI).
    #[doc(hidden)]
    pub fn with_protector(dir: PathBuf, protector: Arc<dyn Protector>) -> Self {
        Self { dir, protector }
    }
    fn path(&self, name: &str) -> Result<PathBuf, KeyError> {
        if name.is_empty() || name.len() > 32 || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
            return Err(KeyError::BadName);
        }
        Ok(self.dir.join(format!("{name}.key")))
    }
    pub fn has(&self, name: &str) -> bool {
        self.path(name).is_ok_and(|p| p.is_file())
    }
    pub fn set(&self, name: &str, key: &Secret) -> Result<(), KeyError> {
        let p = self.path(name)?;
        let sealed = self.protector.protect(key.expose().as_bytes())?;
        std::fs::create_dir_all(&self.dir).map_err(|_| KeyError::Io)?;
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, sealed).map_err(|_| KeyError::Io)?;
        std::fs::rename(&tmp, &p).map_err(|_| {
            let _ = std::fs::remove_file(&tmp);
            KeyError::Io
        })
    }
    pub fn get(&self, name: &str) -> Result<Option<Secret>, KeyError> {
        let p = self.path(name)?;
        let sealed = match std::fs::read(&p) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(KeyError::Io),
        };
        let mut plain = self.protector.unprotect(&sealed)?;
        let s = String::from_utf8(plain.clone()).map_err(|_| KeyError::Unreadable);
        wipe(&mut plain);
        s.map(|k| Some(Secret::new(k)))
    }
    pub fn delete(&self, name: &str) -> Result<(), KeyError> {
        match std::fs::remove_file(self.path(name)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(KeyError::Io),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "synthetic-test-key-0123456789";

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ic-keys-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trip_and_nothing_plain_on_disk() {
        let d = dir("rt");
        let s = Store::open(d.clone());
        assert!(!s.has("azure"));
        assert!(s.get("azure").unwrap().is_none());
        s.set("azure", &Secret::new(KEY.into())).unwrap();
        assert!(s.has("azure"));
        assert_eq!(s.get("azure").unwrap().unwrap().expose(), KEY);
        let disk = std::fs::read(d.join("azure.key")).unwrap();
        assert!(!disk.windows(KEY.len()).any(|w| w == KEY.as_bytes()), "the key is not on disk in plain");
        // UTF-16 too.
        let wide: Vec<u8> = KEY.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert!(!disk.windows(wide.len()).any(|w| w == wide));
        s.delete("azure").unwrap();
        assert!(!s.has("azure"));
        s.delete("azure").unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_damaged_or_foreign_file_is_a_typed_error() {
        let d = dir("bad");
        let s = Store::open(d.clone());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("gemini.key"), b"not a dpapi blob").unwrap();
        assert_eq!(s.get("gemini").err(), Some(KeyError::Unreadable));
    }

    #[cfg(not(windows))]
    #[test]
    fn without_dpapi_nothing_is_stored() {
        let d = dir("none");
        let s = Store::open(d.clone());
        assert_eq!(s.set("azure", &Secret::new(KEY.into())).err(), Some(KeyError::Unavailable));
        assert!(!d.join("azure.key").exists());
    }

    #[test]
    fn names_cannot_walk_out_of_the_folder() {
        let s = Store::open(dir("names"));
        for n in ["../x", "a/b", "a\\b", "", "A", "x.y"] {
            assert_eq!(s.get(n).err(), Some(KeyError::BadName), "{n}");
        }
    }
}
