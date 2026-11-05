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

#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    version: String,
    /// (path, existed before)
    files: Vec<(String, bool)>,
    done: bool,
}

fn journal_path(exe_dir: &Path) -> PathBuf {
    exe_dir.join(WORK_DIR).join("journal.json")
}

fn write_journal(exe_dir: &Path, j: &Journal) -> std::io::Result<()> {
    let p = journal_path(exe_dir);
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(j).map_err(std::io::Error::other)?)?;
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
    let j = Journal { version: a.version.clone(), files: a.changes.iter().map(|f| (f.path.clone(), exe_dir.join(&f.path).exists())).collect(), done: false };
    write_journal(exe_dir, &j)?;
    let mut started = 0;
    let res = (|| -> std::io::Result<()> {
        for (path, existed) in &j.files {
            let dst = exe_dir.join(path);
            started += 1;
            if *existed {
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
        if rollback(exe_dir, &j.files[..started]) {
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

/// Put the old files back. `false` if any could not be restored.
fn rollback(exe_dir: &Path, files: &[(String, bool)]) -> bool {
    let old = exe_dir.join(WORK_DIR).join("old");
    let mut ok = true;
    for (path, existed) in files.iter().rev() {
        let dst = exe_dir.join(path);
        let o = old.join(path);
        if *existed {
            if o.exists() {
                ok &= move_aside(exe_dir, &dst) && std::fs::rename(&o, &dst).is_ok();
            } else {
                // Never moved aside (the swap stopped earlier) – or lost.
                ok &= dst.exists();
            }
        } else {
            ok &= move_aside(exe_dir, &dst);
        }
    }
    ok
}

/// At start-up: roll back an interrupted swap; after a finished one (the
/// `--after-update` start) delete the work folder. Returns the version just
/// installed, if any.
///
/// Safe to call from any process at any time: it takes the install lock, which
/// an install holds from staging until its journal says done, so it never sees
/// (or rolls back) a swap that is still running; while an install runs it does
/// nothing. A done=false journal therefore always means a swap that died.
pub fn recover(exe_dir: &Path) -> Option<String> {
    let _lock = lock(exe_dir).ok()?;
    // Files moved aside by an earlier rollback (best effort: one may still be running).
    let _ = std::fs::remove_dir_all(exe_dir.join(WORK_DIR).join("trash"));
    let j: Journal = serde_json::from_slice(&std::fs::read(journal_path(exe_dir)).ok()?).ok()?;
    if !j.done {
        // Keep the journal if something could not be put back: retried next start.
        if rollback(exe_dir, &j.files) {
            let _ = std::fs::remove_file(journal_path(exe_dir));
        }
        return None;
    }
    let work = exe_dir.join(WORK_DIR);
    // The old exe may still be exiting: retry for a few seconds.
    for _ in 0..40 {
        if std::fs::remove_dir_all(&work).is_ok() || !work.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Some(j.version)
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
        assert_eq!(recover(&app).as_deref(), Some("99.0.0"));
        assert!(!app.join(WORK_DIR).exists());
        assert!(plan(m, &app).unwrap().unwrap().changes.is_empty());
    }

    #[test]
    fn a_failed_rollback_keeps_the_journal_for_the_next_start() {
        let app = tmp("keep");
        // The backup of the exe is missing and so is the exe: nothing can be put back.
        std::fs::create_dir_all(app.join(".update/old")).unwrap();
        write_journal(&app, &Journal { version: "99.0.0".into(), files: vec![("instaconvert.exe".into(), true)], done: false }).unwrap();
        assert_eq!(recover(&app), None);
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
        std::fs::write(app.join("instaconvert.exe"), b"x").unwrap();
        assert_eq!(recover(&app), None);
        assert!(journal_path(&app).exists());
        drop(l);
    }

    #[test]
    fn rollback_moves_the_new_files_aside() {
        let app = tmp("aside");
        std::fs::create_dir_all(app.join(".update/old")).unwrap();
        std::fs::write(app.join(".update/old/instaconvert.exe"), b"old exe").unwrap();
        std::fs::write(app.join("instaconvert.exe"), b"new exe (running)").unwrap();
        std::fs::write(app.join("new.dll"), b"new").unwrap();
        write_journal(&app, &Journal { version: "99.0.0".into(), files: vec![("instaconvert.exe".into(), true), ("new.dll".into(), false)], done: false })
            .unwrap();
        assert_eq!(recover(&app), None);
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"old exe");
        assert!(!app.join("new.dll").exists());
        assert!(!journal_path(&app).exists());
        // The new exe went to .update/trash (renaming works where deleting a running exe does not).
        let trash: Vec<_> = std::fs::read_dir(app.join(".update/trash")).unwrap().flatten().collect();
        assert_eq!(trash.len(), 2);
        // The next recovery empties the trash.
        write_journal(&app, &Journal { version: "99.0.0".into(), files: vec![], done: false }).unwrap();
        recover(&app);
        assert!(!app.join(".update/trash").exists());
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
        write_journal(&app, &Journal { version: "99.0.0".into(), files: vec![("instaconvert.exe".into(), true), ("new.dll".into(), false)], done: false })
            .unwrap();
        assert_eq!(recover(&app), None);
        assert_eq!(std::fs::read(app.join("instaconvert.exe")).unwrap(), b"old exe");
        assert!(!app.join("new.dll").exists());
    }
}
