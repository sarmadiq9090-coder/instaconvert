//! Self-update of the portable build from a signed file manifest.
//!
//! 1. **Check** (only when the user asks): the newest GitHub release (pre-releases
//!    included while we are in beta) that carries `instaconvert-manifest.json`
//!    and its `.minisig` and is newer than this build; or the manifest at
//!    `INSTACONVERT_UPDATE_FEED` (tests, CI). The manifest's minisign signature is checked
//!    ([`crate::signed`], fails closed without a trusted key) and compared
//!    with the files on disk by sha256: only changed files are downloaded.
//! 2. **Stage**: every changed file goes to `.update\<version>\<path>` next to
//!    the exe, resumable, size- and sha256-checked.
//! 3. **Swap**: a journal (`.update\journal.json`) is written, each old file is
//!    moved to `.update\old\` (Windows allows renaming a running exe or a
//!    loaded DLL) and the staged one moved in. Any failure rolls back. The new
//!    exe starts with `--after-update`, which deletes `.update\`. A crash in
//!    the middle is rolled back by [`recover`] at the next start.
//!
//! Compiled only with the `updater` feature (portable build). The Store
//! build has none of this; [`enabled`] also refuses when packaged.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::fetch::{self, FetchError, Transport};
use crate::signed::{self, FileEntry, Manifest};
use crate::version;

pub const AFTER_UPDATE_ARG: &str = "--after-update";
pub const WORK_DIR: &str = ".update";
const MAX_API_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug)]
pub enum Error {
    /// Store build, packaged, or no trusted key.
    Disabled(&'static str),
    Signed(signed::Error),
    Fetch(FetchError),
    Io(std::io::Error),
    /// Another install (this process or another one) is running, or an
    /// interrupted one still has to be recovered.
    Busy,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Disabled(why) => f.write_str(why),
            Error::Signed(e) => write!(f, "{e}"),
            Error::Fetch(e) => write!(f, "{e}"),
            Error::Io(e) => write!(f, "{e}"),
            Error::Busy => f.write_str("another update is being installed; try again when it has finished"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// A short code for the UI.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Disabled(_) => "disabled",
            Error::Signed(signed::Error::NoTrustedKey) => "no_key",
            Error::Signed(_) => "signature",
            Error::Fetch(FetchError::Mismatch(_)) => "signature",
            Error::Fetch(_) => "network",
            Error::Io(_) => "io",
            Error::Busy => "busy",
        }
    }
}

impl From<FetchError> for Error {
    fn from(e: FetchError) -> Self {
        Error::Fetch(e)
    }
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
impl From<signed::Error> for Error {
    fn from(e: signed::Error) -> Self {
        Error::Signed(e)
    }
}

/// Whether this build may update itself, and why not.
pub fn enabled() -> Result<(), Error> {
    if !cfg!(feature = "updater") {
        return Err(Error::Disabled("this is the Store build: updates come from Microsoft Store"));
    }
    if crate::store::is_packaged() {
        return Err(Error::Disabled("packaged (MSIX): updates come from Microsoft Store"));
    }
    if signed::trusted_keys().is_empty() {
        return Err(Error::Signed(signed::Error::NoTrustedKey));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct Available {
    pub version: String,
    /// Files whose sha256 differs from the installed ones.
    pub changes: Vec<FileEntry>,
    pub download_bytes: u64,
    #[serde(skip)]
    pub manifest: Manifest,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// (manifest url, signature url) of the newest release newer than `current`.
fn pick_release(json: &[u8], current: &str) -> Option<(String, String, String)> {
    let list: Vec<GhRelease> = serde_json::from_slice(json).ok()?;
    let mut best: Option<(version::Version, String, String, String)> = None;
    for r in list.into_iter().filter(|r| !r.draft) {
        let Some(v) = version::Version::parse(&r.tag_name) else { continue };
        if !version::is_newer(&r.tag_name, current) {
            continue;
        }
        let url = |n: &str| r.assets.iter().find(|a| a.name == n).map(|a| a.browser_download_url.clone());
        let (Some(m), Some(s)) = (url(signed::MANIFEST_ASSET), url(signed::SIG_ASSET)) else { continue };
        if best.as_ref().is_none_or(|b| v > b.0) {
            best = Some((v, r.tag_name.clone(), m, s));
        }
    }
    best.map(|b| (b.1, b.2, b.3))
}

/// Fetch and verify the manifest at `url` (+ `.minisig`).
pub fn fetch_manifest(t: &dyn Transport, url: &str, sig_url: &str) -> Result<Manifest, Error> {
    let keys = signed::trusted_keys();
    if keys.is_empty() {
        return Err(Error::Signed(signed::Error::NoTrustedKey));
    }
    let bytes = fetch::get_capped(t, url, signed::MAX_MANIFEST_BYTES)?;
    let sig = fetch::get_capped(t, sig_url, signed::MAX_SIG_BYTES)?;
    let sig = String::from_utf8(sig).map_err(|_| Error::Signed(signed::Error::Signature("not text".into())))?;
    Ok(signed::verify(&bytes, &sig, &keys)?)
}

/// Is there a newer version? `Ok(None)`: up to date (or no signed release yet).
pub fn check(t: &dyn Transport, exe_dir: &Path) -> Result<Option<Available>, Error> {
    enabled()?;
    let (murl, surl) = match std::env::var(fetch::FEED_ENV).ok().filter(|v| !v.trim().is_empty()) {
        Some(u) => (u.clone(), format!("{u}.minisig")),
        None => {
            let api = format!("https://api.github.com/repos/{}/releases?per_page=10", model::ids::REPO);
            let json = fetch::get_capped(t, &api, MAX_API_BYTES)?;
            match pick_release(&json, version::CURRENT) {
                Some((_tag, m, s)) => (m, s),
                None => return Ok(None),
            }
        }
    };
    let m = fetch_manifest(t, &murl, &surl)?;
    plan(m, exe_dir)
}

/// The changed files of a signature-checked manifest, or `None` if it is not newer.
pub fn plan(m: Manifest, exe_dir: &Path) -> Result<Option<Available>, Error> {
    if !version::is_newer(&m.version, version::CURRENT) {
        return Ok(None);
    }
    if !m.files.iter().any(|f| f.path == model::ids::EXE) {
        return Err(Error::Signed(signed::Error::Invalid("the manifest has no exe".into())));
    }
    let changes: Vec<FileEntry> =
        m.files.iter().filter(|f| fetch::sha256_file(&exe_dir.join(&f.path)).ok().as_deref() != Some(f.sha256.as_str())).cloned().collect();
    let download_bytes = changes.iter().map(|f| f.size).sum();
    Ok(Some(Available { version: m.version.clone(), changes, download_bytes, manifest: m }))
}

/// `.update\<version>`; a version that is not one safe path segment never reaches the disk.
pub fn staging_dir(exe_dir: &Path, version: &str) -> PathBuf {
    let seg = if signed::version_segment_ok(version) { version } else { "invalid-version" };
    exe_dir.join(WORK_DIR).join(seg)
}

/// Held while an install or a recovery runs: an exclusive lock on
/// `<exe dir>\.update.lock`, so two installs (two windows' requests, the CLI
/// while the app runs) never share `.update\`.
pub struct InstallLock {
    _file: std::fs::File,
}

pub fn lock(exe_dir: &Path) -> Result<InstallLock, Error> {
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(exe_dir.join(".update.lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(InstallLock { _file: f }),
        Err(std::fs::TryLockError::WouldBlock) => Err(Error::Busy),
        Err(std::fs::TryLockError::Error(e)) => Err(Error::Io(e)),
    }
}

/// Stage every changed file (resumable), then swap. One install at a time.
pub fn install(t: &dyn Transport, exe_dir: &Path, a: &Available, cancel: &AtomicBool, progress: &mut dyn FnMut(u64, u64)) -> Result<(), Error> {
    enabled()?;
    let lock = lock(exe_dir)?;
    let staged = stage(&lock, t, exe_dir, a, cancel, progress)?;
    verify_staged(a, &staged)?;
    swap(&lock, exe_dir, a, &staged)
}

/// Download every changed file into the staging folder (resumable).
fn stage(
    _lock: &InstallLock,
    t: &dyn Transport,
    exe_dir: &Path,
    a: &Available,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, Error> {
    if journal_path(exe_dir).exists() {
        return Err(Error::Busy); // an interrupted swap is not recovered yet: never touch its backup
    }
    let dir = staging_dir(exe_dir, &a.version);
    std::fs::create_dir_all(&dir)
        .map_err(|e| Error::Io(std::io::Error::new(e.kind(), format!("the app folder is not writable ({e}); download the new version from the website"))))?;
    let total = a.download_bytes;
    let mut done = 0u64;
    for f in &a.changes {
        let dest = dir.join(&f.path);
        if fetch::sha256_file(&dest).ok().as_deref() != Some(f.sha256.as_str()) {
            fetch::download_resumable(t, &f.url, &dest, &f.sha256, f.size, cancel, &mut |h, _| progress(done + h, total))?;
        }
        done += f.size;
        progress(done, total);
    }
    Ok(dir)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JFile {
    path: String,
    /// sha256 of the file this swap moved aside (`None`: the file is new).
    old_sha256: Option<String>,
    /// sha256 of the file this swap put in place.
    new_sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    version: String,
    files: Vec<JFile>,
    done: bool,
}

/// What [`recover`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recovery {
    Nothing,
    /// A finished update was cleaned up (the `--after-update` start).
    Updated(String),
    /// An interrupted swap was undone. `restart`: the running exe was replaced
    /// by the restored one, so the app must restart to run it.
    RolledBack {
        restart: bool,
    },
}

fn journal_path(exe_dir: &Path) -> PathBuf {
    exe_dir.join(WORK_DIR).join("journal.json")
}

/// Written in full and flushed to the disk before it replaces the old one: files move only
/// once a power cut can no longer leave an empty journal behind them.
fn write_journal(exe_dir: &Path, j: &Journal) -> std::io::Result<()> {
    use std::io::Write;
    let p = journal_path(exe_dir);
    let tmp = p.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec(j).map_err(std::io::Error::other)?)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, p)
}

/// Everything staged must still match before we touch the app.
fn verify_staged(a: &Available, staged: &Path) -> Result<(), Error> {
    for f in &a.changes {
        if fetch::sha256_file(&staged.join(&f.path)).ok().as_deref() != Some(f.sha256.as_str()) {
            return Err(Error::Fetch(FetchError::Mismatch(f.path.clone())));
        }
    }
    Ok(())
}

/// Swap the staged files in. On error everything is put back; if putting
/// back fails too, the journal stays (done = false) so the next start retries.
fn swap(_lock: &InstallLock, exe_dir: &Path, a: &Available, staged: &Path) -> Result<(), Error> {
    if journal_path(exe_dir).exists() {
        return Err(Error::Busy);
    }
    let old = exe_dir.join(WORK_DIR).join("old");
    let _ = std::fs::remove_dir_all(&old);
    std::fs::create_dir_all(&old)?;
    let files = a
        .changes
        .iter()
        .map(|f| JFile { path: f.path.clone(), old_sha256: fetch::sha256_file(&exe_dir.join(&f.path)).ok(), new_sha256: f.sha256.clone() })
        .collect();
    let j = Journal { version: a.version.clone(), files, done: false };
    write_journal(exe_dir, &j)?;
    let mut started = 0;
    let res = (|| -> std::io::Result<()> {
        for JFile { path, old_sha256, .. } in &j.files {
            let dst = exe_dir.join(path);
            started += 1;
            if old_sha256.is_some() {
                let o = old.join(path);
                if let Some(p) = o.parent() {
                    std::fs::create_dir_all(p)?;
                }
                // Keep the file's permissions (the exec bit on unix development machines).
                if let Ok(m) = std::fs::metadata(&dst) {
                    let _ = std::fs::set_permissions(staged.join(path), m.permissions());
                }
                std::fs::rename(&dst, &o)?;
            }
            if let Some(p) = dst.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::rename(staged.join(path), &dst)?;
        }
        Ok(())
    })();
    if let Err(e) = res {
        if rollback(exe_dir, &j.files[..started]).0 {
            let _ = std::fs::remove_file(journal_path(exe_dir));
        }
        return Err(Error::Io(e));
    }
    write_journal(exe_dir, &Journal { done: true, ..j })?;
    Ok(())
}

/// Move `p` out of the way into `.update\trash\`: a running exe (the new
/// version, during recovery) cannot be deleted or overwritten, but it can be
/// renamed. `true` if `p` is gone.
fn move_aside(exe_dir: &Path, p: &Path) -> bool {
    if !p.exists() {
        return true;
    }
    let trash = exe_dir.join(WORK_DIR).join("trash");
    let _ = std::fs::create_dir_all(&trash);
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let name = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    std::fs::rename(p, trash.join(format!("{n}-{name}"))).is_ok() || std::fs::remove_file(p).is_ok()
}

/// Put back what this journal's swap moved aside — only where the files on
/// disk are still exactly that swap's (by sha256): a stale journal or a stale
/// `.update\old\` from an earlier update never "restores" older files over
/// newer ones (no downgrade). Returns (all consistent, the exe was restored).
fn rollback(exe_dir: &Path, files: &[JFile]) -> (bool, bool) {
    let old = exe_dir.join(WORK_DIR).join("old");
    let (mut ok, mut restored_exe) = (true, false);
    for f in files.iter().rev() {
        let dst = exe_dir.join(&f.path);
        let cur = fetch::sha256_file(&dst).ok();
        match &f.old_sha256 {
            Some(old_sha) => {
                if cur.as_deref() == Some(old_sha.as_str()) {
                    continue; // never swapped: the original is in place
                }
                let o = old.join(&f.path);
                let backup_ok = fetch::sha256_file(&o).ok().as_deref() == Some(old_sha.as_str());
                let ours = cur.is_none() || cur.as_deref() == Some(f.new_sha256.as_str());
                if ours && backup_ok {
                    let done = move_aside(exe_dir, &dst) && std::fs::rename(&o, &dst).is_ok();
                    ok &= done;
                    restored_exe |= done && f.path == model::ids::EXE;
                } else if cur.is_none() {
                    ok = false; // the file is gone and its backup is not ours: retry later
                }
                // Otherwise a newer file is in place (stale journal): leave it.
            }
            None => {
                if cur.as_deref() == Some(f.new_sha256.as_str()) {
                    ok &= move_aside(exe_dir, &dst);
                }
            }
        }
    }
    (ok, restored_exe)
}

/// Move every file of `.update/old` whose place in the app is empty back to it, never over an
/// existing file. Returns (every missing file is back, how many, the exe was one of them).
fn restore_missing(exe_dir: &Path) -> (bool, usize, bool) {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> bool {
        let Ok(rd) = std::fs::read_dir(dir) else { return !dir.exists() };
        let mut ok = true;
        for e in rd {
            let Ok(e) = e else {
                ok = false;
                continue;
            };
            match e.file_type() {
                Ok(t) if t.is_dir() => ok &= walk(root, &e.path(), out),
                Ok(t) if t.is_file() => out.extend(e.path().strip_prefix(root).ok().map(Path::to_path_buf)),
                Ok(_) => {} // never follow a link out of the backup
                Err(_) => ok = false,
            }
        }
        ok
    }
    let old = exe_dir.join(WORK_DIR).join("old");
    let mut files = Vec::new();
    let mut ok = walk(&old, &old, &mut files);
    let (mut n, mut exe) = (0, false);
    for rel in files {
        let dst = exe_dir.join(&rel);
        if std::fs::symlink_metadata(&dst).is_ok() {
            continue; // something is in place: never overwritten
        }
        let done = dst.parent().is_none_or(|p| std::fs::create_dir_all(p).is_ok()) && std::fs::rename(old.join(&rel), &dst).is_ok();
        ok &= done;
        if done {
            n += 1;
            exe |= rel == Path::new(model::ids::EXE);
        }
    }
    (ok, n, exe)
}

/// At start-up: roll back an interrupted swap; after a finished one (the
/// `--after-update` start) delete the work folder.
///
/// Only while holding the single-instance mutex (`_instance` proves it: no recovery can run
/// beside a running app, whose exe and DLLs it would move). It also takes the install lock,
/// which an install holds until its journal says done, so it never rolls back a swap that is
/// still running.
pub fn recover(exe_dir: &Path, _instance: &crate::single_instance::Guard) -> Recovery {
    let Ok(_lock) = lock(exe_dir) else { return Recovery::Nothing };
    // Files moved aside by an earlier rollback (best effort: one may still be running).
    let _ = std::fs::remove_dir_all(exe_dir.join(WORK_DIR).join("trash"));
    let jp = journal_path(exe_dir);
    let j = match std::fs::read(&jp) {
        Ok(b) => serde_json::from_slice::<Journal>(&b).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // No journal: no file was moved under one (the journal is written before the
            // first move and removed only once all is consistent), so a backup or a half-
            // written journal left behind is of no use to anyone. Never restored blindly.
            let _ = std::fs::remove_dir_all(exe_dir.join(WORK_DIR).join("old"));
            let _ = std::fs::remove_file(jp.with_extension("tmp"));
            return Recovery::Nothing;
        }
        Err(_) => return Recovery::Nothing, // not readable now (locked?): retried next start
    };
    let Some(j) = j else {
        // Unreadable (power lost before it reached the disk, a damaged disk): it names no file
        // that could be checked by sha256. A file the swap moved aside and never replaced is
        // missing from the app now, and its backup is the only copy (the new exe already says
        // it is the new version, so no update would bring it back): put every such file back,
        // over nothing. Nothing that exists is overwritten (no downgrade). Only then the
        // journal goes (kept it would make every later update "busy") and, at the next start,
        // the backup; the next update compares every file and replaces what differs.
        let (ok, restored, restored_exe) = restore_missing(exe_dir);
        if !ok {
            eprintln!("update journal unreadable: a missing file could not be put back; retried next start");
            return Recovery::RolledBack { restart: false };
        }
        eprintln!("update journal unreadable: {restored} missing file(s) put back, journal moved aside");
        move_aside(exe_dir, &jp);
        return if restored > 0 { Recovery::RolledBack { restart: restored_exe } } else { Recovery::Nothing };
    };
    if !j.done {
        // Keep the journal if something could not be put back: retried next start.
        let (ok, restored_exe) = rollback(exe_dir, &j.files);
        if ok {
            let _ = std::fs::remove_file(journal_path(exe_dir));
            let _ = std::fs::remove_dir_all(exe_dir.join(WORK_DIR).join("old"));
        }
        return Recovery::RolledBack { restart: restored_exe };
    }
    let work = exe_dir.join(WORK_DIR);
    // The old exe may still be exiting: retry for a few seconds.
    for _ in 0..40 {
        if std::fs::remove_dir_all(&work).is_ok() || !work.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Recovery::Updated(j.version)
}

/// Start the new exe (it waits for our single-instance mutex to go).
pub fn relaunch(exe: &Path, extra: &[String]) -> std::io::Result<()> {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(extra).arg(AFTER_UPDATE_ARG);
    if let Some(d) = exe.parent() {
        cmd.current_dir(d);
    }
    crate::sandbox::spawn_plain(&mut cmd).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one() -> crate::single_instance::Guard {
        crate::single_instance::Guard::for_tests()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ic-update-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn entry(path: &str, body: &[u8], src: &Path) -> FileEntry {
        let p = src.join(path.replace('/', "_"));
        std::fs::write(&p, body).unwrap();
        FileEntry {
            path: path.into(),
            sha256: signed::sha256_hex(body),
            size: body.len() as u64,
            url: format!("file:///{}", p.display().to_string().replace('\\', "/").trim_start_matches('/')),
        }
    }

    #[test]
    fn picks_the_newest_signed_release() {
        let json = br#"[
          {"tag_name":"v99.0.0","draft":true,"assets":[{"name":"instaconvert-manifest.json","browser_download_url":"https://x/d"},{"name":"instaconvert-manifest.json.minisig","browser_download_url":"https://x/d.sig"}]},
          {"tag_name":"v98.1.0","assets":[{"name":"instaconvert-manifest.json","browser_download_url":"https://x/a"}]},
          {"tag_name":"v98.0.0-beta.1","assets":[{"name":"instaconvert-manifest.json","browser_download_url":"https://x/b"},{"name":"instaconvert-manifest.json.minisig","browser_download_url":"https://x/b.sig"}]},
          {"tag_name":"v0.0.1","assets":[{"name":"instaconvert-manifest.json","browser_download_url":"https://x/c"},{"name":"instaconvert-manifest.json.minisig","browser_download_url":"https://x/c.sig"}]}
        ]"#;
        let (tag, m, s) = pick_release(json, "0.1.0").unwrap();
        assert_eq!((tag.as_str(), m.as_str(), s.as_str()), ("v98.0.0-beta.1", "https://x/b", "https://x/b.sig"));
        assert!(pick_release(json, "999.0.0").is_none());
        assert!(pick_release(b"not json", "0.1.0").is_none());
    }

    #[test]
    fn no_trusted_key_means_no_update() {
        // Unit tests are built without `test-update-key`: the production key
        // list decides, and while packaging/keys/ is empty nothing is trusted.
        if signed::trusted_keys().is_empty() {
            assert!(matches!(enabled(), Err(Error::Signed(signed::Error::NoTrustedKey))) || !cfg!(feature = "updater"));
            assert!(matches!(fetch_manifest(&fetch::Default, "file:///nope", "file:///nope.minisig"), Err(Error::Signed(signed::Error::NoTrustedKey))));
        }
    }

    /// The swap itself (without `enabled()`): stage → apply → recover, and a
    /// failed apply rolls back.
    #[test]
    fn swap_and_rollback() {
        let src = tmp("src");
        let app = tmp("app");
        std::fs::write(app.join("instaconvert.exe"), b"old exe").unwrap();
        std::fs::write(app.join("pdfium.dll"), b"same dll").unwrap();
        let files = vec![entry("instaconvert.exe", b"new exe", &src), entry("pdfium.dll", b"same dll", &src), entry("fonts/new.ttf", b"font", &src)];
        let m = Manifest { schema: signed::SCHEMA.into(), app: signed::APP.into(), version: "99.0.0".into(), files, models: vec![] };
        let a = plan(m.clone(), &app).unwrap().unwrap();
        assert_eq!(a.changes.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["instaconvert.exe", "fonts/new.ttf"]);
        let staged = staging_dir(&app, &a.version);
        for f in &a.changes {
            fetch::download_resumable(&fetch::Default, &f.url, &staged.join(&f.path), &f.sha256, f.size, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        }
        // A tampered staged file is refused before anything moves.
        std::fs::write(staged.join("fonts/new.ttf"), b"evil").unwrap();
        assert!(verify_staged(&a, &staged).is_err());
        std::fs::write(staged.join("fonts/new.ttf"), b"font").unwrap();
        verify_staged(&a, &staged).unwrap();

        // A failure half-way (the second staged file vanished) rolls back.
        std::fs::rename(staged.join("fonts/new.ttf"), src.join("hold")).unwrap();
        let l = lock(&app).unwrap();
        assert!(matches!(lock(&app), Err(Error::Busy)), "one install at a time");
        assert!(swap(&l, &app, &a, &staged).is_err());
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"old exe");
        assert!(!app.join("fonts/new.ttf").exists());
        // The staged exe went back to staging? No: it is gone from staging; re-stage it.
        std::fs::rename(src.join("hold"), staged.join("fonts/new.ttf")).unwrap();
        std::fs::write(staged.join("instaconvert.exe"), b"new exe").unwrap();

        swap(&l, &app, &a, &staged).unwrap();
        drop(l);
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"new exe");
        assert_eq!(std::fs::read(app.join("fonts/new.ttf")).unwrap(), b"font");
        assert_eq!(recover(&app, &one()), Recovery::Updated("99.0.0".into()));
        assert!(!app.join(WORK_DIR).exists());
        assert!(plan(m, &app).unwrap().unwrap().changes.is_empty());
    }

    fn sha(b: &[u8]) -> String {
        signed::sha256_hex(b)
    }
    fn jf(path: &str, old: Option<&[u8]>, new: &[u8]) -> JFile {
        JFile { path: path.into(), old_sha256: old.map(sha), new_sha256: sha(new) }
    }

    #[test]
    fn a_failed_rollback_keeps_the_journal_for_the_next_start() {
        let app = tmp("keep");
        // The backup of the exe is missing and so is the exe: nothing can be put back.
        std::fs::create_dir_all(app.join(".update/old")).unwrap();
        write_journal(&app, &Journal { version: "99.0.0".into(), files: vec![jf("instaconvert.exe", Some(b"old exe"), b"new exe")], done: false }).unwrap();
        assert_eq!(recover(&app, &one()), Recovery::RolledBack { restart: false });
        assert!(journal_path(&app).exists(), "kept for a retry");
        // While a journal is pending, no new install may start (it would delete the backup).
        let a = Available {
            version: "99.0.1".into(),
            changes: vec![],
            download_bytes: 0,
            manifest: Manifest { schema: signed::SCHEMA.into(), app: signed::APP.into(), version: "99.0.1".into(), files: vec![], models: vec![] },
        };
        let l = lock(&app).unwrap();
        assert!(matches!(swap(&l, &app, &a, &app), Err(Error::Busy)));
        // Recovery does nothing while an install holds the lock.
        assert_eq!(recover(&app, &one()), Recovery::Nothing);
        assert!(journal_path(&app).exists());
        drop(l);
    }

    #[test]
    fn rollback_moves_the_new_files_aside_and_asks_for_a_restart() {
        let app = tmp("aside");
        std::fs::create_dir_all(app.join(".update/old")).unwrap();
        std::fs::write(app.join(".update/old/instaconvert.exe"), b"old exe").unwrap();
        std::fs::write(app.join("instaconvert.exe"), b"new exe (running)").unwrap();
        std::fs::write(app.join("new.dll"), b"new").unwrap();
        let files = vec![jf("instaconvert.exe", Some(b"old exe"), b"new exe (running)"), jf("new.dll", None, b"new")];
        write_journal(&app, &Journal { version: "99.0.0".into(), files, done: false }).unwrap();
        // The running exe was replaced by the restored one: the app must restart.
        assert_eq!(recover(&app, &one()), Recovery::RolledBack { restart: true });
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"old exe");
        assert!(!app.join("new.dll").exists());
        assert!(!journal_path(&app).exists());
        // The new exe went to .update/trash (renaming works where deleting a running exe does not).
        let trash: Vec<_> = std::fs::read_dir(app.join(".update/trash")).unwrap().flatten().collect();
        assert_eq!(trash.len(), 2);
        // The next recovery empties the trash.
        write_journal(&app, &Journal { version: "99.0.0".into(), files: vec![], done: false }).unwrap();
        recover(&app, &one());
        assert!(!app.join(".update/trash").exists());
    }

    /// A stale journal (or a stale .update/old) never puts older files back over
    /// newer ones.
    #[test]
    fn a_stale_journal_does_not_downgrade() {
        let app = tmp("stale");
        std::fs::create_dir_all(app.join(".update/old")).unwrap();
        // Left over from an old update: the 1.0 exe as "backup", a journal for 1.1.
        std::fs::write(app.join(".update/old/instaconvert.exe"), b"exe 1.0").unwrap();
        std::fs::write(app.join(".update/old/pdfium.dll"), b"dll 1.0").unwrap();
        // Meanwhile the app is at 1.2 (and has a file 1.1 added, now changed).
        std::fs::write(app.join("instaconvert.exe"), b"exe 1.2").unwrap();
        std::fs::write(app.join("pdfium.dll"), b"dll 1.2").unwrap();
        std::fs::write(app.join("added.dll"), b"added 1.2").unwrap();
        let files =
            vec![jf("instaconvert.exe", Some(b"exe 1.0"), b"exe 1.1"), jf("pdfium.dll", Some(b"dll 1.0"), b"dll 1.1"), jf("added.dll", None, b"added 1.1")];
        write_journal(&app, &Journal { version: "1.1.0".into(), files, done: false }).unwrap();
        assert_eq!(recover(&app, &one()), Recovery::RolledBack { restart: false });
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"exe 1.2");
        assert_eq!(std::fs::read(app.join("pdfium.dll")).unwrap(), b"dll 1.2");
        assert!(app.join("added.dll").exists());
        assert!(!journal_path(&app).exists(), "the stale journal is gone");
        assert!(!app.join(".update/old").exists(), "and so is the stale backup");
        // A backup that is not what this swap moved aside is never restored either.
        std::fs::create_dir_all(app.join(".update/old")).unwrap();
        std::fs::write(app.join(".update/old/instaconvert.exe"), b"something else").unwrap();
        std::fs::write(app.join("instaconvert.exe"), b"exe 1.3").unwrap();
        write_journal(&app, &Journal { version: "1.3.0".into(), files: vec![jf("instaconvert.exe", Some(b"exe 1.2"), b"exe 1.3")], done: false }).unwrap();
        recover(&app, &one());
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"exe 1.3");
    }

    /// `.update/old` without a journal backs up nothing a rollback could use: no file moves
    /// before the journal is written, and the journal goes only once all is consistent.
    #[test]
    fn a_stale_backup_without_a_journal_is_removed() {
        let app = tmp("stale-old");
        std::fs::create_dir_all(app.join(".update/old")).unwrap();
        std::fs::write(app.join(".update/old/instaconvert.exe"), b"exe 1.0").unwrap();
        std::fs::write(app.join(".update/journal.tmp"), b"{half").unwrap();
        std::fs::write(app.join("instaconvert.exe"), b"exe 1.2").unwrap();
        assert_eq!(recover(&app, &one()), Recovery::Nothing);
        assert!(!app.join(".update/old").exists(), "the stale backup is gone");
        assert!(!app.join(".update/journal.tmp").exists());
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"exe 1.2", "and nothing was restored from it");
    }

    /// A journal that cannot be read (power lost before it reached the disk, a damaged disk)
    /// says nothing anyone can roll back by. It must not leave every later update "busy":
    /// the next update compares every file by sha256 and replaces whatever differs.
    #[test]
    fn an_unreadable_journal_does_not_block_updates_for_ever() {
        let app = tmp("bad-journal");
        std::fs::create_dir_all(app.join(".update/old")).unwrap();
        std::fs::write(app.join(".update/old/instaconvert.exe"), b"exe 1.0").unwrap();
        std::fs::write(journal_path(&app), b"").unwrap();
        std::fs::write(app.join("instaconvert.exe"), b"exe 1.1").unwrap();
        assert_eq!(recover(&app, &one()), Recovery::Nothing);
        assert!(!journal_path(&app).exists(), "moved out of the way");
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"exe 1.1", "no blind restore");
        let a = Available {
            version: "99.0.1".into(),
            changes: vec![],
            download_bytes: 0,
            manifest: Manifest { schema: signed::SCHEMA.into(), app: signed::APP.into(), version: "99.0.1".into(), files: vec![], models: vec![] },
        };
        let l = lock(&app).unwrap();
        assert!(swap(&l, &app, &a, &app).is_ok(), "the next update may run");
    }

    /// The swap moved pdfium.dll aside and stopped before the new one was in place, and its
    /// journal is unreadable. The new exe already reports the new version, so no later update
    /// would bring the DLL back: the backup is the only copy and must go back, over nothing.
    #[test]
    fn an_unreadable_journal_puts_back_what_is_missing_and_overwrites_nothing() {
        let app = tmp("bad-journal-missing");
        std::fs::create_dir_all(app.join(".update/old/fonts")).unwrap();
        std::fs::write(app.join(".update/old/pdfium.dll"), b"dll 1.0").unwrap();
        std::fs::write(app.join(".update/old/fonts/a.ttf"), b"font 1.0").unwrap();
        std::fs::write(app.join(".update/old/instaconvert.exe"), b"exe 1.0").unwrap();
        std::fs::write(app.join("instaconvert.exe"), b"exe 1.1").unwrap();
        std::fs::write(journal_path(&app), b"\0\0garbage").unwrap();
        assert_eq!(recover(&app, &one()), Recovery::RolledBack { restart: false });
        assert_eq!(std::fs::read(app.join("pdfium.dll")).unwrap(), b"dll 1.0", "the only copy is back");
        assert_eq!(std::fs::read(app.join("fonts/a.ttf")).unwrap(), b"font 1.0");
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"exe 1.1", "an existing file is never overwritten");
        assert!(!journal_path(&app).exists());
        // Later starts keep the restored file.
        assert_eq!(recover(&app, &one()), Recovery::Nothing);
        assert_eq!(recover(&app, &one()), Recovery::Nothing);
        assert_eq!(std::fs::read(app.join("pdfium.dll")).unwrap(), b"dll 1.0");
    }

    /// The restarted (restored) exe recovers again while the journal is kept for a file that
    /// could not be put back: it must not ask for another restart (no restart loop).
    #[test]
    fn a_restart_after_a_partial_rollback_does_not_restart_again() {
        let app = tmp("restart-once");
        std::fs::create_dir_all(app.join(".update/old")).unwrap();
        std::fs::write(app.join(".update/old/instaconvert.exe"), b"old exe").unwrap();
        std::fs::write(app.join("instaconvert.exe"), b"new exe").unwrap();
        // pdfium.dll was moved aside, then its backup was lost: it cannot be put back.
        let files = vec![jf("instaconvert.exe", Some(b"old exe"), b"new exe"), jf("pdfium.dll", Some(b"old dll"), b"new dll")];
        write_journal(&app, &Journal { version: "99.0.0".into(), files, done: false }).unwrap();
        assert_eq!(recover(&app, &one()), Recovery::RolledBack { restart: true });
        assert!(journal_path(&app).exists(), "kept for the file still missing");
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"old exe");
        // The restored exe starts (--after-update) and recovers again.
        assert_eq!(recover(&app, &one()), Recovery::RolledBack { restart: false });
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"old exe");
    }

    #[test]
    fn staging_dir_is_one_safe_segment() {
        let d = Path::new("app");
        assert_eq!(staging_dir(d, "1.2.3"), d.join(WORK_DIR).join("1.2.3"));
        assert_eq!(staging_dir(d, "1.2.3+/../../x"), d.join(WORK_DIR).join("invalid-version"));
        assert_eq!(staging_dir(d, "../x"), d.join(WORK_DIR).join("invalid-version"));
    }

    #[test]
    fn interrupted_swap_is_rolled_back_at_start() {
        let app = tmp("crash");
        std::fs::create_dir_all(app.join(".update/old")).unwrap();
        std::fs::write(app.join(".update/old/instaconvert.exe"), b"old exe").unwrap();
        std::fs::write(app.join("instaconvert.exe"), b"half new").unwrap();
        std::fs::write(app.join("new.dll"), b"new").unwrap();
        let files = vec![jf("instaconvert.exe", Some(b"old exe"), b"half new"), jf("new.dll", None, b"new")];
        write_journal(&app, &Journal { version: "99.0.0".into(), files, done: false }).unwrap();
        assert_eq!(recover(&app, &one()), Recovery::RolledBack { restart: true });
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"old exe");
        assert!(!app.join("new.dll").exists());
    }
}
