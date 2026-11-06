//! `%LOCALAPPDATA%\InstaConvert\` (override: `INSTACONVERT_DATA_DIR`). Never moved or renamed.
//! The Store (MSIX) build uses the package's `LocalCache` instead ([`crate::store::data_dir`]).

use std::io::Read as _;
use std::path::{Path, PathBuf};

use model::ids;

/// Largest settings.json this process reads.
pub const MAX_SETTINGS_FILE: u64 = 64 * 1024;
/// Largest history index this process reads (200 items with long file names fit well inside).
pub const MAX_HISTORY_FILE: u64 = 1024 * 1024;
/// Largest crash report this process reads.
pub const MAX_CRASH_FILE: u64 = 64 * 1024;

/// A small file of the data folder, or `None` when it is missing, unreadable or over `max`
/// bytes. In a package the sandboxed worker can reach this folder (known limit, `--selftest`),
/// so what is read from it must not cost this process unbounded memory.
pub fn read_capped(path: &Path, max: u64) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(max.saturating_add(1)).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 <= max).then_some(buf)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_over_the_cap_is_not_read() {
        let d = std::env::temp_dir().join(format!("ic-capped-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("f.json");
        std::fs::write(&p, vec![b'x'; 10]).unwrap();
        assert_eq!(read_capped(&p, 10).map(|b| b.len()), Some(10));
        assert_eq!(read_capped(&p, 9), None);
        assert_eq!(read_capped(&d.join("missing"), 10), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
