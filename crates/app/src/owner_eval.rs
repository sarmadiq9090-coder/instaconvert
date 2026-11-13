//! `instaconvert.exe --cli owner-eval` and `--cli verify-metrics [path]` (council ruling
//! 2026-11-13, `model::owner_eval`).
//!
//! The owner's own PDFs stay on his PC. This process only lists `owner-eval\in\` (one level,
//! `*.pdf`, read-only, capped), hands each file's bytes to the sandboxed worker and gets plain
//! counters back; the ONLY thing it writes is `owner-eval\out\owner-eval-metrics.json`
//! (`owner-eval-metrics@1`), plus its own bookkeeping: the `LOCK` marker (owner data is on this
//! PC: the screenshot tooling refuses to run) and a per-run scratch folder under `work\` that is
//! removed on success, on error and on panic.
//!
//! Every message is a fixed text or a fixed code (`OE-…`): never a file name, a path, a count, a
//! size or anything read from a document.

use std::collections::BTreeSet;
use std::io::{Read as _, Write};
use std::path::{Path, PathBuf};

use model::owner_eval::{METRICS_MAX_BYTES, OwnerEvalCounters, OwnerEvalMetrics};

/// At most this many PDFs are read per run (the rest are skipped, `OE-CAP`).
pub const MAX_FILES: usize = 500;
/// Larger PDFs are skipped (`OE-CAP`).
pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
/// Once this many bytes were read, the remaining PDFs are skipped (`OE-CAP`).
pub const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub const OUT_FILE: &str = "owner-eval-metrics.json";
/// Fixed content of the `LOCK` marker (no date, no user, no path).
const LOCK_TEXT: &str = "owner-eval: the owner's own documents may be on this PC. Screenshot tooling refuses to run while this file exists.\n";

/// Fixed error codes (the only things printed besides `ok` and fixed notes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The owner-eval folders, the LOCK marker or the run folder could not be prepared.
    Setup,
    /// No PDF in `owner-eval\in\` (after the caps).
    NoInput,
    /// No document could be evaluated by the worker.
    Worker,
    /// The metrics file failed serialisation or `model::owner_eval::verify`.
    Verify,
    /// The metrics file is over `METRICS_MAX_BYTES`.
    Size,
    /// The metrics file could not be written.
    Write,
    /// A metrics file to check could not be read.
    Read,
    /// Wrong arguments.
    Usage,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::Setup => "OE-SETUP",
            Code::NoInput => "OE-NOINPUT",
            Code::Worker => "OE-WORKER",
            Code::Verify => "OE-VERIFY",
            Code::Size => "OE-SIZE",
            Code::Write => "OE-WRITE",
            Code::Read => "OE-READ",
            Code::Usage => "OE-USAGE",
        }
    }
}

/// The folders under `<data>\owner-eval\`.
#[derive(Debug, Clone)]
pub struct Layout {
    pub root: PathBuf,
    pub input: PathBuf,
    pub work: PathBuf,
    pub out: PathBuf,
    pub lock: PathBuf,
}

impl Layout {
    pub fn under(data_root: &Path) -> Self {
        let root = data_root.join("owner-eval");
        Self { input: root.join("in"), work: root.join("work"), out: root.join("out"), lock: root.join("LOCK"), root }
    }
    pub fn out_file(&self) -> PathBuf {
        self.out.join(OUT_FILE)
    }
}

/// The app data folder, as `platform::data::Paths::resolve` finds it, but without creating
/// anything (`INSTACONVERT_DATA_DIR`, else the package's LocalCache, else
/// `%LOCALAPPDATA%\InstaConvert`).
pub fn data_root() -> PathBuf {
    match std::env::var_os(model::ids::DATA_ENV) {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => platform::store::data_dir().unwrap_or_else(|| {
            #[cfg(windows)]
            let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
            #[cfg(not(windows))]
            let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"));
            base.unwrap_or_else(std::env::temp_dir).join(model::ids::DATA_DIR)
        }),
    }
}

/// The contract functions, injectable so tests need neither the worker nor pdfium.
pub struct Contract<P> {
    /// One PDF's bytes → counters (production: `worker::owner_eval_in_child`).
    pub per_pdf: P,
    pub aggregate: fn(&[OwnerEvalCounters]) -> OwnerEvalMetrics,
    /// Metrics → the file's compact JSON, verified (production: [`render`], which is
    /// `model::owner_eval::render` once milestone C is merged).
    pub render: fn(&OwnerEvalMetrics) -> Result<String, &'static str>,
}

/// Same as `model::owner_eval::render` (milestone C): compact JSON (never pretty: that can pass
/// 4 KB), the size cap, then `model::owner_eval::verify`. Kept here so this branch compiles on the
/// contract stubs; the integrator may point [`cli_owner_eval`] at the model's `render` directly.
pub fn render(m: &OwnerEvalMetrics) -> Result<String, &'static str> {
    let s = serde_json::to_string(m).map_err(|_| "OE-V-JSON")?;
    if s.len() > METRICS_MAX_BYTES {
        return Err("OE-V-SIZE");
    }
    model::owner_eval::verify(&s)?;
    Ok(s)
}

/// What the input listing found.
#[derive(Debug, Default)]
pub struct Inputs {
    pub files: Vec<PathBuf>,
    /// Some PDF was left out by a cap.
    pub capped: bool,
}

fn is_pdf(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// `*.pdf` regular files directly in `dir` (no sub-folders, no links), in name order, at most
/// [`MAX_FILES`] and [`MAX_FILE_BYTES`] each by their listed size.
pub fn list_inputs(dir: &Path) -> Inputs {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut capped = false;
    let Ok(rd) = std::fs::read_dir(dir) else { return Inputs::default() };
    for e in rd.flatten() {
        // `DirEntry::file_type` does not follow links: a link or junction is never a file here.
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        if !ft.is_file() || !is_pdf(&path) {
            continue;
        }
        match e.metadata() {
            Ok(m) if m.len() <= MAX_FILE_BYTES => found.push(path),
            Ok(_) => capped = true,
            Err(_) => continue,
        }
    }
    found.sort();
    if found.len() > MAX_FILES {
        found.truncate(MAX_FILES);
        capped = true;
    }
    Inputs { files: found, capped }
}

/// Read one input (read-only), at most [`MAX_FILE_BYTES`]: a file that grew past the cap is
/// `None` (skipped), so is an unreadable one.
fn read_capped(path: &Path) -> Result<Vec<u8>, bool> {
    let f = std::fs::File::open(path).map_err(|_| false)?;
    let mut buf = Vec::new();
    f.take(MAX_FILE_BYTES + 1).read_to_end(&mut buf).map_err(|_| false)?;
    if buf.len() as u64 > MAX_FILE_BYTES {
        return Err(true);
    }
    Ok(buf)
}

/// A worker error code as printed: only `[a-z0-9_-]`, at most 32 characters, else `other`.
fn safe_code(c: &str) -> &str {
    let ok = !c.is_empty() && c.len() <= 32 && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if ok { c } else { "other" }
}

/// Remove everything under `work\` (runs that were killed before they could clean up).
fn clean_work(work: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(work)? {
        let e = e?;
        let p = e.path();
        if e.file_type()?.is_dir() { std::fs::remove_dir_all(&p)? } else { std::fs::remove_file(&p)? }
    }
    Ok(())
}

fn random_hex() -> Option<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Prepare the folders, the LOCK marker and a fresh run folder (leftovers removed first).
pub fn prepare(layout: &Layout) -> Result<PathBuf, Code> {
    for d in [&layout.root, &layout.input, &layout.work] {
        std::fs::create_dir_all(d).map_err(|_| Code::Setup)?;
    }
    if !layout.lock.is_file() {
        std::fs::write(&layout.lock, LOCK_TEXT).map_err(|_| Code::Setup)?;
    }
    clean_work(&layout.work).map_err(|_| Code::Setup)?;
    let run = layout.work.join(format!("run-{}", random_hex().ok_or(Code::Setup)?));
    std::fs::create_dir(&run).map_err(|_| Code::Setup)?;
    Ok(run)
}

/// Write `json` to `dest` atomically: a temp file in the run folder, flushed, then renamed.
fn write_atomic(run: &Path, dest: &Path, json: &str) -> Result<(), Code> {
    let dir = dest.parent().ok_or(Code::Write)?;
    std::fs::create_dir_all(dir).map_err(|_| Code::Write)?;
    let tmp = run.join("metrics.tmp");
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, dest)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err(Code::Write);
    }
    Ok(())
}

/// The run itself, inside the run folder. `say` gets fixed lines only.
fn evaluate<P>(layout: &Layout, run: &Path, c: &mut Contract<P>, say: &mut dyn FnMut(&str)) -> Result<(), Code>
where
    P: FnMut(&[u8]) -> Result<OwnerEvalCounters, &'static str>,
{
    let inputs = list_inputs(&layout.input);
    let mut capped = inputs.capped;
    let mut total: u64 = 0;
    let mut docs: Vec<OwnerEvalCounters> = Vec::new();
    let mut doc_errors: BTreeSet<&'static str> = BTreeSet::new();
    let mut read_any = false;
    for path in &inputs.files {
        if total >= MAX_TOTAL_BYTES {
            capped = true;
            break;
        }
        let bytes = match read_capped(path) {
            Ok(b) => b,
            Err(too_big) => {
                if too_big {
                    capped = true;
                } else {
                    doc_errors.insert("unreadable");
                }
                continue;
            }
        };
        if total + bytes.len() as u64 > MAX_TOTAL_BYTES {
            capped = true;
            break;
        }
        total += bytes.len() as u64;
        read_any = true;
        match (c.per_pdf)(&bytes) {
            Ok(counters) => docs.push(counters),
            Err(code) => {
                doc_errors.insert(code);
            }
        }
    }
    if capped {
        say("note: OE-CAP some files were skipped (limits: 500 files, 50 MB each, 2 GB in all)");
    }
    for code in &doc_errors {
        say(&format!("note: OE-DOC {}", safe_code(code)));
    }
    if !read_any {
        return Err(Code::NoInput);
    }
    if docs.is_empty() {
        return Err(Code::Worker);
    }
    let metrics = (c.aggregate)(&docs);
    let json = (c.render)(&metrics).map_err(|e| if e == "OE-V-SIZE" { Code::Size } else { Code::Verify })?;
    // Checked here too, whatever `render` did.
    if json.len() > METRICS_MAX_BYTES {
        return Err(Code::Size);
    }
    write_atomic(run, &layout.out_file(), &json)
}

/// The whole command: prepare, evaluate, always remove the run folder. `on_run_dir` is called
/// with the fresh run folder before any document is read (production: point the children's
/// data folder at it and register it with the panic hook). Exit code 0 or 1.
pub fn run<P>(layout: &Layout, mut c: Contract<P>, on_run_dir: impl FnOnce(&Path), say: &mut dyn FnMut(&str)) -> i32
where
    P: FnMut(&[u8]) -> Result<OwnerEvalCounters, &'static str>,
{
    let run = match prepare(layout) {
        Ok(r) => r,
        Err(code) => {
            say(&format!("error: {}", code.as_str()));
            return 1;
        }
    };
    on_run_dir(&run);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| evaluate(layout, &run, &mut c, say)));
    let _ = std::fs::remove_dir_all(&run);
    match r {
        Ok(Ok(())) => {
            say("ok: owner-eval metrics written to owner-eval\\out");
            0
        }
        Ok(Err(code)) => {
            say(&format!("error: {}", code.as_str()));
            1
        }
        // The panic hook (production) already printed `error: OE-PANIC`.
        Err(_) => 1,
    }
}

/// `--cli verify-metrics [path]`: `ok` or the failing code. Exit 0 or 1.
pub fn verify_metrics(path: &Path, verify: fn(&str) -> Result<(), &'static str>, say: &mut dyn FnMut(&str)) -> i32 {
    let read = std::fs::File::open(path).and_then(|f| {
        let mut buf = Vec::new();
        f.take(METRICS_MAX_BYTES as u64 + 1).read_to_end(&mut buf)?;
        Ok(buf)
    });
    let code = match read {
        Err(_) => Some(Code::Read.as_str()),
        Ok(b) if b.len() > METRICS_MAX_BYTES => Some(Code::Size.as_str()),
        Ok(b) => match String::from_utf8(b) {
            Err(_) => Some(Code::Read.as_str()),
            Ok(s) => verify(&s).err().map(safe_verify_code),
        },
    };
    match code {
        None => {
            say("ok");
            0
        }
        Some(c) => {
            say(c);
            1
        }
    }
}

/// `verify`'s codes are fixed strings of the contract; anything else prints as `OE-VERIFY`.
fn safe_verify_code(c: &'static str) -> &'static str {
    let ok = !c.is_empty() && c.len() <= 48 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok { c } else { Code::Verify.as_str() }
}

// ---------------------------------------------------------------- production entry points

static RUN_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Panics print only `error: OE-PANIC` (never a message, a location or a backtrace) and remove
/// the run folder.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|_| {
        eprintln!("error: OE-PANIC");
        if let Ok(mut g) = RUN_DIR.try_lock()
            && let Some(d) = g.take()
        {
            let _ = std::fs::remove_dir_all(d);
        }
    }));
}

/// `instaconvert.exe --cli owner-eval` (no arguments).
pub fn cli_owner_eval(args: &[String], exe_dir: &Path) -> i32 {
    let mut say = |s: &str| eprintln!("{s}");
    if !args.is_empty() {
        say(&format!("error: {} usage: instaconvert --cli owner-eval   (reads only the owner-eval\\in folder of the app data folder)", Code::Usage.as_str()));
        return 2;
    }
    install_panic_hook();
    // SAFETY: called from `main` on its only thread, before any thread or child is started.
    unsafe {
        std::env::remove_var("RUST_BACKTRACE");
        std::env::remove_var("RUST_LIB_BACKTRACE");
    }
    let data = data_root();
    // The readers' models stay readable from the sandbox (same folder as the app's).
    worker::set_read_dirs(vec![data.join("models")]);
    let layout = Layout::under(&data);
    let exe = worker::worker_exe_in(exe_dir);
    let contract = Contract { per_pdf: |b: &[u8]| worker::owner_eval_in_child(&exe, b), aggregate: model::owner_eval::aggregate, render };
    let on_run_dir = |run: &Path| {
        if let Ok(mut g) = RUN_DIR.lock() {
            *g = Some(run.to_path_buf());
        }
        // SAFETY: still the only thread; every worker started from here on gets the run folder
        // as its data folder.
        unsafe { std::env::set_var(model::ids::DATA_ENV, run) };
    };
    let code = run(&layout, contract, on_run_dir, &mut say);
    if let Ok(mut g) = RUN_DIR.lock() {
        *g = None;
    }
    code
}

/// `instaconvert.exe --cli verify-metrics [path]` (default: the owner-eval out file).
pub fn cli_verify_metrics(args: &[String]) -> i32 {
    let path = match args {
        [] => Layout::under(&data_root()).out_file(),
        [p] => PathBuf::from(p),
        _ => {
            eprintln!("error: {} usage: instaconvert --cli verify-metrics [path]", Code::Usage.as_str());
            return 2;
        }
    };
    verify_metrics(&path, model::owner_eval::verify, &mut |s| println!("{s}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static N: AtomicUsize = AtomicUsize::new(0);

    /// A fresh temp data folder (synthetic files only).
    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("ic-oe-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn fake_metrics(_: &[OwnerEvalCounters]) -> OwnerEvalMetrics {
        OwnerEvalMetrics {
            schema: model::owner_eval::METRICS_SCHEMA.into(),
            status: "too_small".into(),
            docs: None,
            cells: None,
            pages_used_rate: None,
            by_digit_script: vec![],
            by_field_type: vec![],
            by_engine: vec![],
            digit_confusion: vec![],
        }
    }
    fn huge_metrics(d: &[OwnerEvalCounters]) -> OwnerEvalMetrics {
        let mut m = fake_metrics(d);
        m.digit_confusion = vec![vec![u64::MAX; 10]; 20];
        m
    }
    fn panics(_: &[OwnerEvalCounters]) -> OwnerEvalMetrics {
        panic!("synthetic panic SECRET-NAME.pdf")
    }
    fn verify_ok(s: &str) -> Result<(), &'static str> {
        serde_json::from_str::<OwnerEvalMetrics>(s).map(|_| ()).map_err(|_| "schema")
    }
    fn verify_bad(_: &str) -> Result<(), &'static str> {
        Err("rounding")
    }
    /// Like the model's render with the test's verify, and NO size check: `run` must catch size.
    fn render_ok(m: &OwnerEvalMetrics) -> Result<String, &'static str> {
        let s = serde_json::to_string(m).map_err(|_| "OE-V-JSON")?;
        verify_ok(&s)?;
        Ok(s)
    }
    fn render_bad(_: &OwnerEvalMetrics) -> Result<String, &'static str> {
        Err("rounding")
    }

    fn counters() -> OwnerEvalCounters {
        OwnerEvalCounters { pages_seen: 1, pages_used: 1, ..Default::default() }
    }

    struct Ran {
        code: i32,
        lines: Vec<String>,
        calls: Vec<Vec<u8>>,
        run_dir: Option<PathBuf>,
        run_dir_existed_during_call: bool,
    }

    fn go(data: &Path, aggregate: fn(&[OwnerEvalCounters]) -> OwnerEvalMetrics, render: fn(&OwnerEvalMetrics) -> Result<String, &'static str>) -> Ran {
        go_with(data, aggregate, render, |_| Ok(counters()))
    }

    fn go_with(
        data: &Path,
        aggregate: fn(&[OwnerEvalCounters]) -> OwnerEvalMetrics,
        render: fn(&OwnerEvalMetrics) -> Result<String, &'static str>,
        f: impl Fn(&[u8]) -> Result<OwnerEvalCounters, &'static str>,
    ) -> Ran {
        let layout = Layout::under(data);
        let mut calls = Vec::new();
        let mut existed = false;
        let work = layout.work.clone();
        let per_pdf = |b: &[u8]| {
            calls.push(b.to_vec());
            existed = std::fs::read_dir(&work).map(|r| r.count() == 1).unwrap_or(false);
            f(b)
        };
        let mut run_dir = None;
        let mut lines = Vec::new();
        let code = run(&layout, Contract { per_pdf, aggregate, render }, |r| run_dir = Some(r.to_path_buf()), &mut |s| lines.push(s.to_string()));
        Ran { code, lines, calls, run_dir, run_dir_existed_during_call: existed }
    }

    fn put(dir: &Path, name: &str, bytes: &[u8]) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), bytes).unwrap();
    }

    fn work_is_empty(data: &Path) -> bool {
        std::fs::read_dir(Layout::under(data).work).unwrap().next().is_none()
    }

    #[test]
    fn success_writes_only_the_metrics_file_and_removes_the_run_dir() {
        let d = tmp();
        let l = Layout::under(&d);
        put(&l.input, "SECRET-BANK-2025.pdf", b"%PDF-1.4 synthetic");
        let r = go(&d, fake_metrics, render_ok);
        assert_eq!(r.code, 0, "{:?}", r.lines);
        assert_eq!(r.calls, vec![b"%PDF-1.4 synthetic".to_vec()]);
        assert!(r.run_dir_existed_during_call);
        let run = r.run_dir.unwrap();
        assert!(run.file_name().unwrap().to_str().unwrap().starts_with("run-"));
        assert!(!run.exists());
        assert!(work_is_empty(&d));
        let json = std::fs::read_to_string(l.out_file()).unwrap();
        verify_ok(&json).unwrap();
        assert!(l.lock.is_file());
        // Only LOCK, in, work and out exist; out holds only the metrics file.
        let mut top: Vec<_> = std::fs::read_dir(&l.root).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        top.sort();
        assert_eq!(top, ["LOCK", "in", "out", "work"]);
        assert_eq!(std::fs::read_dir(&l.out).unwrap().count(), 1);
        // The input is untouched.
        assert_eq!(std::fs::read(l.input.join("SECRET-BANK-2025.pdf")).unwrap(), b"%PDF-1.4 synthetic");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn non_recursive_pdf_only_no_links() {
        let d = tmp();
        let l = Layout::under(&d);
        put(&l.input, "a.pdf", b"A");
        put(&l.input, "b.PDF", b"B");
        put(&l.input, "c.txt", b"C");
        put(&l.input, "d.pdf.png", b"D");
        put(&l.input.join("sub"), "e.pdf", b"E");
        std::fs::create_dir_all(l.input.join("dir.pdf")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(l.input.join("a.pdf"), l.input.join("link.pdf")).unwrap();
        let r = go(&d, fake_metrics, render_ok);
        assert_eq!(r.code, 0);
        assert_eq!(r.calls, vec![b"A".to_vec(), b"B".to_vec()]);
        assert!(!r.lines.iter().any(|s| s.contains("OE-CAP")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn file_count_cap() {
        let d = tmp();
        let l = Layout::under(&d);
        for i in 0..MAX_FILES + 3 {
            put(&l.input, &format!("f{i:04}.pdf"), b"x");
        }
        let r = go(&d, fake_metrics, render_ok);
        assert_eq!(r.code, 0);
        assert_eq!(r.calls.len(), MAX_FILES);
        assert!(r.lines.iter().any(|s| s.starts_with("note: OE-CAP")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn file_size_cap() {
        let d = tmp();
        let l = Layout::under(&d);
        put(&l.input, "small.pdf", b"s");
        let big = std::fs::File::create(l.input.join("big.pdf")).unwrap();
        big.set_len(MAX_FILE_BYTES + 1).unwrap(); // sparse: no real 50 MB written
        let r = go(&d, fake_metrics, render_ok);
        assert_eq!(r.code, 0);
        assert_eq!(r.calls, vec![b"s".to_vec()]);
        assert!(r.lines.iter().any(|s| s.starts_with("note: OE-CAP")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_input_is_an_error_and_cleans_up() {
        let d = tmp();
        let r = go(&d, fake_metrics, render_ok);
        assert_eq!(r.code, 1);
        assert_eq!(r.lines.last().unwrap(), "error: OE-NOINPUT");
        assert!(Layout::under(&d).input.is_dir(), "the in folder is made so the owner can find it");
        assert!(!r.run_dir.unwrap().exists());
        assert!(!Layout::under(&d).out_file().exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn leftovers_in_work_are_removed() {
        let d = tmp();
        let l = Layout::under(&d);
        put(&l.work.join("run-old").join("deep"), "page.png", b"leftover");
        put(&l.work, "stray.tmp", b"leftover");
        put(&l.input, "a.pdf", b"A");
        let r = go(&d, fake_metrics, render_ok);
        assert_eq!(r.code, 0);
        assert!(work_is_empty(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn errors_remove_the_run_dir_and_write_nothing() {
        for (agg, ver, want) in [
            (
                fake_metrics as fn(&[OwnerEvalCounters]) -> OwnerEvalMetrics,
                render_bad as fn(&OwnerEvalMetrics) -> Result<String, &'static str>,
                "error: OE-VERIFY",
            ),
            (huge_metrics, render_ok, "error: OE-SIZE"),
        ] {
            let d = tmp();
            let l = Layout::under(&d);
            put(&l.input, "a.pdf", b"A");
            let r = go(&d, agg, ver);
            assert_eq!(r.code, 1);
            assert_eq!(r.lines.last().unwrap(), want);
            assert!(!r.run_dir.unwrap().exists());
            assert!(work_is_empty(&d));
            assert!(!l.out_file().exists());
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn worker_errors_are_fixed_codes_only() {
        let d = tmp();
        let l = Layout::under(&d);
        put(&l.input, "a.pdf", b"A");
        put(&l.input, "b.pdf", b"B");
        let r = go_with(&d, fake_metrics, render_ok, |b| if b == b"A" { Err("timeout") } else { Err("Bad Code /etc/a.pdf") });
        assert_eq!(r.code, 1);
        assert_eq!(
            r.lines,
            ["note: OE-DOC Bad Code /etc/a.pdf".replace("Bad Code /etc/a.pdf", "other"), "note: OE-DOC timeout".into(), "error: OE-WORKER".into()]
        );
        assert!(work_is_empty(&d));
        // One good document is enough to write the file.
        let r = go_with(&d, fake_metrics, render_ok, |b| if b == b"A" { Err("timeout") } else { Ok(counters()) });
        assert_eq!(r.code, 0);
        assert!(l.out_file().is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn panic_removes_the_run_dir() {
        let d = tmp();
        let l = Layout::under(&d);
        put(&l.input, "a.pdf", b"A");
        let r = go(&d, panics, render_ok);
        assert_eq!(r.code, 1);
        assert!(!r.run_dir.unwrap().exists());
        assert!(work_is_empty(&d));
        assert!(!r.lines.iter().any(|s| s.contains("SECRET")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn output_names_no_file_or_path() {
        let d = tmp();
        let l = Layout::under(&d);
        put(&l.input, "SECRET-ACCOUNT-123456.pdf", b"A");
        let big = std::fs::File::create(l.input.join("SECRET-BIG.pdf")).unwrap();
        big.set_len(MAX_FILE_BYTES + 1).unwrap();
        let mut all = Vec::new();
        for (agg, ver) in [
            (fake_metrics as fn(&[OwnerEvalCounters]) -> OwnerEvalMetrics, render_ok as fn(&OwnerEvalMetrics) -> Result<String, &'static str>),
            (fake_metrics, render_bad),
        ] {
            all.extend(go(&d, agg, ver).lines);
            all.extend(go_with(&d, agg, ver, |_| Err("timeout")).lines);
        }
        let text = all.join("\n");
        let root = d.display().to_string();
        assert!(!text.contains("SECRET") && !text.contains(&root) && !text.contains("123456"), "{text}");
        assert!(!text.chars().any(|c| c.is_ascii_digit() && !"500 files, 50 MB each, 2 GB".contains(c)), "{text}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp() {
        let d = tmp();
        let l = Layout::under(&d);
        put(&l.out, OUT_FILE, b"old");
        let run = d.join("run");
        std::fs::create_dir_all(&run).unwrap();
        write_atomic(&run, &l.out_file(), "{\"new\":1}").unwrap();
        assert_eq!(std::fs::read_to_string(l.out_file()).unwrap(), "{\"new\":1}");
        assert_eq!(std::fs::read_dir(&run).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(&l.out).unwrap().count(), 1);
        // A failing rename (destination is a folder) leaves no temp file behind.
        let dest = d.join("dest");
        std::fs::create_dir_all(dest.join("x")).unwrap();
        assert_eq!(write_atomic(&run, &dest, "{}"), Err(Code::Write));
        assert_eq!(std::fs::read_dir(&run).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn verify_metrics_exit_codes() {
        let d = tmp();
        let mut lines = Vec::new();
        let good = d.join("good.json");
        std::fs::write(&good, serde_json::to_string(&fake_metrics(&[])).unwrap()).unwrap();
        assert_eq!(verify_metrics(&good, verify_ok, &mut |s| lines.push(s.to_string())), 0);
        assert_eq!(verify_metrics(&good, verify_bad, &mut |s| lines.push(s.to_string())), 1);
        assert_eq!(verify_metrics(&d.join("SECRET-missing.json"), verify_ok, &mut |s| lines.push(s.to_string())), 1);
        let big = d.join("big.json");
        std::fs::write(&big, vec![b' '; METRICS_MAX_BYTES + 1]).unwrap();
        assert_eq!(verify_metrics(&big, verify_ok, &mut |s| lines.push(s.to_string())), 1);
        let bin = d.join("bin.json");
        std::fs::write(&bin, [0xff, 0xfe]).unwrap();
        assert_eq!(verify_metrics(&bin, verify_ok, &mut |s| lines.push(s.to_string())), 1);
        assert_eq!(lines, ["ok", "rounding", "OE-READ", "OE-SIZE", "OE-READ"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn codes_are_sanitised() {
        assert_eq!(safe_code("timeout"), "timeout");
        assert_eq!(safe_code("C:\\x.pdf"), "other");
        assert_eq!(safe_verify_code("schema"), "schema");
        assert_eq!(safe_verify_code("bad value 12"), "OE-VERIFY");
    }

    #[test]
    fn layout_under_the_data_root() {
        let l = Layout::under(Path::new("D"));
        assert_eq!(l.out_file(), Path::new("D").join("owner-eval").join("out").join(OUT_FILE));
        assert_eq!(l.lock, Path::new("D").join("owner-eval").join("LOCK"));
    }
}
