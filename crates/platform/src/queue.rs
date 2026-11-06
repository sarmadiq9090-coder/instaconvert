//! Files handed to the app by Explorer, "Open with", the command line or a
//! later launch (through [`crate::pipe`]). Everything here is untrusted
//! input (another process chose these strings), so each path is checked:
//!
//! - absolute (relative ones are resolved against the sender's folder),
//!   exists, and is a regular file with an allowed extension or a folder
//!   (batch);
//! - no UNC / device paths (`\\server\share`, `\\?\UNC\…`, `\\.\…`), also
//!   after canonicalisation (a mapped network drive resolves to UNC);
//! - no symbolic links or junctions (OneDrive placeholders are fine: they
//!   are not name surrogates);
//! - at most [`MAX_FILE_BYTES`] each, [`MAX_FILES`] in all, no duplicates.
//!
//! The main process only reads the bytes; parsing happens in the worker.

use std::path::{Path, PathBuf};

/// Extensions the converter reads (lower case). Keep in step with
/// `packaging/msix/AppxManifest.xml` (a test checks).
pub const EXTENSIONS: &[&str] = &["pdf", "png", "jpg", "jpeg"];
pub const MAX_FILES: usize = 1000;
pub const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Folder depth searched in a batch folder.
pub const MAX_DEPTH: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    File,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Accepted {
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reject {
    Empty,
    Relative,
    NotFound,
    Network,
    Link,
    Extension,
    TooBig,
    Duplicate,
    TooMany,
}

/// UNC, device and `\\?\UNC\` paths (string test, before touching the disk).
pub fn is_network_or_device(p: &str) -> bool {
    let p = p.replace('/', "\\");
    if let Some(rest) = p.strip_prefix("\\\\?\\") {
        // \\?\C:\x is a local verbatim path; \\?\UNC\… and \\?\Volume{…} are not plain files.
        let b = rest.as_bytes();
        return !(b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\');
    }
    p.starts_with("\\\\")
}

/// `\\?\C:\x` → `C:\x` (canonicalize() returns verbatim paths on Windows).
pub fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix("\\\\?\\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest.to_string()),
        _ => p,
    }
}

pub fn has_allowed_extension(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Check every raw path; `cwd` resolves relative ones (the sender's folder).
pub fn sanitize(raw: &[String], cwd: Option<&Path>) -> (Vec<Accepted>, Vec<(String, Reject)>) {
    let mut ok = Vec::new();
    let mut bad = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for r in raw.iter().take(MAX_FILES * 2) {
        match check(r, cwd) {
            Ok(a) => {
                let key = a.path.to_string_lossy().to_lowercase();
                if ok.len() >= MAX_FILES {
                    bad.push((r.clone(), Reject::TooMany));
                } else if seen.insert(key) {
                    ok.push(a);
                } else {
                    bad.push((r.clone(), Reject::Duplicate));
                }
            }
            Err(e) => bad.push((r.clone(), e)),
        }
    }
    (ok, bad)
}

fn check(raw: &str, cwd: Option<&Path>) -> Result<Accepted, Reject> {
    let s = raw.trim().trim_matches('"');
    if s.is_empty() || s.chars().any(char::is_control) {
        return Err(Reject::Empty);
    }
    if is_network_or_device(s) {
        return Err(Reject::Network);
    }
    let p = Path::new(s);
    let p = if p.is_absolute() {
        p.to_path_buf()
    } else {
        match cwd {
            Some(c) if c.is_absolute() && !is_network_or_device(&c.to_string_lossy()) => c.join(p),
            _ => return Err(Reject::Relative),
        }
    };
    let meta = std::fs::symlink_metadata(&p).map_err(|_| Reject::NotFound)?;
    if meta.file_type().is_symlink() {
        return Err(Reject::Link);
    }
    let canon = std::fs::canonicalize(&p).map_err(|_| Reject::NotFound)?;
    if is_network_or_device(&canon.to_string_lossy()) {
        return Err(Reject::Network);
    }
    let canon = strip_verbatim(canon);
    if meta.is_dir() {
        return Ok(Accepted { path: canon, kind: Kind::Folder, size: 0 });
    }
    if !meta.is_file() {
        return Err(Reject::NotFound);
    }
    if !has_allowed_extension(&canon) {
        return Err(Reject::Extension);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(Reject::TooBig);
    }
    Ok(Accepted { path: canon, kind: Kind::File, size: meta.len() })
}

/// The convertible files in a batch folder (sorted, links skipped, capped).
pub fn expand_folder(dir: &Path) -> Vec<Accepted> {
    fn walk(d: &Path, depth: usize, out: &mut Vec<Accepted>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if out.len() >= MAX_FILES {
                return;
            }
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() && depth < MAX_DEPTH {
                walk(&p, depth + 1, out);
            } else if ft.is_file() && has_allowed_extension(&p) {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                if size > 0 && size <= MAX_FILE_BYTES {
                    out.push(Accepted { path: p, kind: Kind::File, size });
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, 0, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One folder per test: tests run in parallel.
    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ic-queue-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("batch/sub")).unwrap();
        for f in ["a.pdf", "b.PNG", "notes.txt", "batch/1.jpg", "batch/sub/2.jpeg", "batch/skip.exe"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        d
    }

    #[test]
    fn network_and_device_paths() {
        for p in [r"\\server\share\a.pdf", r"\\?\UNC\server\share\a.pdf", r"\\.\PhysicalDrive0", "//server/share/a.pdf", r"\\?\Volume{x}\a.pdf"] {
            assert!(is_network_or_device(p), "{p}");
        }
        for p in [r"C:\a.pdf", r"\\?\C:\a.pdf", "/tmp/a.pdf", "a.pdf"] {
            assert!(!is_network_or_device(p), "{p}");
        }
        assert_eq!(strip_verbatim(PathBuf::from(r"\\?\C:\x\y.pdf")), PathBuf::from(r"C:\x\y.pdf"));
        assert_eq!(strip_verbatim(PathBuf::from(r"\\?\UNC\s\x")), PathBuf::from(r"\\?\UNC\s\x"));
    }

    #[test]
    fn sanitize_accepts_only_safe_paths() {
        let d = tmp("sanitize");
        let a = d.join("a.pdf").display().to_string();
        let raw = vec![
            a.clone(),
            format!("\"{}\"", d.join("b.PNG").display()),
            "a.pdf".into(), // relative: resolved against cwd → duplicate of the first
            d.join("notes.txt").display().to_string(),
            d.join("missing.pdf").display().to_string(),
            d.join("batch").display().to_string(),
            r"\\server\share\x.pdf".into(),
            "".into(),
        ];
        let (ok, bad) = sanitize(&raw, Some(&d));
        assert_eq!(ok.len(), 3, "{ok:?}");
        assert_eq!(ok[2].kind, Kind::Folder);
        let reasons: Vec<Reject> = bad.iter().map(|b| b.1).collect();
        assert_eq!(reasons, [Reject::Duplicate, Reject::Extension, Reject::NotFound, Reject::Network, Reject::Empty]);
        let (_, bad) = sanitize(&["a.pdf".into()], None);
        assert_eq!(bad[0].1, Reject::Relative);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_refused() {
        let d = tmp("links");
        let l = d.join("link.pdf");
        std::os::unix::fs::symlink(d.join("a.pdf"), &l).unwrap();
        let (ok, bad) = sanitize(&[l.display().to_string()], None);
        assert!(ok.is_empty());
        assert_eq!(bad[0].1, Reject::Link);
        std::os::unix::fs::symlink(d.join("batch"), d.join("batch/sub/loop")).unwrap();
        let files: Vec<String> = expand_folder(&d.join("batch")).iter().map(|a| a.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(files, ["1.jpg", "2.jpeg"]);
    }
}
