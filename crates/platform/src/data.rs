//! `%LOCALAPPDATA%\InstaConvert\` (override: `INSTACONVERT_DATA_DIR`). Never moved or renamed.
//! The Store (MSIX) build uses the package's `LocalCache` instead ([`crate::store::data_dir`]).

use std::path::PathBuf;

use model::ids;

#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
    pub settings: PathBuf,
    pub history: PathBuf,
    pub crash: PathBuf,
    pub webview: PathBuf,
    pub models: PathBuf,
    /// Default export folder: Documents\InstaConvert.
    pub exports: PathBuf,
}

impl Paths {
    pub fn resolve() -> std::io::Result<Self> {
        let root = match std::env::var_os(ids::DATA_ENV) {
            Some(p) if !p.is_empty() => PathBuf::from(p),
            _ => crate::store::data_dir().unwrap_or_else(|| local_app_data().join(ids::DATA_DIR)),
        };
        let exports = match std::env::var_os(ids::DATA_ENV) {
            Some(p) if !p.is_empty() => PathBuf::from(p).join("exports"),
            _ => documents().unwrap_or_else(|| root.clone()).join(ids::DATA_DIR),
        };
        let p = Self {
            settings: root.join("settings.json"),
            history: root.join("history"),
            crash: root.join("crash"),
            webview: root.join("webview"),
            models: root.join("models"),
            exports,
            root,
        };
        for d in [&p.root, &p.history, &p.crash] {
            std::fs::create_dir_all(d)?;
        }
        Ok(p)
    }
}

fn local_app_data() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"));
    base.unwrap_or_else(std::env::temp_dir)
}

/// The user's Documents folder (follows OneDrive/folder redirection on Windows).
fn documents() -> Option<PathBuf> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};
        let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
        if SHGetKnownFolderPath(&FOLDERID_Documents, 0, std::ptr::null_mut(), &mut p) != 0 || p.is_null() {
            return None;
        }
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        CoTaskMemFree(p as _);
        Some(PathBuf::from(s))
    }
    #[cfg(not(windows))]
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents"))
}
