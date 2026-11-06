//! Downloadable models ("local, high accuracy" mode): data, not code.
//!
//! The catalogue is the `models` list of the signed manifest of THIS version
//! (`releases/download/v<version>/instaconvert-manifest.json` + `.minisig`, or
//! `INSTACONVERT_UPDATE_FEED`), so the Store build has it too (no updater
//! needed). Each file downloads resumably to `<data>\models\<path>`, is
//! size- and sha256-checked, and only then appears under its name. The
//! worker (AppContainer) is granted read access to the models folder.
//!
//! Engines should still pass the expected sha256 to the worker and refuse a
//! file whose hash differs (another same-user process could replace it).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::fetch::{self, FetchError, Transport};
use crate::signed::{self, ModelEntry};

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub id: String,
    pub size: u64,
    pub licence: String,
    pub mode: Option<String>,
    pub installed: bool,
    /// Bytes of an interrupted download (resumable).
    pub partial: u64,
}

pub fn manifest_urls() -> (String, String) {
    match std::env::var(fetch::FEED_ENV).ok().filter(|v| !v.trim().is_empty()) {
        Some(u) => (u.clone(), format!("{u}.minisig")),
        None => {
            let base = format!("https://github.com/{}/releases/download/v{}/", model::ids::REPO, crate::version::CURRENT);
            (format!("{base}{}", signed::MANIFEST_ASSET), format!("{base}{}", signed::SIG_ASSET))
        }
    }
}

/// The signature-checked model list for this version.
pub fn catalogue(t: &dyn Transport) -> Result<Vec<ModelEntry>, CatalogueError> {
    let keys = signed::trusted_keys();
    if keys.is_empty() {
        return Err(CatalogueError::Signed(signed::Error::NoTrustedKey));
    }
    let (m, s) = manifest_urls();
    let bytes = fetch::get_capped(t, &m, signed::MAX_MANIFEST_BYTES).map_err(CatalogueError::Fetch)?;
    let sig = fetch::get_capped(t, &s, signed::MAX_SIG_BYTES).map_err(CatalogueError::Fetch)?;
    let sig = String::from_utf8_lossy(&sig);
    let man = signed::verify(&bytes, &sig, &keys).map_err(CatalogueError::Signed)?;
    // Without a dev feed, the manifest must be this exact version's.
    if !fetch::dev_feed_active() && man.version != crate::version::CURRENT {
        return Err(CatalogueError::Signed(signed::Error::Invalid(format!("manifest for {} in the v{} release", man.version, crate::version::CURRENT))));
    }
    Ok(man.models)
}

#[derive(Debug)]
pub enum CatalogueError {
    Signed(signed::Error),
    Fetch(FetchError),
}

impl std::fmt::Display for CatalogueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CatalogueError::Signed(e) => write!(f, "{e}"),
            CatalogueError::Fetch(e) => write!(f, "{e}"),
        }
    }
}

/// Remembered hashes (path → size, mtime, sha256), so multi-GB files are not
/// re-hashed on every status call.
#[derive(Default, Serialize, Deserialize)]
struct Index(BTreeMap<String, (u64, u64, String)>);

fn index_path(dir: &Path) -> PathBuf {
    dir.join(".hashes.json")
}

fn load(dir: &Path) -> Index {
    std::fs::read(index_path(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(dir: &Path, i: &Index) {
    let _ = std::fs::write(index_path(dir), serde_json::to_vec(i).unwrap_or_default());
}

fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

/// Is `m` on disk with the right size and hash?
pub fn is_installed(dir: &Path, m: &ModelEntry) -> bool {
    let p = dir.join(&m.path);
    let Ok(meta) = std::fs::metadata(&p) else { return false };
    if meta.len() != m.size {
        return false;
    }
    let mut idx = load(dir);
    let mt = mtime(&p);
    if let Some((s, t, h)) = idx.0.get(&m.path)
        && *s == m.size
        && *t == mt
    {
        return *h == m.sha256;
    }
    let Ok(h) = fetch::sha256_file(&p) else { return false };
    let ok = h == m.sha256;
    idx.0.insert(m.path.clone(), (m.size, mt, h));
    save(dir, &idx);
    ok
}

pub fn status(dir: &Path, list: &[ModelEntry]) -> Vec<Status> {
    list.iter()
        .map(|m| Status {
            id: m.id.clone(),
            size: m.size,
            licence: m.licence.clone(),
            mode: m.mode.clone(),
            installed: is_installed(dir, m),
            partial: std::fs::metadata(fetch::part_path(&dir.join(&m.path))).map(|x| x.len()).unwrap_or(0),
        })
        .collect()
}

/// Download (or resume) one model, then let the worker read the folder.
pub fn download(t: &dyn Transport, dir: &Path, m: &ModelEntry, cancel: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<(), FetchError> {
    if !signed::safe_relative_path(&m.path) {
        return Err(FetchError::Mismatch("unsafe path".into()));
    }
    let dest = dir.join(&m.path);
    fetch::download_resumable(t, &m.url, &dest, &m.sha256, m.size, cancel, progress)?;
    let mut idx = load(dir);
    idx.0.insert(m.path.clone(), (m.size, mtime(&dest), m.sha256.clone()));
    save(dir, &idx);
    let _ = crate::sandbox::grant_read_dir(dir);
    Ok(())
}

pub fn remove(dir: &Path, m: &ModelEntry) -> std::io::Result<()> {
    let p = dir.join(&m.path);
    let _ = std::fs::remove_file(fetch::part_path(&p));
    match std::fs::remove_file(&p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_status_remove() {
        let d = std::env::temp_dir().join(format!("ic-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("src.onnx");
        std::fs::write(&src, b"synthetic model bytes\n").unwrap();
        let m = ModelEntry {
            id: "test-model".into(),
            path: "test/model.onnx".into(),
            sha256: signed::sha256_hex(b"synthetic model bytes\n"),
            size: 22,
            url: format!("file:///{}", src.display().to_string().replace('\\', "/").trim_start_matches('/')),
            licence: "Apache-2.0".into(),
            mode: Some("accurate".into()),
        };
        let models = d.join("models");
        assert!(!status(&models, std::slice::from_ref(&m))[0].installed);
        download(&fetch::Default, &models, &m, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert!(status(&models, std::slice::from_ref(&m))[0].installed);
        // A replaced file (same size, new mtime) is re-hashed and refused.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(models.join(&m.path), b"tampered model bytes!\n").unwrap();
        assert!(!is_installed(&models, &m));
        remove(&models, &m).unwrap();
        assert!(!models.join(&m.path).exists());
        let mut bad = m.clone();
        bad.path = "../x.onnx".into();
        assert!(download(&fetch::Default, &models, &bad, &AtomicBool::new(false), &mut |_, _| {}).is_err());
    }
}
